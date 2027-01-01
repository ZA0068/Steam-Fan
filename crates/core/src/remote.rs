//! Server mode: the app talks to Steam-Fan-Server instead of a shared folder.
//!
//! The server keeps the shelf. This PC keeps what Steam needs: the library list (in the
//! database, as from a shelf read), the pictures (in the artwork cache), the games it plays
//! (copied file by file, only what changed, resumable, checked against their checksums) and a
//! copy of each game's save area, kept in step with the server's (newest file wins, nothing is
//! ever deleted).
//!
//! Addresses are tried in order (`servers` in the settings), e.g. the Tailscale name first and
//! the home address second; the first that answers is used for a while.

use crate::artwork::{self, Art, Info};
use crate::config::{secrets, Config};
use crate::db::Db;
use crate::shelf::{Game, GroupScan};
use crate::transfer::{Cancel, Progress};
use anyhow::{bail, Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// The token this PC got when it was paired, kept with the other secrets.
pub const TOKEN: &str = "STEAM_FAN_SERVER_TOKEN";
/// How the token of a guest starts: a PC paired with the guest code, which only gets games.
pub const GUEST: &str = "guest-";
/// The server knows guests.
pub const GUESTS: &str = "guests";
/// Why a guest can't do something.
pub const GUEST_NO: &str = "this PC is a guest of this shelf: it can download and play its games, but not change anything there";
/// The most of a file that's read from the server at a time.
pub const PIECE: usize = 256 * 1024;

pub struct Server {
    pub base: String,
    token: String,
    /// Connections that stay open between downloads (`pooled`).
    pool: Option<ureq::Agent>,
}

fn agent(read_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(4)).timeout_read(Duration::from_secs(read_secs)).build()
}

/// Is this PC paired as a guest (`Config::guest`)?
pub(crate) fn guest_token() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST_GUEST.with(|c| c.get()) {
        return on;
    }
    secrets::get(TOKEN).starts_with(GUEST)
}

// tests say it for their own thread only
#[cfg(test)]
thread_local! {
    pub(crate) static TEST_GUEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// `http://nas:8484/` → `http://nas:8484`
fn clean(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.contains("://") { b.to_string() } else { format!("http://{b}") }
}

/// Percent-encode a query value.
pub fn q(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The first server address that answers (in the order of the settings). Remembered, and asked
/// again in the background now and then (see `reach`), so the many "is it there?" checks don't
/// each wait for the network.
pub fn active(cfg: &Config) -> Option<Server> {
    if cfg.servers.is_empty() {
        return None;
    }
    let list = cfg.servers.clone();
    let found = crate::reach::ask(&servers_key(cfg), Duration::from_secs(3), move || first_answering(&list))?;
    Some(Server { base: found, token: secrets::get(TOKEN), pool: None })
}

/// Ask the servers now (Update library, "Check now"); a few seconds at most.
pub fn recheck(cfg: &Config) {
    if cfg.servers.is_empty() {
        return;
    }
    let list = cfg.servers.clone();
    crate::reach::recheck(&servers_key(cfg), Duration::from_secs(5), move || first_answering(&list));
}

fn servers_key(cfg: &Config) -> String {
    format!("servers:{}", cfg.servers.join(" "))
}

/// Does Steam-Fan-Server answer at this address, asked now?
pub fn answers(base: &str) -> bool {
    agent(4).get(&format!("{}/api/health", clean(base))).call().map_or(false, |r| r.into_string().map_or(false, |t| t.contains("Steam-Fan-Server")))
}

/// All addresses asked at once; the first in the settings' order that answers.
fn first_answering(list: &[String]) -> Option<String> {
    let bases: Vec<String> = list.iter().map(|s| clean(s)).collect();
    let ok: Vec<bool> = std::thread::scope(|sc| {
        let asks: Vec<_> = bases.iter().map(|b| sc.spawn(move || answers(b))).collect();
        asks.into_iter().map(|a| a.join().unwrap_or(false)).collect()
    });
    bases.into_iter().zip(ok).find(|(_, ok)| *ok).map(|(b, _)| b)
}

/// Look for Steam-Fan-Servers on this PC's home network: every address next to this PC's
/// (the same /24, on each network it's on) is asked on port 8484, all at once. A second or two.
pub fn discover() -> Vec<String> {
    use std::net::IpAddr;
    // every home-network address of this PC (wired, Wi-Fi; a VPN's own address is skipped
    // unless it's in a private range too, which only costs a few more quick knocks)
    let mut nets: Vec<[u8; 3]> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            IpAddr::V4(v) if v.is_private() => {
                let [a, b, c, _] = v.octets();
                Some([a, b, c])
            }
            _ => None,
        })
        .collect();
    nets.sort();
    nets.dedup();
    nets.truncate(4);
    let probe = ureq::AgentBuilder::new().timeout_connect(Duration::from_millis(700)).timeout_read(Duration::from_secs(2)).build();
    let found = Mutex::new(Vec::new());
    for [a, b, c] in nets {
        std::thread::scope(|sc| {
            for d in 1..=254u8 {
                let (probe, found) = (&probe, &found);
                sc.spawn(move || {
                    let base = format!("http://{a}.{b}.{c}.{d}:8484");
                    let ok = probe.get(&format!("{base}/api/health")).call().map_or(false, |r| r.into_string().map_or(false, |t| t.contains("Steam-Fan-Server")));
                    if ok {
                        found.lock().unwrap().push(([a, b, c, d], base));
                    }
                });
            }
        });
    }
    let mut v = found.into_inner().unwrap();
    v.sort();
    v.into_iter().map(|(_, b)| b).collect()
}

/// What the server said it can do, and when (asked again after a minute).
type Known = Option<(Instant, String, Vec<String>)>;
static KNOWN: Mutex<Known> = Mutex::new(None);

/// Can the server do this (a name from its health answer's `features`)? An older server doesn't
/// say; asked at most once a minute. An error: it doesn't answer now, which isn't "too old".
pub fn server_can(cfg: &Config, feature: &str) -> Result<bool> {
    can(&KNOWN, &require(cfg)?, feature)
}

/// The same where a server that doesn't answer and one that's too old come to the same thing.
pub fn server_knows(cfg: &Config, feature: &str) -> bool {
    server_can(cfg, feature).unwrap_or(false)
}

fn can(known: &Mutex<Known>, s: &Server, feature: &str) -> Result<bool> {
    let before = known.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|(_, base, _)| *base == s.base);
    let has = |list: &[String]| list.iter().any(|f| f == feature);
    if let Some((at, _, list)) = &before {
        if at.elapsed().as_secs() < 60 {
            return Ok(has(list));
        }
    }
    #[derive(Deserialize)]
    struct Health {
        #[serde(default)]
        features: Vec<String>,
    }
    // (a big upload keeps the line so busy that an answer can take too long)
    match steady(|| s.get_json::<Health>("/health")) {
        Ok(h) => {
            let yes = has(&h.features);
            *known.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), s.base.clone(), h.features));
            Ok(yes)
        }
        // what it said before still holds; the next one asks again
        Err(e) => match before {
            Some((_, _, list)) => Ok(has(&list)),
            None => Err(e.context("Steam-Fan-Server doesn't answer")),
        },
    }
}

/// A version's own screenshots need a server that keeps them apart from the game's: an older
/// one would put them on the whole game.
pub(crate) fn require_own_shots(cfg: &Config) -> Result<()> {
    // no server answering: say that, not "too old"
    let s = require(cfg)?;
    if !server_can(cfg, "own-shots")? {
        bail!("{}", too_old(&format!("can't keep {}", "a version's own screenshots"), &s.base));
    }
    Ok(())
}

/// What to do about a server older than Steam-Fan on this PC. Its image is built from Steam-Fan's
/// code on this PC, never downloaded, so `docker compose pull` can't update it: the deploy script can.
fn too_old(what: &str, base: &str) -> String {
    format!(
        "Steam-Fan-Server on the NAS is older than Steam-Fan on this PC, so it {what} yet. \
         Update it once from this PC: in the Steam-Fan project folder, run \
         {} \
         (it asks for the NAS password, builds the new server from this code and restarts only its container). \
         From then on, Settings > Steam-Fan-Server > Update server does it in seconds. \
         docker compose pull can't: the server is built from Steam-Fan's code, not downloaded.",
        deploy_command(base)
    )
}

/// The command that puts this code's server on the NAS by SSH (once; after that the server
/// takes newer programs from the app itself).
pub fn deploy_command(base: &str) -> String {
    let host = base.split_once("://").map_or(base, |(_, h)| h);
    let host = host.split(['/', ':']).next().filter(|h| !h.is_empty()).unwrap_or("<NAS address>");
    format!("bash docker/deploy-nas.sh <NAS user>@{host}:<SSH port>")
}

// ---------------------------------------------------------------- updating the server

/// What a server program is: from `steam-fan-server build-info`, or the server's health answer.
#[derive(Deserialize, serde::Serialize, Clone, Debug, Default)]
pub struct Build {
    #[serde(default)]
    pub version: String,
    /// A checksum of the code it's built from: the same code, the same stamp.
    #[serde(default)]
    pub stamp: String,
    /// When that code was built, seconds since 1970.
    #[serde(default)]
    pub built: u64,
    #[serde(default)]
    pub arch: String,
    /// "musl": a standalone program, runs in any container.
    #[serde(default)]
    pub libc: String,
    #[serde(default)]
    pub features: Vec<String>,
}

/// The server program this PC can send: `steam-fan-server` next to Steam-Fan's own programs, the
/// standalone build (scripts/build-server.sh; install.sh puts it there).
pub fn program_here() -> Option<(PathBuf, Build)> {
    if !crate::platform::LINUX {
        return None;
    }
    let p = std::env::current_exe().ok()?.parent()?.join("steam-fan-server");
    let out = std::process::Command::new(&p).arg("build-info").output().ok()?;
    let b: Build = serde_json::from_slice(&out.stdout).ok().filter(|_| out.status.success())?;
    (!b.stamp.is_empty()).then_some((p, b))
}

/// The server's program and this PC's, side by side, and what that means.
#[derive(serde::Serialize, Clone, Debug, Default)]
pub struct Builds {
    pub server: Option<Build>,
    pub here: Option<Build>,
    /// away: no server answers · once: it can't update itself yet (`command` does it the first
    /// time) · no-program: this PC has no standalone server program to send · same · older (the
    /// server's code) · newer (another PC updated it)
    pub state: String,
    pub command: String,
}

fn health_of(base: &str) -> Result<Build> {
    agent(6).get(&format!("{base}/api/health")).call().map_err(api_error)?.into_json().context("the server's answer isn't JSON")
}

pub fn builds(cfg: &Config) -> Builds {
    let mut b = Builds::default();
    let Some(s) = active(cfg) else {
        b.state = "away".into();
        return b;
    };
    b.server = health_of(&s.base).ok();
    b.here = program_here().map(|(_, h)| h);
    b.state = match (&b.server, &b.here) {
        (None, _) => "away",
        (Some(srv), _) if !srv.features.iter().any(|f| f == "self-update") => {
            b.command = deploy_command(&s.base);
            "once"
        }
        (Some(_), None) => "no-program",
        (Some(srv), Some(here)) if srv.stamp == here.stamp => "same",
        (Some(_), Some(here)) if here.libc != "musl" => "no-program",
        (Some(srv), Some(here)) if srv.built < here.built => "older",
        _ => "newer",
    }
    .into();
    b
}

/// Send this PC's server program to the server, which starts it in place of its own, and wait
/// until it answers with it. Returns what the server runs then.
pub fn update_server(cfg: &Config, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<Build> {
    let s = require(cfg)?;
    let (program, here) = program_here().context("this PC has no server program to send: install.sh builds one (or scripts/build-server.sh)")?;
    let before = health_of(&s.base)?;
    if !before.features.iter().any(|f| f == "self-update") {
        bail!("{}", too_old("can't take a new program from the app", &s.base));
    }
    if before.stamp == here.stamp {
        return Ok(before);
    }
    status("Sending the new server program");
    s.upload::<Build>("/server-update", &program, &Cancel::default(), cb)?;
    status("Waiting for the server to start again");
    let t0 = Instant::now();
    std::thread::sleep(Duration::from_secs(2));
    loop {
        if let Ok(h) = health_of(&s.base) {
            if h.stamp == here.stamp {
                *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = None;
                return Ok(h);
            }
            if h.stamp == before.stamp && t0.elapsed() > Duration::from_secs(45) {
                bail!("the server went back to its old program: the new one didn't stay up. Its log says why (Container Manager > steam-fan-server > Log)");
            }
        }
        if t0.elapsed() > Duration::from_secs(90) {
            bail!("the server didn't answer again within 90 seconds: look at the container in Container Manager (steam-fan-server)");
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Forget which address answered (after the settings change).
pub fn forget() {
    crate::reach::forget("servers:");
}

/// The server, or why there's none.
pub fn require(cfg: &Config) -> Result<Server> {
    active(cfg).with_context(|| format!("Steam-Fan-Server isn't reachable (tried {})", cfg.servers.join(", ")))
}

/// The server for moving a lot of data (adding a game, copying one to this PC): an address on
/// the home network when one answers now, else the one in use. The address in use is
/// remembered for a minute; when the home one missed its moment (Wi-Fi, the server restarting),
/// that was Tailscale's, which goes the same way with two layers of encryption more, and makes
/// an archive go whole for the NAS to unpack instead of unpacked here.
fn for_big(cfg: &Config) -> Result<Server> {
    let s = require(cfg)?;
    if nearby(&s) {
        return Ok(s);
    }
    for base in cfg.servers.iter().map(|b| clean(b)) {
        let home = Server { base, token: s.token.clone(), pool: None };
        if nearby(&home) && answers(&home.base) {
            return Ok(home);
        }
    }
    Ok(s)
}

/// No answer, or cut off part-way: the connection, not something the server said.
#[derive(Debug)]
struct Lost(String);

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Lost {}

/// Was it only the connection that broke off (trying again can help)?
pub(crate) fn lost(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Lost>().is_some()
}

/// Try again when the connection breaks off for a moment (Wi-Fi): one slow answer isn't the end of
/// a whole backup. Only for what can be done twice.
fn steady<T>(mut what: impl FnMut() -> Result<T>) -> Result<T> {
    let mut wait = [1, 3, 8].into_iter();
    loop {
        match what() {
            Err(e) if lost(&e) => match wait.next() {
                Some(s) => std::thread::sleep(Duration::from_secs(if cfg!(test) { 0 } else { s })),
                None => return Err(e),
            },
            x => return x,
        }
    }
}

fn api_error(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::Status(401, _) => anyhow::anyhow!("this PC isn't paired with Steam-Fan-Server: pair it in Settings"),
        ureq::Error::Status(code, r) => {
            let text = r.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(String::from))
                .unwrap_or_else(|| format!("the server answered {code}"));
            anyhow::anyhow!(msg)
        }
        e => {
            // no answer at all: maybe it went away; asked again at the next look
            crate::reach::doubt("servers:");
            Lost(format!("{:#}", crate::source::net_error("http://steam-fan-server", e))).into()
        }
    }
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("{}/api{path}", self.base)
    }
    fn req(&self, method: &str, path: &str, read_secs: u64) -> ureq::Request {
        let agent = self.pool.clone().unwrap_or_else(|| agent(read_secs));
        agent.request(method, &self.url(path)).set("Authorization", &format!("Bearer {}", self.token))
    }

    /// The same server for many downloads: its connections are used again, instead of a new one
    /// for every file.
    fn pooled(self) -> Server {
        let pool = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(4))
            .timeout_read(Duration::from_secs(60))
            .max_idle_connections_per_host(crate::downloads::FIRST)
            .build();
        Server { pool: Some(pool), ..self }
    }

    pub fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.req("GET", path, 120).call().map_err(api_error)?.into_json().context("the server's answer isn't JSON")
    }

    /// A guest sends nothing. (The server refuses it too; this says so before anything goes there.)
    fn may_change(&self) -> Result<()> {
        if self.token.starts_with(GUEST) {
            bail!("{GUEST_NO}");
        }
        Ok(())
    }

    pub fn send_json<T: DeserializeOwned>(&self, method: &str, path: &str, body: serde_json::Value) -> Result<T> {
        self.may_change()?;
        self.req(method, path, 120).send_json(body).map_err(api_error)?.into_json().context("the server's answer isn't JSON")
    }

    pub fn post<T: DeserializeOwned>(&self, path: &str, body: serde_json::Value) -> Result<T> {
        self.send_json("POST", path, body)
    }

    pub fn get_bytes(&self, path: &str) -> Result<Vec<u8>> {
        let mut v = vec![];
        self.req("GET", path, 120).call().map_err(api_error)?.into_reader().read_to_end(&mut v)?;
        Ok(v)
    }

    pub fn post_bytes(&self, path: &str, bytes: &[u8]) -> Result<()> {
        self.may_change()?;
        self.req("POST", path, 300).send_bytes(bytes).map_err(api_error)?;
        Ok(())
    }

    pub fn put_bytes(&self, path: &str, bytes: &[u8]) -> Result<()> {
        self.may_change()?;
        self.req("PUT", path, 120).send_bytes(bytes).map_err(api_error)?;
        Ok(())
    }

    pub fn delete(&self, path: &str) -> Result<()> {
        self.may_change()?;
        self.req("DELETE", path, 60).call().map_err(api_error)?;
        Ok(())
    }

    /// Send a file as the body of a request (game archives: streamed, not read into memory).
    pub fn upload<T: DeserializeOwned>(&self, path: &str, file: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<T> {
        let size = fs::metadata(file)?.len();
        self.upload_from(path, fs::File::open(file)?, size, cancel, cb)
    }

    /// `upload`, of `size` bytes read from `from`.
    pub fn upload_from<T: DeserializeOwned>(&self, path: &str, from: impl Read, size: u64, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<T> {
        struct Counting<'a, R> {
            f: R,
            p: Progress,
            cb: &'a mut dyn FnMut(&Progress),
            cancel: &'a Cancel,
            last: std::time::Instant,
        }
        impl<R: Read> Read for Counting<'_, R> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.cancel.is_cancelled() {
                    return Err(std::io::Error::other("stopped"));
                }
                let n = self.f.read(buf)?;
                self.p.done_bytes += n as u64;
                if n == 0 || self.last.elapsed().as_millis() > 150 {
                    (self.cb)(&self.p);
                    self.last = std::time::Instant::now();
                }
                Ok(n)
            }
        }
        self.may_change()?;
        let p = Progress { total_bytes: size, total_files: 1, current: "sending to the server".into(), ..Default::default() };
        let r = Counting { f: from, p, cb, cancel, last: std::time::Instant::now() };
        self.req("POST", path, 3600)
            .set("Content-Length", &size.to_string())
            .send(r)
            .map_err(|e| match &e {
                // cut off while sending: the server ended it (or restarted, or the network dropped)
                ureq::Error::Transport(t) if t.kind() == ureq::ErrorKind::Io && !cancel.is_cancelled() => Lost(
                    "the server stopped taking the file part-way. It may have refused it: the reason is in its log \
                     (Container Manager → Container → steam-fan-server → Log, or `docker logs steam-fan-server`)"
                        .into(),
                )
                .into(),
                _ => api_error(e),
            })?
            .into_json()
            .context("the server's answer isn't JSON")
    }

    /// Download into `dst`, resuming a cut-off download (`.steam-fan-part` next to it).
    /// The file gets `mtime` as its date, so later checks see it's the same as the server's.
    /// A file from the server. When the connection breaks off or nothing comes any more (Wi-Fi),
    /// it goes on from there by itself, and gives up after five tries that brought nothing.
    pub fn download(&self, path: &str, dst: &Path, size: u64, mtime: i64, cancel: &Cancel, on_bytes: &mut dyn FnMut(u64)) -> Result<()> {
        let (mut told, mut before, mut tries) = (0, 0, 0);
        loop {
            let e = match self.download_once(path, dst, size, mtime, cancel, &mut told, on_bytes) {
                Err(e) if lost(&e) && !cancel.is_cancelled() => e,
                x => return x,
            };
            tries = if told > before { 1 } else { tries + 1 };
            before = told;
            if tries > 5 {
                return Err(e.context(format!("{} didn't arrive completely; the next try goes on from here", dst.file_name().unwrap_or_default().to_string_lossy())));
            }
            for _ in 0..if cfg!(test) { 0 } else { tries * 10 } {
                if cancel.is_cancelled() {
                    bail!("stopped");
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }

    /// One try of `download`. `told`: how much of the file `on_bytes` knows of already.
    #[allow(clippy::too_many_arguments)]
    fn download_once(&self, path: &str, dst: &Path, size: u64, mtime: i64, cancel: &Cancel, told: &mut u64, on_bytes: &mut dyn FnMut(u64)) -> Result<()> {
        fs::create_dir_all(dst.parent().context("no folder")?)?;
        let part = dst.with_file_name(format!(".{}.steam-fan-part", dst.file_name().unwrap().to_string_lossy()));
        let mut have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if have > size {
            have = 0;
        }
        let mut req = self.req("GET", path, 60);
        if have > 0 {
            req = req.set("Range", &format!("bytes={have}-"));
        }
        let resp = req.call().map_err(api_error)?;
        let resumed = resp.status() == 206;
        let mut out = if resumed {
            fs::OpenOptions::new().append(true).open(&part)?
        } else {
            have = 0;
            fs::File::create(&part)?
        };
        let mut tell = |have: u64| {
            if have > *told {
                on_bytes(have - *told);
                *told = have;
            }
        };
        tell(have);
        let mut rd = resp.into_reader();
        let mut buf = vec![0u8; PIECE];
        loop {
            if cancel.is_cancelled() {
                bail!("stopped");
            }
            let n = match rd.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => return Err(Lost(format!("the connection to the server broke off ({e})")).into()),
            };
            out.write_all(&buf[..n])?;
            have += n as u64;
            tell(have);
        }
        out.flush()?;
        if mtime > 0 {
            out.set_modified(UNIX_EPOCH + Duration::from_secs(mtime as u64))?;
        }
        drop(out);
        let got = fs::metadata(&part)?.len();
        if got < size {
            return Err(Lost(format!("{} arrived incomplete ({got} of {size} bytes)", dst.display())).into());
        }
        if got != size {
            bail!("{} arrived incomplete ({got} of {size} bytes); press Play again to resume", dst.display());
        }
        crate::platform::runnable(&part);
        fs::rename(&part, dst)?;
        Ok(())
    }

    /// Follow a job on the server until it's done.
    pub fn wait(&self, job: u64, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
        #[derive(Deserialize)]
        struct J {
            status: String,
            done: bool,
            error: Option<String>,
            result: Option<String>,
            done_bytes: u64,
            total_bytes: u64,
        }
        let mut last = String::new();
        loop {
            if cancel.is_cancelled() {
                let _: Result<bool> = self.post("/job/cancel", serde_json::json!({ "id": job }));
                bail!("stopped");
            }
            let j: J = self.get_json(&format!("/job?id={job}"))?;
            if j.status != last {
                status(&j.status);
                last = j.status.clone();
            }
            if j.total_bytes > 0 {
                cb(&Progress { done_bytes: j.done_bytes, total_bytes: j.total_bytes, ..Default::default() });
            }
            if j.done {
                return match j.error {
                    Some(e) => Err(anyhow::anyhow!(e)),
                    None => Ok(j.result.unwrap_or_default()),
                };
            }
            std::thread::sleep(Duration::from_millis(700));
        }
    }

    /// Start a job and follow it.
    pub fn run(&self, path: &str, body: serde_json::Value, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
        #[derive(Deserialize)]
        struct Started {
            job: u64,
        }
        let s: Started = self.post(path, body)?;
        self.wait(s.job, cancel, status, cb)
    }
}

/// Something the server is busy with.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ServerJob {
    pub id: u64,
    pub title: String,
    pub waiting: bool,
    pub status: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub fraction: Option<f32>,
    pub done: bool,
}

/// What the server is busy with, for every PC.
pub fn jobs(cfg: &Config) -> Result<Vec<ServerJob>> {
    require(cfg)?.get_json("/jobs")
}

pub fn job_cancel(cfg: &Config, id: u64) -> Result<()> {
    let _: bool = require(cfg)?.post("/job/cancel", serde_json::json!({ "id": id }))?;
    Ok(())
}

// ---------------------------------------------------------------- games that update themselves

fn require_game_updates(cfg: &Config) -> Result<Server> {
    let s = require(cfg)?;
    if !server_can(cfg, "game-updates")? {
        bail!("Steam-Fan-Server is too old to update games that update themselves: update it first (Settings › Update server, or: steam-fan server update)");
    }
    Ok(s)
}

/// The version a self-updating game has on the shelf (None: it doesn't update itself, or the
/// server is too old to tell).
pub fn game_update_here(cfg: &Config, g: &Game) -> Result<Option<crate::game_updater::Here>> {
    let s = require(cfg)?;
    if !server_can(cfg, "game-updates")? {
        return Ok(None);
    }
    s.get_json(&format!("/game-update?id={}", q(&g.id)))
}

/// What the game's update server has, and what updating the shelf copy would change.
pub fn game_update_check(cfg: &Config, g: &Game) -> Result<crate::game_updater::News> {
    require_game_updates(cfg)?.post("/game-update/check", serde_json::json!({ "id": g.id }))
}

/// The server puts the newest version on the shelf copy (from the game's update server).
pub fn game_update(cfg: &Config, g: &Game, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    require_game_updates(cfg)?.run("/game-update", serde_json::json!({ "id": g.id, "auto": false }), cancel, status, cb)
}

/// After the game updated itself on this PC: the server gives the shelf the same update, if
/// there's a newer version (and it wasn't undone there). Doesn't wait for it.
pub fn game_update_auto(cfg: &Config, g: &Game) -> Result<String> {
    #[derive(Deserialize)]
    struct M {
        job: Option<u64>,
        #[serde(default)]
        msg: String,
    }
    let m: M = require_game_updates(cfg)?.post("/game-update", serde_json::json!({ "id": g.id, "auto": true }))?;
    Ok(match m.job {
        Some(_) => "the game updated itself here: the shelf is getting the same update".into(),
        None => m.msg,
    })
}

/// Put back the shelf copy's version from before its last update.
pub fn game_update_undo(cfg: &Config, g: &Game, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    require_game_updates(cfg)?.run("/game-update/undo", serde_json::json!({ "id": g.id }), cancel, status, cb)
}

// ---------------------------------------------------------------- recomps

/// What a server that has a Recomps section says it knows.
pub const RECOMPS: &str = "recomps";
/// Replaces a recomp without throwing away what was built for it.
pub const RECOMP_UPDATE: &str = "recomp-update";

pub fn recomps_ready(cfg: &Config) -> Result<()> {
    if !server_can(cfg, RECOMPS)? {
        bail!("Steam-Fan-Server on the NAS is older than Recomps: press Update server (Settings › Steam-Fan-Server) first");
    }
    Ok(())
}

/// Whether the shelf has a recomp finished.
pub fn recomp(cfg: &Config, g: &Game) -> Result<crate::recomps::Shelf> {
    recomps_ready(cfg)?;
    require(cfg)?.get_json(&format!("/recomp?id={}{}", q(&g.id), system(cfg)))
}

/// Send what this PC built for a recomp (or a part of it).
pub(crate) fn recomp_send(cfg: &Config, g: &Game, files: crate::folder_stream::Sender, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    let s = for_big(cfg)?;
    let size = files.len();
    s.upload_from(&format!("/recomp?id={}{}", q(&g.id), system(cfg)), files, size, cancel, cb)
}

// ---------------------------------------------------------------- programs for other systems

/// A PC says what it runs: the server puts its program of a game together with the files they all
/// use (`programs`). An older server knows only Windows, and doesn't look at the others.
fn system(cfg: &Config) -> String {
    if cfg.server_mode() { format!("&system={}", crate::programs::System::here().key()) } else { String::new() }
}

fn programs_ready(cfg: &Config) -> Result<Server> {
    if !server_can(cfg, crate::programs::FEATURE)? {
        bail!("Steam-Fan-Server on the NAS is older than this: press Update server (Settings › Steam-Fan-Server) first");
    }
    require(cfg)
}

/// A game's programs on the server's shelf.
pub fn programs(cfg: &Config, g: &Game) -> Result<crate::programs::State> {
    programs_ready(cfg)?.get_json(&format!("/programs?id={}", q(&g.id)))
}

/// The files in the game's own folder there, whatever this PC runs.
pub(crate) fn own_files(cfg: &Config, g: &Game) -> Result<Vec<FileEntry>> {
    Ok(require(cfg)?.get_json::<RemoteManifest>(&format!("/manifest?id={}", q(&g.id)))?.files)
}

pub(crate) fn program_send(cfg: &Config, g: &Game, sys: crate::programs::System, files: crate::folder_stream::Sender, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let size = files.len();
    for_big(cfg)?.upload_from(&format!("/programs?id={}&system={}", q(&g.id), sys.key()), files, size, cancel, cb)
}

pub(crate) fn program_remove(cfg: &Config, g: &Game, sys: crate::programs::System) -> Result<String> {
    programs_ready(cfg)?.post("/programs/remove", serde_json::json!({ "id": g.id, "system": sys.key() }))
}

// ---------------------------------------------------------------- mods

/// What a server that keeps mods says it knows.
pub const MODS: &str = "mods";

/// Can the server keep mods?
pub fn mods_ready(cfg: &Config) -> Result<()> {
    if !server_can(cfg, MODS)? {
        bail!("Steam-Fan-Server on the NAS is older than mods: press Update server (Settings › Steam-Fan-Server) first, then mods can be added and removed here");
    }
    Ok(())
}

/// A game's mods on the server's shelf.
pub fn mods(cfg: &Config, g: &Game) -> Result<crate::mods::State> {
    require(cfg)?.get_json(&format!("/mods?id={}", q(&g.id)))
}

/// Only the notes about them (asked before each Play).
pub fn mod_notes(cfg: &Config, g: &Game) -> Result<crate::mods::Notes> {
    require(cfg)?.get_json(&format!("/mods/notes?id={}", q(&g.id)))
}

/// Send a mod, laid out in `dir` as it goes in the game.
pub fn mod_send(cfg: &Config, g: &Game, dir: &Path, name: &str, source: &str, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let s = for_big(cfg)?;
    status("sending it to the server");
    let files = crate::folder_stream::Sender::new(dir)?;
    let size = files.len();
    s.upload_from(&format!("/mods?id={}&name={}&source={}", q(&g.id), q(name), q(source)), files, size, cancel, cb)
}

pub fn mod_remove(cfg: &Config, g: &Game, key: &str) -> Result<String> {
    mods_ready(cfg)?;
    require(cfg)?.post("/mods/remove", serde_json::json!({ "id": g.id, "key": key }))
}

/// One file of a mod, into this PC's copy of the game.
pub fn mod_file(cfg: &Config, g: &Game, f: &crate::mods::ModFile, to: &Path) -> Result<()> {
    for_big(cfg)?.download(&format!("/file?id={}&path={}", q(&g.id), q(&f.path)), to, f.size, f.mtime, &Cancel::default(), &mut |_| {})
}

fn save_history_ready(cfg: &Config) -> Result<Server> {
    if !server_can(cfg, crate::save_history::FEATURE)? {
        bail!("Steam-Fan-Server on the NAS is older than the save history: press Update server (Settings › Steam-Fan-Server) first");
    }
    require(cfg)
}

/// A game's earlier saves.
pub fn save_history(cfg: &Config, g: &Game) -> Result<crate::save_history::State> {
    save_history_ready(cfg)?.get_json(&format!("/save-history?id={}&os={}", q(&g.id), crate::emulators::this_os()))
}

/// Go back to one, on the server's shelf.
pub fn save_back(cfg: &Config, g: &Game, key: &str) -> Result<crate::save_history::Changed> {
    save_history_ready(cfg)?.post("/save-history/back", serde_json::json!({ "id": g.id, "os": crate::emulators::this_os(), "key": key }))
}

/// Can the server keep a game's extras?
fn kept_ready(cfg: &Config) -> Result<Server> {
    if !server_can(cfg, crate::kept::FEATURE)? {
        bail!("Steam-Fan-Server on the NAS is older than extras: press Update server (Settings › Steam-Fan-Server) first");
    }
    require(cfg)
}

/// A game's extras on the server's shelf.
pub fn kept(cfg: &Config, g: &Game) -> Result<crate::kept::State> {
    kept_ready(cfg)?.get_json(&format!("/kept?id={}", q(&g.id)))
}

/// Send one: a file or a folder.
pub fn kept_send(cfg: &Config, g: &Game, files: crate::folder_stream::Sender, place: crate::kept::Place, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let size = files.len();
    for_big(cfg)?.upload_from(&format!("/kept?id={}&place={}", q(&g.id), q(place.folder())), files, size, cancel, cb)
}

pub fn kept_remove(cfg: &Config, g: &Game, key: &str) -> Result<String> {
    kept_ready(cfg)?.post("/kept/remove", serde_json::json!({ "id": g.id, "key": key }))
}

pub fn kept_sort(cfg: &Config, g: &Game, key: &str, place: crate::kept::Place) -> Result<String> {
    kept_ready(cfg)?.post("/kept/sort", serde_json::json!({ "id": g.id, "key": key, "place": place.folder() }))
}

pub fn kept_rename(cfg: &Config, g: &Game, key: &str, name: &str) -> Result<String> {
    game_files_ready(cfg)?.post("/kept/rename", serde_json::json!({ "id": g.id, "key": key, "name": name }))
}

/// Can the server change single files of a game, and rename its extras?
pub fn game_files_ready(cfg: &Config) -> Result<Server> {
    if !server_can(cfg, crate::game_files::FEATURE)? {
        bail!("Steam-Fan-Server on the NAS is older than this: press Update server (Settings › Steam-Fan-Server), or run: steam-fan server update");
    }
    require(cfg)
}

/// Send files that go into a game's folder on the shelf.
pub fn game_files_send(cfg: &Config, g: &Game, files: crate::folder_stream::Sender, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let size = files.len();
    for_big(cfg)?.upload_from(&format!("/game-files?id={}", q(&g.id)), files, size, cancel, cb)
}

pub fn game_files_remove(cfg: &Config, g: &Game, rels: &[String]) -> Result<String> {
    game_files_ready(cfg)?.post("/game-files/remove", serde_json::json!({ "id": g.id, "files": rels }))
}

pub fn game_files_rename(cfg: &Config, g: &Game, rel: &str, new: &str) -> Result<String> {
    game_files_ready(cfg)?.post("/game-files/rename", serde_json::json!({ "id": g.id, "file": rel, "name": new }))
}

/// The files of one.
pub fn kept_parts(cfg: &Config, g: &Game, key: &str) -> Result<Vec<crate::kept::Part>> {
    kept_ready(cfg)?.get_json(&format!("/kept/files?id={}&key={}", q(&g.id), q(key)))
}

/// Download one, to `dst` (its own name there). What arrived before a cut-off is kept.
pub fn kept_get(cfg: &Config, g: &Game, key: &str, files: &[crate::kept::Part], dst: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    let s = for_big(cfg)?;
    let mut p = Progress { total_bytes: files.iter().map(|f| f.size).sum(), total_files: files.len() as u64, ..Default::default() };
    // a folder has its name once all of it is here
    let part = dst.with_file_name(format!(".{}.steam-fan-part", dst.file_name().context("no name")?.to_string_lossy()));
    let folder = !files.iter().any(|f| f.path == key);
    for f in files {
        let to = match f.path.strip_prefix(key).and_then(|r| r.strip_prefix('/')) {
            Some(rel) if Path::new(rel).components().all(|c| matches!(c, std::path::Component::Normal(_))) => part.join(rel),
            None if f.path == key => dst.to_path_buf(),
            _ => bail!("the server named a file that isn't one of {key}: {:?}", f.path),
        };
        p.current = f.path.rsplit('/').next().unwrap_or(&f.path).to_string();
        if fs::metadata(&to).is_ok_and(|m| m.len() == f.size) {
            p.done_bytes += f.size; // here since the last try
        } else {
            let id = format!("{}{}", crate::kept::REMOTE, g.id);
            s.download(&format!("/file?id={}&path={}", q(&id), q(&f.path)), &to, f.size, f.mtime, cancel, &mut |n| {
                p.done_bytes += n;
                cb(&p);
            })?;
        }
        p.done_files += 1;
        cb(&p);
    }
    if folder {
        fs::rename(&part, dst)?;
    }
    Ok(())
}

/// The updates and DLC the server's shelf has for an emulator game.
pub fn extras(cfg: &Config, g: &Game) -> Result<crate::extras::Found> {
    let s = require(cfg)?;
    if !server_can(cfg, crate::extras::FEATURE)? {
        bail!("Steam-Fan-Server on the NAS is older than this: press Update server (Settings › Steam-Fan-Server), then updates and DLC on the shelf are found too");
    }
    s.get_json(&format!("/extras?id={}", q(&g.id)))
}

/// One file of a game's folder on the server.
#[allow(clippy::too_many_arguments)]
pub fn game_file(cfg: &Config, g: &Game, path: &str, size: u64, mtime: i64, to: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    let mut p = Progress { total_bytes: size, total_files: 1, current: path.to_string(), ..Default::default() };
    let mut on = |n: u64| {
        p.done_bytes += n;
        cb(&p);
    };
    for_big(cfg)?.download(&format!("/file?id={}&path={}", q(&g.id), q(path)), to, size, mtime, cancel, &mut on)
}

/// Pair this PC with a server: with the code from `steam-fan-server pair` on the NAS, or as a
/// guest with the guest code (it has letters in it). The token is kept in the secrets file.
pub fn pair(base: &str, code: &str, device: &str) -> Result<()> {
    let base = clean(base);
    // a guest code would only take away what this PC can do now
    if code.chars().any(|c| c.is_ascii_alphabetic()) {
        let s = Server { base: base.clone(), token: secrets::get(TOKEN), pool: None };
        if !s.token.is_empty() && !s.token.starts_with(GUEST) && s.get_json::<serde_json::Value>("/devices").is_ok() {
            bail!("this PC is paired with that server already and can do everything there: the guest code is for other PCs");
        }
    }
    let r = agent(20)
        .post(&format!("{base}/api/pair"))
        .send_json(serde_json::json!({ "code": code.trim(), "device": device }))
        .map_err(api_error)?;
    let v: serde_json::Value = r.into_json()?;
    let token = v.get("token").and_then(|t| t.as_str()).context("the server sent no token")?;
    secrets::set(TOKEN, token)?;
    forget();
    Ok(())
}

/// The guest code of a server, and the PCs that came in with it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Guests {
    /// "": nobody can pair as a guest.
    pub code: String,
    /// They see the Steam games too.
    pub steam: bool,
    pub pcs: Vec<GuestPc>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct GuestPc {
    pub name: String,
    pub paired: u64,
    pub last_seen: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum GuestsChange {
    /// Another code. Who's in stays in.
    NewCode,
    /// No code: nobody new gets in.
    NoCode,
    Steam(bool),
    /// This PC isn't a guest any more.
    Remove(String),
}

fn guests_ready(cfg: &Config) -> Result<Server> {
    let s = require(cfg)?;
    if !server_can(cfg, GUESTS)? {
        bail!("Steam-Fan-Server on the NAS is older than guests: press Update server first");
    }
    Ok(s)
}

pub fn guests(cfg: &Config) -> Result<Guests> {
    guests_ready(cfg)?.get_json("/guests")
}

pub fn guests_change(cfg: &Config, c: &GuestsChange) -> Result<Guests> {
    guests_ready(cfg)?.post("/guests", serde_json::to_value(c)?)
}

/// This computer's name, for pairing.
pub fn device_name() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .or_else(|| fs::read_to_string("/etc/hostname").ok())
        // (a Mac has neither)
        .or_else(sysinfo::System::host_name)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "PC".into())
}

// ---------------------------------------------------------------- the library

#[derive(Deserialize)]
struct Snapshot {
    games: Vec<Game>,
    #[serde(default)]
    info: HashMap<String, Info>,
    #[serde(default)]
    art: HashMap<String, Vec<(Art, i64)>>,
    #[serde(default)]
    screenshots: HashMap<String, Vec<String>>,
    /// Each version's own info and pictures, by the version's id.
    #[serde(default)]
    own: HashMap<String, (Info, Vec<(Art, i64)>)>,
    /// Each version's own screenshots (an older server doesn't send them).
    #[serde(default)]
    own_shots: HashMap<String, Vec<String>>,
    /// The folders on the shelf, empty ones too (`fangames/Sonic/Classic`).
    #[serde(default)]
    folders: Vec<String>,
    /// The programs for other systems than the game's own, by its id. (`windows`: all an older server
    /// knows.)
    #[serde(default)]
    programs: HashMap<String, BTreeMap<crate::programs::System, String>>,
    #[serde(default)]
    windows: HashMap<String, String>,
}

const REMOTE_ART: &str = "server-art.json";
const REMOTE_SHOTS: &str = "server-screenshots.json";

/// The library from the server: stored as if the shelf had been read here.
pub fn refresh(cfg: &Config, db: &mut Db) -> Result<crate::library::RefreshReport> {
    let s = require(cfg)?;
    // changes made here while the server was away go first; any still waiting aren't undone
    if let Err(e) = crate::pending::flush(cfg, db) {
        eprintln!("changes kept on this PC weren't all sent: {e:#}");
    }
    let mut snap: Snapshot = s.get_json("/snapshot")?;
    // the program this PC starts: the game's own, or its own system's beside it
    let known = db.programs()?;
    for g in snap.games.iter_mut().filter(|g| g.kind.is_program()) {
        let mut beside = snap.programs.remove(&g.id).unwrap_or_default();
        if let Some(p) = snap.windows.remove(&g.id) {
            beside.insert(crate::programs::System::Windows, p);
        }
        if let Some((p, on)) = crate::programs::here_it_is(cfg, g, &beside, known.get(&g.id)) {
            (g.program, g.platform) = (p, on);
        }
    }
    for g in &snap.games {
        db.set_program(&g.id, &g.program, g.platform)?;
        if g.built > 0 {
            db.set_built(&g.id, g.built)?;
        }
    }
    let n = snap.games.len();
    let mut groups = HashMap::new();
    groups.insert("server".to_string(), GroupScan { path: "server".into(), mtime: 0, form: crate::shelf::FORM, subgroups: vec![], games: snap.games.clone(), folders: snap.folders.clone() });
    db.save_groups(&groups)?;
    // info, and which pictures and screenshots each entry has
    for t in crate::library::titles(snap.games) {
        let id = t.id();
        let dir = artwork::cache_dir(&t.game);
        fs::create_dir_all(&dir)?;
        if crate::pending::waiting(&id) {
            // a change made here waits to be sent: what the server has would undo it
        } else {
            let mut info = snap.info.get(&id).cloned();
            if let Some(v) = cfg.guest().then(|| crate::library::version_here(&t.game)).flatten() {
                info.get_or_insert_default().default_version = v;
            }
            match info {
                Some(i) => fs::write(dir.join("info.toml"), toml::to_string_pretty(&i)?)?,
                None => {
                    let _ = fs::remove_file(dir.join("info.toml"));
                }
            }
            fs::write(dir.join(REMOTE_ART), serde_json::to_string(snap.art.get(&id).unwrap_or(&vec![]))?)?;
            fs::write(dir.join(REMOTE_SHOTS), serde_json::to_string(snap.screenshots.get(&id).unwrap_or(&vec![]))?)?;
        }
        for v in &t.versions {
            let (i, a) = snap.own.get(&v.id).cloned().unwrap_or_default();
            crate::own::remember_remote(v, &i, &a, snap.own_shots.get(&v.id).map(|s| &s[..]).unwrap_or(&[]))?;
        }
    }
    Ok(crate::library::RefreshReport { complete: true, games: n, ..Default::default() })
}

/// The pictures the server has for a game, as last heard from it (no network).
/// None: nothing heard from a server about this game.
pub fn art_kinds(g: &Game) -> Option<Vec<Art>> {
    Some(listed(&artwork::cache_dir(g))?.into_iter().map(|(a, _)| a).collect())
}

/// The pictures the server has, as last heard from it, with their dates: read from a picture
/// cache folder. None: nothing heard about this one.
pub(crate) fn listed(dir: &Path) -> Option<Vec<(Art, i64)>> {
    serde_json::from_str(&fs::read_to_string(dir.join(REMOTE_ART)).ok()?).ok()
}

/// One thread at a time brings a picture: what's on screen and the "artwork" job can want the
/// same one, and the second then finds it there.
fn bringing(dir: &Path, stem: &str) -> std::sync::MutexGuard<'static, ()> {
    static LOCKS: [Mutex<()>; 64] = [const { Mutex::new(()) }; 64];
    let n = crc32fast::hash(format!("{}/{stem}", dir.display()).as_bytes()) as usize;
    LOCKS[n % LOCKS.len()].lock().unwrap_or_else(|e| e.into_inner())
}

/// At most this many pictures for the window are fetched at once.
const ON_SCREEN: u32 = 6;
static FETCHING: (Mutex<u32>, std::sync::Condvar) = (Mutex::new(0), std::sync::Condvar::new());

struct Turn;
impl Turn {
    fn take() -> Turn {
        let mut n = FETCHING.0.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= ON_SCREEN {
            n = FETCHING.1.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        Turn
    }
}
impl Drop for Turn {
    fn drop(&mut self) {
        *FETCHING.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        FETCHING.1.notify_one();
    }
}

/// Is a picture from the server here, as new as the server's?
fn is_fresh(p: &Path, date: i64) -> bool {
    p.is_file() && crate::shelf::mtime(p) / 1_000_000_000 >= date
}

/// Keep a picture from the server, with the server's date: whole or not at all, since the window
/// may be reading it. One of another type with the same name goes.
pub(crate) fn keep_picture(dir: &Path, stem: &str, bytes: &[u8], date: i64) -> Result<PathBuf> {
    let ext = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::WebP) => "webp",
        _ => "png",
    };
    let (p, part) = (dir.join(format!("{stem}.{ext}")), dir.join(format!(".{stem}.part")));
    fs::write(&part, bytes)?;
    fs::File::options().write(true).open(&part)?.set_modified(UNIX_EPOCH + Duration::from_secs(date.max(0) as u64))?;
    fs::rename(&part, &p)?;
    for e in artwork::EXTS.iter().filter(|e| **e != ext) {
        let _ = fs::remove_file(dir.join(format!("{stem}.{e}")));
    }
    artwork::forget_views(dir, stem);
    Ok(p)
}

/// Bring one of a game's pictures (`want`: what the server has), if it isn't here yet or the
/// server's is newer; one the server took away goes. Returns whether anything changed.
fn bring(cfg: &Config, g: &Game, a: Art, want: &[(Art, i64)]) -> Result<bool> {
    let dir = artwork::cache_dir(g);
    let _one = bringing(&dir, a.name());
    let have = artwork::pick_in(&dir, a);
    let small = dir.join("cover-thumb.jpg");
    let Some((_, date)) = want.iter().find(|(k, _)| *k == a) else {
        if a == Art::Cover {
            let _ = fs::remove_file(small);
        }
        return Ok(have.is_some_and(|p| fs::remove_file(p).is_ok()));
    };
    if have.is_some_and(|p| is_fresh(&p, *date)) {
        return Ok(false);
    }
    let bytes = require(cfg)?.get_bytes(&format!("/art?id={}&kind={}", q(&g.title_id()), a.name()))?;
    keep_picture(&dir, a.name(), &bytes, *date)?;
    // (the small copy that came before it, with the same date, is of this one)
    if a == Art::Cover && crate::shelf::mtime(&small) / 1_000_000_000 != *date {
        let _ = fs::remove_file(small);
    }
    Ok(true)
}

/// Bring a game's pictures from the server into the artwork cache (only new or changed ones).
/// Returns whether anything changed.
/// Not while a change made here waits for the server (it would be undone).
pub fn fetch_art(cfg: &Config, g: &Game) -> Result<bool> {
    if crate::pending::waiting(&g.title_id()) {
        return Ok(false);
    }
    let Some(want) = listed(&artwork::cache_dir(g)) else { return Ok(false) };
    let mut changed = false;
    for a in Art::all() {
        changed |= bring(cfg, g, a, &want)?;
    }
    Ok(changed)
}

/// `fetch_art` for one picture: the one that's on screen. When it's here already, the server
/// isn't asked.
pub fn fetch_one(cfg: &Config, g: &Game, a: Art) -> Result<bool> {
    if crate::pending::waiting(&g.title_id()) {
        return Ok(false);
    }
    let dir = artwork::cache_dir(g);
    let Some(want) = listed(&dir) else { return Ok(false) };
    let here = artwork::pick_in(&dir, a);
    match want.iter().find(|(k, _)| *k == a) {
        None if here.is_none() => return Ok(false),
        Some((_, date)) if here.is_some_and(|p| is_fresh(&p, *date)) => return Ok(false),
        _ => {}
    }
    let _turn = Turn::take();
    bring(cfg, g, a, &want)
}

/// The small copy of a game's cover, from the server, while the cover itself isn't here yet: it's
/// thirty times smaller, so a new PC shows its library right away.
pub fn small_cover(cfg: &Config, g: &Game) -> Option<PathBuf> {
    if crate::pending::waiting(&g.title_id()) || artwork::local(g, Art::Cover).is_some() {
        return None;
    }
    let dir = artwork::cache_dir(g);
    let date = listed(&dir)?.into_iter().find(|(k, _)| *k == Art::Cover)?.1;
    let p = dir.join("cover-thumb.jpg");
    let here = || p.is_file() && crate::shelf::mtime(&p) / 1_000_000_000 == date;
    if here() {
        return Some(p);
    }
    let _turn = Turn::take();
    let _one = bringing(&dir, "cover-thumb");
    if here() {
        return Some(p);
    }
    let bytes = require(cfg).ok()?.get_bytes(&format!("/art?id={}&kind=thumb", q(&g.title_id()))).ok()?;
    if !matches!(image::guess_format(&bytes), Ok(image::ImageFormat::Jpeg)) {
        return None;
    }
    keep_picture(&dir, "cover-thumb", &bytes, date).ok()
}

/// Every game's pictures from the server: all the covers first, then everything else (also what
/// single versions have of their own), several games at a time. One after the other, a new PC
/// was busy with the fan games for a long time before it got to the recomps.
/// Returns how each game went, in the order of `titles`.
pub fn fetch_all(cfg: &Config, titles: &[crate::library::Title], status: &mut dyn FnMut(&str)) -> Vec<Result<bool>> {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let mut out: Vec<Result<bool>> = titles.iter().map(|_| Ok(false)).collect();
    // the games on this PC come first, then the recomps (few, and the ones people look for)
    let mut order: Vec<usize> = (0..titles.len()).collect();
    order.sort_by_cached_key(|i| {
        let t = &titles[*i];
        let here = t.game.kind != crate::shelf::Kind::Steam && std::iter::once(&t.game).chain(&t.versions).any(|g| crate::library::is_installed(cfg, g));
        (!here, t.game.kind != crate::shelf::Kind::Recomp)
    });
    let order = &order;
    for covers in [true, false] {
        let what = if covers { "covers" } else { "pictures" };
        let next = AtomicUsize::new(0);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|sc| {
            for _ in 0..4 {
                let (tx, next) = (tx.clone(), &next);
                sc.spawn(move || {
                    while let Some((i, t)) = { order.get(next.fetch_add(1, Relaxed)).map(|i| (*i, &titles[*i])) } {
                        let r = if covers {
                            fetch_one_of_many(cfg, &t.game)
                        } else {
                            t.versions.iter().try_fold(false, |any, v| Ok(any | crate::own::fetch(cfg, v)?)).and_then(|any| Ok(any | fetch_art(cfg, &t.game)?))
                        };
                        let _ = tx.send((i, r));
                    }
                });
            }
            drop(tx);
            for (done, (i, r)) in rx.into_iter().enumerate() {
                if done % 10 == 0 {
                    status(&format!("{what} from the server: {done} of {}", titles.len()));
                }
                out[i] = r.map(|new| new | out[i].as_ref().is_ok_and(|b| *b));
            }
        });
    }
    out
}

/// Everything there is to see of one game: its pictures and screenshots, and the version's own.
fn pictures_of(cfg: &Config, g: &Game) -> Result<()> {
    fetch_art(cfg, g)?;
    let mut all = vec![artwork::Shots::Game(g)];
    if !g.version.is_empty() {
        crate::own::fetch(cfg, g)?;
        all.push(artwork::Shots::Version(g));
    }
    for s in all {
        for name in artwork::shot_names(s) {
            shot(cfg, s, &name)?;
        }
    }
    Ok(())
}

fn fetch_one_of_many(cfg: &Config, g: &Game) -> Result<bool> {
    match listed(&artwork::cache_dir(g)) {
        Some(want) if !crate::pending::waiting(&g.title_id()) => bring(cfg, g, Art::Cover, &want),
        _ => Ok(false),
    }
}

/// After a change: this entry's info, picture list and screenshots again from the server.
/// Not while a change made here waits for the server (it would be undone).
pub fn update_entry(cfg: &Config, g: &Game) -> Result<()> {
    if crate::pending::waiting(&g.title_id()) {
        return Ok(());
    }
    #[derive(Deserialize)]
    struct Entry {
        info: Info,
        art: Vec<(Art, i64)>,
        screenshots: Vec<String>,
    }
    let e: Entry = require(cfg)?.get_json(&format!("/entry?id={}", q(&g.title_id())))?;
    let dir = artwork::cache_dir(g);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("info.toml"), toml::to_string_pretty(&e.info)?)?;
    fs::write(dir.join(REMOTE_ART), serde_json::to_string(&e.art)?)?;
    fs::write(dir.join(REMOTE_SHOTS), serde_json::to_string(&e.screenshots)?)?;
    fetch_art(cfg, g)?;
    Ok(())
}

/// After a version's own pictures or info changed: what the server has for it now.
pub fn update_own(cfg: &Config, v: &Game) -> Result<()> {
    #[derive(Deserialize)]
    struct Own {
        info: Info,
        art: Vec<(Art, i64)>,
        #[serde(default)]
        screenshots: Vec<String>,
    }
    let o: Own = require(cfg)?.get_json(&format!("/entry?id={}&own=1", q(&v.id)))?;
    crate::own::remember_remote(v, &o.info, &o.art, &o.screenshots)?;
    crate::own::fetch(cfg, v)?;
    Ok(())
}

/// One screenshot, from the cache or the server.
pub fn screenshot(cfg: &Config, g: &Game, name: &str) -> Result<PathBuf> {
    shot(cfg, artwork::Shots::Game(g), name)
}

/// One of a game's or a version's screenshots, from the cache or the server.
pub fn shot(cfg: &Config, s: artwork::Shots, name: &str) -> Result<PathBuf> {
    if name.contains('/') || name.contains('\\') || name.starts_with('.') {
        bail!("bad name");
    }
    if let Some(mine) = crate::mine::shot(&s.home(), name) {
        return Ok(mine);
    }
    let p = s.cache().join(name);
    if !p.is_file() {
        let bytes = require(cfg)?.get_bytes(&format!("/art?{}&shot={}", s.query(), q(name)))?;
        fs::create_dir_all(p.parent().unwrap())?;
        fs::write(&p, bytes)?;
    }
    Ok(p)
}

// ---------------------------------------------------------------- game files

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub mtime: i64,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteManifest {
    pub single_file: bool,
    pub total: u64,
    pub checksums: bool,
    pub files: Vec<FileEntry>,
    /// For a guest: the owner's saves in the game's folder, which stay on the shelf.
    #[serde(default)]
    pub left_out: Vec<FileEntry>,
}

pub fn manifest(cfg: &Config, g: &Game) -> Result<RemoteManifest> {
    manifest_from(&require(cfg)?, cfg, g)
}

fn manifest_from(s: &Server, cfg: &Config, g: &Game) -> Result<RemoteManifest> {
    let mut m: RemoteManifest = s.get_json(&manifest_path(cfg, g))?;
    if cfg.guest() {
        // (a server from before 0.7.1 lists them with the rest)
        let owners = crate::saves::owners(g, &[]);
        let (theirs, files): (Vec<_>, Vec<_>) = m.files.into_iter().partition(|f| owners(&f.path));
        m.total -= theirs.iter().map(|f| f.size).sum::<u64>();
        m.files = files;
        m.left_out.extend(theirs);
    }
    Ok(m)
}

fn manifest_path(cfg: &Config, g: &Game) -> String {
    format!("/manifest?id={}{}", q(&g.id), system(cfg))
}

fn secs(p: &Path) -> Option<i64> {
    fs::metadata(p).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// Is this local file the server's (same size and date, as set when it was downloaded)?
pub(crate) fn same(p: &Path, f: &FileEntry) -> bool {
    fs::metadata(p).map_or(false, |m| m.is_file() && m.len() == f.size) && secs(p) == Some(f.mtime)
}

/// One file of a game, checked against its checksum when the server has one.
fn get_checked(s: &Server, system: &str, id: &str, f: &FileEntry, to: &Path, cancel: &Cancel, on: &mut dyn FnMut(i64)) -> Result<()> {
    let path = format!("/file?id={}&path={}{}", q(id), q(&f.path), system);
    let mut again = false;
    loop {
        let mut came = 0;
        s.download(&path, to, f.size, f.mtime, cancel, &mut |n| {
            came += n as i64;
            on(n as i64);
        })?;
        let Some(want) = &f.sha256 else { return Ok(()) };
        if &crate::integrity::hash_file(to, cancel, &mut |_| {})? == want {
            return Ok(());
        }
        if again {
            bail!("{} doesn't match its checksum, also downloaded again: the server's copy may be damaged (Verify it there)", f.path);
        }
        // once more from the start
        again = true;
        on(-came);
        let _ = fs::remove_file(to);
    }
}

/// One file of a game as the server has it, to `to`.
pub fn one_file(cfg: &Config, g: &Game, f: &FileEntry, to: &Path) -> Result<()> {
    get_checked(&for_big(cfg)?, &system(cfg), &g.id, f, to, &Cancel::default(), &mut |_| {})
}

/// Copy a game from the server to this PC: only missing or changed files, each checked
/// against its checksum when the server has one.
pub fn install(cfg: &Config, db: &Db, g: &Game, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    if g.kind.is_program() && !g.program.is_empty() && !crate::programs::plays(g) {
        bail!("{} can't be played on this PC yet: {}", g.name, crate::programs::NONE_YET);
    }
    let s = for_big(cfg)?;
    let m = manifest_from(&s, cfg, g)?;
    let dst = g.local_path(cfg);
    let todo: Vec<&FileEntry> = m.files.iter().filter(|f| !same(&dst.join(&f.path), f)).collect();
    let need: u64 = todo.iter().map(|f| f.size).sum();
    fs::create_dir_all(&dst)?;
    if let Some(free) = crate::transfer::free_space(&dst) {
        if need > free {
            bail!("not enough space: {} needs {}, {} free", g.name, crate::transfer::human(need), crate::transfer::human(free));
        }
    }
    db.log(&g.id, &format!("download started from the server ({} of {} files)", todo.len(), m.files.len()));
    // its pictures come with it: a game that's on a PC has them there, also without the server
    if let Err(e) = pictures_of(cfg, g) {
        db.log(&g.id, &format!("not every picture came along: {e:#}"));
    }
    let s = s.pooled();
    let system = system(cfg);
    let get = |f: &FileEntry, stop: &Cancel, on: &mut dyn FnMut(i64)| get_checked(&s, &system, &g.id, f, &dst.join(&f.path), stop, on);
    crate::downloads::fetch(&g.name, false, &todo, &get, cancel, cb)?;
    if m.checksums {
        db.log(&g.id, "download checked against its checksums");
    }
    if g.kind != crate::shelf::Kind::Steam {
        crate::mods::fresh_copy(cfg, g)?;
        let n = crate::saves::restore_game_folder(cfg, g)?;
        if n > 0 {
            db.log(&g.id, &format!("{n} saved files restored"));
        }
    }
    fs::write(dst.join(crate::saves::MARKER), crate::now_stamp())?;
    db.log(&g.id, "on this PC");
    Ok(())
}

/// Files in the PC copy that differ from the server's (saves, settings the game wrote).
pub fn changed_files(cfg: &Config, g: &Game, local: &Path, exclude: crate::transfer::Filter) -> Result<Vec<PathBuf>> {
    let memo = crate::config::data_dir().join("lists").join(format!("{:08x}.json", crc32fast::hash(g.id.as_bytes())));
    let came = secs(&local.join(crate::saves::MARKER)).unwrap_or(0);
    let by_hand = |rel: &str, date: i64| crate::saves::put_by_hand(g, Path::new(rel), date, came);
    changed_since(local, exclude, &crate::saves::kept(cfg, g), &memo, &by_hand, || {
        let m = manifest(cfg, g)?;
        // (a copy from before 0.7.1 has the owner's saves: those aren't this player's)
        Ok(m.files.into_iter().chain(m.left_out).collect())
    })
}

/// What the server had of a game when it was last asked.
#[derive(Serialize, Deserialize)]
struct Memo {
    /// Which download of the game that was (what its marker file says).
    copy: String,
    /// Path, size, date.
    files: Vec<(String, u64, i64)>,
}

/// To say what it has, the server looks at every file of the game: with tens of thousands, over a
/// minute when they aren't fresh in its memory, and Steam shows the game as running all that time.
/// So this PC remembers the answer. It asks again only for a file that's new here: one that differs
/// and isn't among the saves (`kept`) yet.
fn changed_since(local: &Path, exclude: crate::transfer::Filter, kept: &Path, memo: &Path, by_hand: &dyn Fn(&str, i64) -> bool, ask: impl FnOnce() -> Result<Vec<FileEntry>>) -> Result<Vec<PathBuf>> {
    let mut here = vec![];
    for e in walkdir::WalkDir::new(local).follow_links(false) {
        let e = e?;
        if e.file_type().is_file() {
            let rel = e.path().strip_prefix(local)?.to_path_buf();
            if !exclude(&rel) {
                let size = e.metadata()?.len();
                here.push((rel.to_string_lossy().replace('\\', "/"), size, secs(e.path()), rel));
            }
        }
    }
    let changed = |theirs: &[(String, u64, i64)]| -> Vec<PathBuf> {
        let by: HashMap<&str, (u64, i64)> = theirs.iter().map(|(p, size, at)| (p.as_str(), (*size, *at))).collect();
        here.iter().filter(|(key, size, at, _)| at.map(|at| (*size, at)) != by.get(key.as_str()).copied() || at.is_none()).map(|(.., rel)| rel.clone()).collect()
    };
    let copy = fs::read_to_string(local.join(crate::saves::MARKER)).unwrap_or_default();
    let known: Option<Memo> = fs::read(memo).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(|m: &Memo| !copy.is_empty() && m.copy == copy);
    if let Some(m) = known {
        let list = changed(&m.files);
        if list.iter().all(|rel| kept.join(rel).is_file()) {
            return Ok(list);
        }
    }
    let mut theirs = ask()?;
    // the same file with another date (the game was put here by hand): not something new. Its date
    // here is remembered, so it's read only once.
    let dates: HashMap<&str, (u64, i64)> = here.iter().filter_map(|(key, size, at, _)| Some((key.as_str(), (*size, (*at)?)))).collect();
    for f in &mut theirs {
        let Some(&(size, at)) = dates.get(f.path.as_str()) else { continue };
        if size != f.size || at == f.mtime {
            continue;
        }
        let same = match &f.sha256 {
            Some(sum) => crate::integrity::hash_file(&local.join(&f.path), &Cancel::default(), &mut |_| {})?.eq_ignore_ascii_case(sum),
            None => by_hand(&f.path, at),
        };
        if same {
            f.mtime = at;
        }
    }
    let files: Vec<(String, u64, i64)> = theirs.into_iter().map(|f| (f.path, f.size, f.mtime)).collect();
    let list = changed(&files);
    if !copy.is_empty() {
        // (without it, the server is asked again: nothing's lost)
        let part = memo.with_extension("part");
        let _ = fs::create_dir_all(memo.parent().unwrap())
            .and_then(|_| fs::write(&part, serde_json::to_vec(&Memo { copy, files })?))
            .and_then(|_| fs::rename(&part, memo));
    }
    Ok(list)
}

// ---------------------------------------------------------------- saves

/// Bring newer save files from the server into this PC's copy of the save area.
/// (A guest's saves stay on its PC: that copy is all there is, nothing comes and nothing goes.)
pub fn pull_saves(cfg: &Config, g: &Game) -> Result<u64> {
    if cfg.guest() {
        return Ok(0);
    }
    pull_from(&require(cfg)?, &g.id, &g.save_path(cfg), &|f| crate::saves::not_a_save(g, f))
}

/// Send newer save files from this PC's copy of the save area to the server.
pub fn push_saves(cfg: &Config, g: &Game) -> Result<u64> {
    let root = g.save_path(cfg);
    if cfg.guest() || !root.is_dir() {
        return Ok(0);
    }
    push_to(&require(cfg)?, &g.id, &root, &|f| crate::saves::not_a_save(g, f))
}

/// Newer files of an emulator's data on the server into `root`.
pub fn pull_tree(cfg: &Config, id: &str, root: &Path) -> Result<u64> {
    pull_from(&require(cfg)?, id, root, &|f| crate::emulators::not_data(Path::new(f)))
}

fn pull_from(s: &Server, id: &str, root: &Path, skip: &dyn Fn(&str) -> bool) -> Result<u64> {
    let list: Vec<FileEntry> = steady(|| s.get_json(&format!("/saves?id={}", q(id))))?;
    let mut n = 0;
    for f in list.into_iter().filter(|f| !skip(&f.path)) {
        let p = root.join(&f.path);
        if secs(&p).map_or(false, |t| t >= f.mtime) {
            continue;
        }
        steady(|| s.download_once(&format!("/save?id={}&path={}", q(id), q(&f.path)), &p, f.size, f.mtime, &Cancel::default(), &mut 0, &mut |_| {}))?;
        n += 1;
    }
    Ok(n)
}

/// Newer files of `root` to a save area on the server. Nothing there is ever deleted.
pub fn push_tree(cfg: &Config, id: &str, root: &Path) -> Result<u64> {
    if !root.is_dir() {
        return Ok(0);
    }
    // (an older Steam-Fan may have left something in there that isn't data)
    push_to(&require(cfg)?, id, root, &|f| crate::emulators::not_data(Path::new(f)))
}

/// Bigger than any save.
const BIG_SAVE: u64 = 64 << 20;

fn push_to(s: &Server, id: &str, root: &Path, skip: &dyn Fn(&str) -> bool) -> Result<u64> {
    let list: Vec<FileEntry> = steady(|| s.get_json(&format!("/saves?id={}", q(id))))?;
    let theirs: HashMap<String, i64> = list.into_iter().map(|f| (f.path, f.mtime)).collect();
    // what's sent at one go is one save: the server keeps the one before it (`save_history`)
    let batch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut send = vec![];
    for e in walkdir::WalkDir::new(root).follow_links(false) {
        let e = e?;
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e.path().strip_prefix(root)?.to_string_lossy().replace('\\', "/");
        if rel.ends_with(".steam-fan-part") || skip(&rel) {
            continue;
        }
        let mine = secs(e.path()).unwrap_or(0);
        if theirs.get(&rel).map_or(false, |t| *t >= mine) {
            continue;
        }
        let big = e.metadata()?.len() > BIG_SAVE;
        send.push((big, mine, rel, e.into_path()));
    }
    // the newest first: what was just played, before old files that can be big (mods). A really big
    // one goes last, new or not: when it doesn't get through, the saves already have.
    send.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));
    for (_, mine, rel, path) in &send {
        let bytes = fs::read(path)?;
        let sent = steady(|| s.put_bytes(&format!("/save?id={}&path={}&mtime={mine}&batch={batch}", q(id), q(rel)), &bytes));
        if bytes.len() as u64 > BIG_SAVE {
            let size = crate::transfer::human(bytes.len() as u64);
            sent.with_context(|| format!("{rel} ({size}) isn't on the shelf and is too big to be sent as a save; {} is the most", crate::transfer::human(BIG_SAVE)))?;
        } else {
            sent?;
        }
    }
    Ok(send.len() as u64)
}

// ---------------------------------------------------------------- emulators

/// Whether the server has an emulator for a system (`emu:<id>:<os>`).
pub fn emulator_present(cfg: &Config, id: &str) -> Result<bool> {
    let m: Result<RemoteManifest> = require(cfg)?.get_json(&format!("/manifest?id={}", q(id)));
    Ok(m.map_or(false, |m| !m.files.is_empty()))
}

/// Download what changed of a folder the server has (an emulator) into `dst`.
/// Returns every file the server has there (relative paths).
pub fn download_tree(cfg: &Config, id: &str, dst: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Vec<String>> {
    let s = for_big(cfg)?;
    let m: RemoteManifest = s.get_json(&format!("/manifest?id={}", q(id)))?;
    let todo: Vec<&FileEntry> = m.files.iter().filter(|f| !same(&dst.join(&f.path), f)).collect();
    fs::create_dir_all(dst)?;
    let s = s.pooled();
    let get = |f: &FileEntry, stop: &Cancel, on: &mut dyn FnMut(i64)| {
        s.download(&format!("/file?id={}&path={}", q(id), q(&f.path)), &dst.join(&f.path), f.size, f.mtime, stop, &mut |n| on(n as i64))
    };
    crate::downloads::fetch("an emulator or update", true, &todo, &get, cancel, cb)?;
    Ok(m.files.iter().map(|f| f.path.clone()).collect())
}

/// Which emulators the server has, for which systems. A server from before it read versions
/// from file names says "by hand" for ones added from a file: their names are asked for then.
pub fn emulators_on_server(cfg: &Config) -> Result<Vec<crate::emulators::OnShelf>> {
    let s = require(cfg)?;
    let mut list: Vec<crate::emulators::OnShelf> = s.get_json("/emulators")?;
    // (emulator, system, size) → version: asked once per copy
    static NAMED: Mutex<Option<HashMap<(String, String, u64), String>>> = Mutex::new(None);
    for e in list.iter_mut().filter(|e| e.version == crate::emulators::BY_HAND) {
        let key = (e.id.clone(), e.os.clone(), e.size);
        if let Some(v) = NAMED.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(HashMap::new).get(&key) {
            e.version = v.clone();
            continue;
        }
        let Some(d) = crate::emulators::def(&e.id) else { continue };
        let Ok(m) = s.get_json::<RemoteManifest>(&format!("/manifest?id={}", q(&crate::emulators::remote_id(&e.id, &e.os)))) else { continue };
        let names: Vec<String> = m.files.into_iter().map(|f| f.path).collect();
        let v = crate::emulators::version_in_files(d, &e.os, &names).unwrap_or_else(|| crate::emulators::BY_HAND.into());
        NAMED.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(HashMap::new).insert(key, v.clone());
        e.version = v;
    }
    Ok(list)
}

/// Ask the server to download the newest release of an emulator for a system onto the shelf
/// (`channel`: its test builds). A server too old to know where Dolphin's and Ryujinx's are:
/// this PC downloads it and sends it.
pub fn emulator_get(cfg: &Config, id: &str, os: &str, channel: Option<&str>, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let d = crate::emulators::def(id).with_context(|| format!("no emulator called {id}"))?;
    // an older server takes RPCS3's first listed build, from 2021, for the newest: this PC gets it
    let knows_newest = d.id != "rpcs3" || server_knows(cfg, "newest-release");
    if server_knows(cfg, "emulator-sources") && knows_newest {
        match require(cfg)?.run("/emulator-get", serde_json::json!({ "id": id, "os": os, "channel": channel }), cancel, status, cb) {
            // the server's Steam-Fan is older and doesn't know this download yet: this PC does
            Err(e) if crate::emulators::latest_known(d, os, channel) && (e.to_string().contains("build of") || e.to_string().contains("no emulator called") || e.to_string().contains(" has no ")) => {
                status(&format!("the server doesn't know {} for {os} yet (Settings: Update server); downloading it on this PC", d.name));
            }
            r => return r,
        }
    }
    let (file, version) = crate::emulators::download_latest(d, os, channel, cancel, status, cb)?;
    let r = emulator_upload(cfg, id, os, &file, Some(&version), cancel, status, cb);
    let _ = fs::remove_file(&file);
    crate::source::downloads_dir_clean();
    r.map(|_| format!("{} {version} for {os} is on the shelf", d.name))
}

/// The keys, firmware and BIOS files the server's shelf has.
pub fn system_files_on_server(cfg: &Config) -> Result<Vec<crate::system_files::Have>> {
    if !server_can(cfg, "emulator-system")? {
        bail!("{}", OLD_FOR_SYSTEM_FILES);
    }
    require(cfg)?.get_json("/emulator-system")
}

// ---------------------------------------------------------------- the shelf's trash

const OLD_FOR_TRASH: &str = "Steam-Fan-Server on the NAS is older than removing games from the shelf: press Update server (Settings > Steam-Fan-Server) first";

/// Does the server have a trash? Asked before this PC's copy is removed.
pub fn trash_ready(cfg: &Config) -> Result<()> {
    if !server_can(cfg, "shelf-trash")? {
        bail!("{}", OLD_FOR_TRASH);
    }
    Ok(())
}

/// Remove a game, or one of its versions, from the server's shelf into its trash.
pub fn trash_remove(cfg: &Config, db: &mut Db, id: &str, version: Option<&str>) -> Result<crate::trash::Entry> {
    trash_ready(cfg)?;
    let e = require(cfg)?.post("/trash/remove", serde_json::json!({ "id": id, "version": version }))?;
    refresh(cfg, db)?;
    Ok(e)
}

pub fn trash_list(cfg: &Config) -> Result<Vec<crate::trash::Entry>> {
    trash_ready(cfg)?;
    require(cfg)?.get_json("/trash")
}

pub fn trash_restore(cfg: &Config, db: &mut Db, key: &str) -> Result<String> {
    trash_ready(cfg)?;
    let said = require(cfg)?.post("/trash/restore", serde_json::json!({ "key": key }))?;
    refresh(cfg, db)?;
    Ok(said)
}

/// Deleting gigabytes can take the server a while: it's a job there, followed from here.
pub fn trash_delete(cfg: &Config, key: Option<&str>) -> Result<String> {
    trash_ready(cfg)?;
    #[derive(Deserialize)]
    struct Started {
        job: u64,
    }
    let s = require(cfg)?;
    let r: Started = s.post("/trash/delete", serde_json::json!({ "key": key }))?;
    s.wait(r.job, &Cancel::default(), &mut |_| {}, &mut |_| {})
}

const OLD_FOR_FOLDERS: &str = "Steam-Fan-Server on the NAS is older than folders: press Update server (Settings > Steam-Fan-Server) first";

fn folders_ready(cfg: &Config, kind: crate::shelf::Kind) -> Result<Server> {
    let s = require(cfg)?;
    let feature = if kind == crate::shelf::Kind::Rom { "rom-folders" } else { "folders" };
    if !server_can(cfg, feature)? {
        bail!("{}", OLD_FOR_FOLDERS);
    }
    if kind == crate::shelf::Kind::Recomp {
        recomps_ready(cfg)?;
    }
    Ok(s)
}

/// Make a folder on the server's shelf. Returns its path.
pub fn folder_make(cfg: &Config, db: &mut Db, kind: crate::shelf::Kind, path: &str) -> Result<String> {
    let made: String = folders_ready(cfg, kind)?.post("/folders/make", serde_json::json!({ "kind": kind.prefix(), "path": path }))?;
    refresh(cfg, db)?;
    Ok(made)
}

/// Rename a folder on the server's shelf; the copies on this PC follow. Returns its new path.
pub fn folder_rename(cfg: &Config, db: &mut Db, kind: crate::shelf::Kind, path: &str, new_path: &str) -> Result<String> {
    let s = folders_ready(cfg, kind)?;
    let games = crate::folders::before_rename_here(cfg, db, kind, path, new_path)?;
    let name = new_path.rsplit('/').next().unwrap_or(new_path);
    let done: String = s.post("/folders/rename", serde_json::json!({ "kind": kind.prefix(), "path": path, "name": name }))?;
    crate::folders::moved_here(cfg, db, kind, &games, path, &done)?;
    refresh(cfg, db)?;
    Ok(done)
}

/// What a folder without games still holds, on the server's shelf.
pub fn folder_left(cfg: &Config, kind: crate::shelf::Kind, path: &str) -> Result<crate::folders::Left> {
    let s = folders_ready(cfg, kind)?;
    if !server_can(cfg, crate::folders::TRASH_FEATURE)? {
        if kind == crate::shelf::Kind::Rom && !path.contains('/') {
            bail!("Steam-Fan-Server on the NAS is too old to delete a system's folder: press Update server (Settings > Steam-Fan-Server) first");
        }
        // (it deletes empty folders, and says so when one isn't)
        return Ok(Default::default());
    }
    s.get_json(&format!("/folders/left?kind={}&path={}", q(kind.prefix()), q(path)))
}

/// Delete a folder without games on the server's shelf (`all`: with what else is in it, into the trash).
pub fn folder_delete(cfg: &Config, db: &mut Db, kind: crate::shelf::Kind, path: &str, all: bool) -> Result<String> {
    let gone: String = folders_ready(cfg, kind)?.post("/folders/delete", serde_json::json!({ "kind": kind.prefix(), "path": path, "all": all }))?;
    refresh(cfg, db)?;
    Ok(gone)
}

const OLD_FOR_SYSTEM_FILES: &str = "Steam-Fan-Server on the NAS is older than System files: press Update server (Settings > Steam-Fan-Server) first";

/// Send keys, a firmware or a BIOS (a file, an archive, or a folder zipped first) to the server,
/// which puts what's needed in place on its shelf.
pub fn system_file_upload(cfg: &Config, id: &str, kind: &str, source: &Path, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    if !server_can(cfg, "emulator-system")? {
        bail!("{}", OLD_FOR_SYSTEM_FILES);
    }
    let s = for_big(cfg)?;
    let (file, temp) = if source.is_dir() {
        status("packing the folder");
        let z = std::env::temp_dir().join(format!("steam-fan-system-{}.zip", std::process::id()));
        zip_folder(source, &z)?;
        (z.clone(), Some(z))
    } else {
        (source.to_path_buf(), None)
    };
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    #[derive(Deserialize)]
    struct Started {
        job: u64,
    }
    status("sending it to the server");
    let r: Result<Started> = s.upload(&format!("/emulator-system?id={}&kind={}&name={}", q(id), q(kind), q(&name)), &file, cancel, cb);
    if let Some(t) = temp {
        let _ = fs::remove_file(t);
    }
    s.wait(r?.job, cancel, status, cb)
}

/// Send an emulator (a file, or a folder zipped first) to the server for its shelf. `version`:
/// the release it is, if known (else the file's name tells, or it's "by hand").
#[allow(clippy::too_many_arguments)]
pub fn emulator_upload(cfg: &Config, id: &str, os: &str, source: &Path, version: Option<&str>, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let s = for_big(cfg)?;
    let (file, temp) = if source.is_dir() {
        status("packing the folder");
        let z = std::env::temp_dir().join(format!("steam-fan-emulator-{}.zip", std::process::id()));
        zip_folder(source, &z)?;
        (z.clone(), Some(z))
    } else {
        (source.to_path_buf(), None)
    };
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    #[derive(Deserialize)]
    struct Started {
        job: u64,
    }
    status("sending it to the server");
    let r: Result<Started> = s.upload(&format!("/emulator-file?id={}&os={}&name={}&version={}", q(id), q(os), q(&name), q(version.unwrap_or(""))), &file, cancel, cb);
    if let Some(t) = temp {
        let _ = fs::remove_file(t);
    }
    s.wait(r?.job, cancel, status, cb)
}

// ---------------------------------------------------------------- asking the server to do things

/// Move or rename a game on the server (one version, or with `whole` the game and all its
/// versions), then read the library again. Returns the new id.
pub fn relocate(cfg: &Config, db: &mut Db, g: &Game, kind: crate::shelf::Kind, group: &str, name: &str, version: &str, whole: bool) -> Result<String> {
    if kind == crate::shelf::Kind::Recomp {
        recomps_ready(cfg)?;
    }
    let id = if whole { g.title_id() } else { g.id.clone() };
    let new: String = require(cfg)?.post(
        "/relocate",
        serde_json::json!({ "id": id, "kind": kind.prefix(), "group": group, "name": name, "version": version, "whole": whole }),
    )?;
    // the copy on this PC moves along, like with a shared folder
    let old_local = if whole { g.local_path(cfg).parent().map(Path::to_path_buf) } else { Some(g.local_path(cfg)) };
    refresh(cfg, db)?;
    let games = db.games()?;
    if let (Some(old), Some(ng)) = (old_local, crate::library::resolve(&games, &new)) {
        let new_local = if whole { ng.local_path(cfg).parent().map(Path::to_path_buf) } else { Some(ng.local_path(cfg)) };
        if let Some(nl) = new_local.filter(|nl| old.exists() && !nl.exists() && *nl != old) {
            // into a folder inside itself too (a game becoming its own first version)
            crate::library::move_path(&old, &nl)?;
        }
    }
    db.rename_game(&id, &new)?;
    Ok(new)
}

/// Separate games or versions of one game (see `library::set_separate`), on the server.
pub fn set_separate(cfg: &Config, db: &mut Db, g: &Game, separate: bool) -> Result<()> {
    let _: String = require(cfg)?.post("/set-separate", serde_json::json!({ "id": g.id, "separate": separate }))?;
    refresh(cfg, db)?;
    Ok(())
}

/// Download a game again on the server (from its link, or a file sent from this PC).
pub fn redownload(cfg: &Config, db: &mut Db, g: &Game, as_version: Option<&str>, file: Option<&Path>, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    let s = for_big(cfg)?;
    let update = g.kind == crate::Kind::Recomp && as_version.is_none();
    let mut before = None;
    if update {
        if !server_can(cfg, RECOMP_UPDATE)? {
            bail!("Steam-Fan-Server on the NAS is older than updates of recomps, and would throw away what was set up for {}: press Update server (Settings › Steam-Fan-Server) first", g.name);
        }
        if crate::library::is_installed(cfg, g) {
            if crate::launch::game_running(&g.local_path(cfg)) {
                bail!("{} is running: close it first", g.name);
            }
            before = Some(files_before(cfg, g)?);
        }
    }
    let msg = match file {
        Some(f) => {
            #[derive(Deserialize)]
            struct Started {
                job: u64,
            }
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "upload.zip".into());
            // a quick question first, so a refusal comes with its reason before gigabytes travel
            status("asking the server");
            s.get_json::<serde_json::Value>(&format!("/game?id={}", q(&g.id)))?;
            status("sending the file to the server");
            let path = format!("/redownload-file?id={}&version={}&filename={}", q(&g.id), q(as_version.unwrap_or("")), q(&name));
            let st: Started = s.upload(&path, f, cancel, cb)?;
            s.wait(st.job, cancel, status, cb)?
        }
        None => s.run("/redownload", serde_json::json!({ "id": g.id, "version": as_version }), cancel, status, cb)?,
    };
    db.log(&g.id, &format!("downloaded again on the server: {msg}"));
    refresh(cfg, db)?;
    if let Some(before) = before {
        status("updating the copy on this PC");
        let n = follow_update(cfg, g, &before, cancel, cb).context("the shelf has the new version, but this PC's copy couldn't be updated: do it again")?;
        db.log(&g.id, &format!("this PC's copy has the new version too ({n} files came)"));
    }
    Ok(PathBuf::from(msg))
}

fn before_path(g: &Game) -> PathBuf {
    crate::config::data_dir().join("lists").join(format!("{:08x}.before.json", crc32fast::hash(g.id.as_bytes())))
}

/// What the server has of a game before its update. Kept on this PC until its copy has the new
/// version too: when that's stopped half way, the next try still knows what this copy was.
#[derive(Serialize, Deserialize)]
struct Before {
    /// Which download of the game this copy is (what its marker file says).
    copy: String,
    files: Vec<FileEntry>,
}

fn files_before(cfg: &Config, g: &Game) -> Result<Vec<FileEntry>> {
    let p = before_path(g);
    let copy = fs::read_to_string(g.local_path(cfg).join(crate::saves::MARKER)).unwrap_or_default();
    if let Some(b) = fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Before>(&b).ok()).filter(|b| b.copy == copy) {
        return Ok(b.files);
    }
    let b = Before { copy, files: manifest(cfg, g)?.files };
    fs::create_dir_all(p.parent().context("no folder")?)?;
    let part = p.with_extension("part");
    fs::write(&part, serde_json::to_vec(&b)?)?;
    fs::rename(&part, &p)?;
    Ok(b.files)
}

/// This PC's copy of a recomp gets the files its update changed.
fn follow_update(cfg: &Config, g: &Game, before: &[FileEntry], cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<usize> {
    use crate::recomp_update as up;
    let here = g.local_path(cfg);
    let p = up::plan(&here, before, &manifest(cfg, g)?.files)?;
    let waiting = up::waiting(&here)?;
    let s = for_big(cfg)?.pooled();
    let system = system(cfg);
    let get = |f: &FileEntry, stop: &Cancel, on: &mut dyn FnMut(i64)| get_checked(&s, &system, &g.id, f, &waiting.join(&f.path), stop, on);
    crate::downloads::fetch(&g.name, false, &p.get.iter().collect::<Vec<_>>(), &get, cancel, cb)?;
    up::finish(&here, &waiting, &p)?;
    let _ = fs::remove_file(before_path(g));
    Ok(p.get.len())
}

/// Is the server on the home network (a fast link), not reached from outside (Tailscale)?
fn nearby(s: &Server) -> bool {
    let rest = s.base.split_once("://").map_or(s.base.as_str(), |(_, r)| r);
    let host = rest.split(['/', ':']).next().unwrap_or("").to_lowercase();
    if host == "localhost" || host.ends_with(".local") || host.ends_with(".lan") || host.ends_with(".home.arpa") {
        return true;
    }
    match host.parse::<std::net::Ipv4Addr>() {
        Ok(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Err(_) => false,
    }
}

/// Add a game to the server's shelf from an archive or folder on this PC.
///
/// On the home network an archive is unpacked here (much quicker than on the NAS) and its files
/// are sent; the server writes them straight into their place. A folder is sent the same way.
/// From outside, or with an older server, the archive itself goes and the server unpacks it.
pub fn import(cfg: &Config, db: &mut Db, source: &Path, kind: crate::shelf::Kind, group: &str, name: &str, version: &str, password: &str, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    if kind == crate::shelf::Kind::Recomp {
        recomps_ready(cfg)?;
    }
    let s = for_big(cfg)?;
    #[derive(Deserialize)]
    struct Sent {
        job: u64,
    }
    // (one with a password is opened here: the password stays on this PC)
    let as_files = server_knows(cfg, "import-files")
        && (source.is_dir() || (crate::import::is_archive(source) && (!password.is_empty() || (nearby(&s) && crate::import::room_to_unpack(source)))));
    if as_files {
        let (got, out) = crate::import::ready(cfg, source, kind, password, None, cancel, &mut |s| status(if s == "unpacking" { "unpacking on this PC" } else { s }), cb)?;
        let root = got.root().to_path_buf();
        let files = match got.packed() {
            Some(why) => {
                status(&format!("{why}: it goes onto the shelf packed"));
                crate::folder_stream::Sender::one(&root, &root.file_name().context("no file name")?.to_string_lossy())?
            }
            None => {
                let recomp = crate::recomps::stays_here(&root);
                crate::folder_stream::Sender::part(&root, "", &|rel| recomp(rel) || out.iter().any(|o| rel == Path::new(o)))?
            }
        };
        let size = files.len();
        let path = format!("/import-files?kind={}&group={}&name={}&version={}", kind.prefix(), q(group), q(name), q(version));
        status("sending the files to the server");
        let st: Result<Sent> = s.upload_from(&path, files, size, cancel, cb);
        // the unpacked copy here isn't needed any more, whatever happened
        drop(got);
        let msg = s.wait(st?.job, cancel, status, cb)?;
        read_added(cfg, db, status)?;
        return Ok(msg);
    }
    if !password.is_empty() {
        bail!("Steam-Fan-Server is too old to take an archive with a password: update it first (steam-fan server update)");
    }
    // a folder travels as a zip
    let tmp;
    let (file, fname) = if source.is_dir() {
        status("packing the folder");
        tmp = std::env::temp_dir().join(format!("steam-fan-upload-{}.zip", std::process::id()));
        zip_folder(source, &tmp)?;
        (tmp.clone(), format!("{name}.zip"))
    } else {
        (source.to_path_buf(), source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "upload.zip".into()))
    };
    let path = format!("/import?kind={}&group={}&name={}&version={}&filename={}", kind.prefix(), q(group), q(name), q(version), q(&fname));
    status("sending to the server");
    let st: Result<Sent> = s.upload(&path, &file, cancel, cb);
    if source.is_dir() {
        let _ = fs::remove_file(&file);
    }
    let msg = s.wait(st?.job, cancel, status, cb)?;
    read_added(cfg, db, status)?;
    Ok(msg)
}

/// The library again after something was added to the server. Games that are new in it get their
/// pictures (with this PC's SteamGridDB key, when the server found none).
pub(crate) fn read_added(cfg: &Config, db: &mut Db, status: &mut dyn FnMut(&str)) -> Result<()> {
    let before: std::collections::HashSet<String> = db.games()?.iter().map(|g| g.title_id()).collect();
    refresh(cfg, db)?;
    let new: Vec<Game> = db.games()?.into_iter().filter(|g| !before.contains(&g.title_id())).collect();
    // (a library never read before is all new: Update library is for that)
    if !new.is_empty() && !before.is_empty() {
        status("artwork");
        crate::library::refresh_art(cfg, db, &new, true, false, |s| status(s));
    }
    Ok(())
}

pub(crate) fn zip_folder(dir: &Path, out: &Path) -> Result<()> {
    let f = fs::File::create(out)?;
    let mut z = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
    for e in walkdir::WalkDir::new(dir).follow_links(false) {
        let e = e?;
        let rel = e.path().strip_prefix(dir)?.to_string_lossy().replace('\\', "/");
        if rel.is_empty() {
            continue;
        }
        if e.file_type().is_dir() {
            z.add_directory(format!("{rel}/"), opts)?;
        } else if e.file_type().is_file() {
            z.start_file(rel, opts)?;
            std::io::copy(&mut fs::File::open(e.path())?, &mut z)?;
        }
    }
    z.finish()?;
    Ok(())
}

/// Ask the server whether the game's link has a new file.
pub fn check_update(cfg: &Config, g: &Game) -> Result<String> {
    #[derive(Deserialize)]
    struct U {
        msg: String,
    }
    let u: U = require(cfg)?.post("/check-update", serde_json::json!({ "id": g.id }))?;
    Ok(u.msg)
}

/// Pictures on a web page, as the server sees it (it isn't behind this PC's VPN).
pub fn page_images(cfg: &Config, url: &str) -> Result<Vec<String>> {
    require(cfg)?.get_json(&format!("/page-images?url={}", q(url)))
}

/// The server downloads pictures from the web as screenshots.
pub fn screenshots_from_urls(cfg: &Config, s: artwork::Shots, urls: &[String]) -> Result<artwork::Added> {
    #[derive(Deserialize)]
    struct A {
        added: usize,
        failed: Vec<String>,
        /// an older server doesn't say
        #[serde(default)]
        skipped: usize,
    }
    let body = match s {
        artwork::Shots::Game(g) => serde_json::json!({ "id": g.title_id(), "urls": urls }),
        artwork::Shots::Version(v) => serde_json::json!({ "id": v.id, "urls": urls, "own": true }),
    };
    let a: A = require(cfg)?.post("/screenshots-from-urls", body)?;
    match s {
        artwork::Shots::Game(g) => update_entry(cfg, g)?,
        artwork::Shots::Version(v) => update_own(cfg, v)?,
    }
    Ok(artwork::Added { added: a.added, failed: a.failed, skipped: a.skipped })
}

/// Verify a game: the copy on this PC against the server's file list and checksums
/// (damaged or missing files are downloaded again), or, if it isn't on this PC, the
/// server's own copy (the server patches it from the game's link).
pub fn verify(cfg: &Config, g: &Game, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<crate::integrity::Report> {
    use crate::integrity::{Check, Report};
    let s = require(cfg)?;
    if !crate::library::is_installed(cfg, g) {
        let msg = s.run("/verify", serde_json::json!({ "id": g.id }), cancel, status, cb)?;
        return Ok(Report { shelf: Some(Check { checked: 0, ..Default::default() }), server_summary: Some(msg), ..Default::default() });
    }
    let local = g.local_path(cfg);
    if let Some(pc) = crate::game_updater::here(&local) {
        // an older server doesn't know: then there's nothing to compare with
        if let Ok(Some(shelf)) = s.get_json::<Option<crate::game_updater::Here>>(&format!("/game-update?id={}", q(&g.id))) {
            crate::integrity::newer_here(g, &pc, &shelf)?;
        }
    }
    let m = manifest_from(&s, cfg, g)?;
    status("checking the copy on this PC");
    let mut c = Check { checked: m.files.len(), ..Default::default() };
    let mut p = Progress { total_bytes: m.total, total_files: m.files.len() as u64, ..Default::default() };
    let mut bad = vec![];
    for f in &m.files {
        let path = local.join(&f.path);
        p.current = f.path.clone();
        if !path.is_file() {
            c.missing.push(f.path.clone());
            bad.push(f);
        } else if let Some(want) = &f.sha256 {
            let got = crate::integrity::hash_file(&path, cancel, &mut |n| {
                p.done_bytes += n;
                cb(&p);
            })?;
            if &got != want {
                if crate::integrity::rewritten_by_game(&f.path) {
                    c.changed_by_game.push(f.path.clone());
                } else {
                    c.damaged.push(f.path.clone());
                    bad.push(f);
                }
            }
            continue;
        }
        p.done_bytes += f.size;
        cb(&p);
    }
    let mut rep = Report::default();
    if !bad.is_empty() {
        status("downloading damaged files again from the server");
        for f in bad {
            let target = local.join(&f.path);
            let _ = fs::remove_file(&target);
            s.download(&format!("/file?id={}&path={}{}", q(&g.id), q(&f.path), system(cfg)), &target, f.size, f.mtime, cancel, &mut |_| {})?;
            rep.repaired.push(f.path.clone());
        }
    }
    rep.pc = Some(c);
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn too_old_says_how_to_update() {
        let m = too_old("can't keep a version's own screenshots", "http://192.168.1.41:8484");
        assert!(m.contains("Update server"), "{m}");
        assert!(m.contains("bash docker/deploy-nas.sh <NAS user>@192.168.1.41:<SSH port>"), "{m}");
        assert!(!m.contains("compose pull,") && !m.contains("up -d"), "no advice that can't work: {m}");
        assert!(too_old("x", "https://zainnas-1.snowy-rigel.ts.net:8485").contains("@zainnas-1.snowy-rigel.ts.net:<SSH port>"));
    }

    /// Whatever the window or the command line asks, nothing goes out from a guest's PC. (There is
    /// no server at that address: a try would say something else.)
    #[test]
    fn a_guest_changes_nothing() {
        let s = Server { base: "http://127.0.0.1:9".into(), token: format!("{GUEST}abc"), pool: None };
        let no = |r: Result<()>| assert_eq!(r.unwrap_err().to_string(), GUEST_NO);
        no(s.send_json::<serde_json::Value>("PUT", "/info?id=x", serde_json::json!({})).map(|_| ()));
        no(s.post::<serde_json::Value>("/rename", serde_json::json!({})).map(|_| ()));
        no(s.post_bytes("/save?id=x&path=a", b"1"));
        no(s.put_bytes("/art?id=x", b"1"));
        no(s.delete("/art?id=x"));

        let t = tempfile::tempdir().unwrap();
        let shelf = t.path().join("shelf");
        fs::create_dir_all(shelf.join("fangames")).unwrap();
        let mut cfg = Config { shelf: shelf.to_string_lossy().into_owned(), servers: vec!["http://127.0.0.1:9".into()], ..Default::default() };
        TEST_GUEST.with(|c| c.set(Some(true)));
        assert!(cfg.guest() && cfg.server_mode(), "never through the folder, even when it's there");
        assert!(!crate::pending::later(&cfg), "nothing waits for the shelf");
        // without a server there's nobody to be a guest of
        cfg.servers.clear();
        assert!(!cfg.guest() && !cfg.server_mode());
        TEST_GUEST.with(|c| c.set(None));
    }

    /// The server isn't asked for its list after every game: only when there's a file it may know
    /// and this PC doesn't.
    #[test]
    fn the_servers_list_is_remembered() {
        let t = tempfile::tempdir().unwrap();
        let (local, kept, memo) = (t.path().join("pc"), t.path().join("saves/game"), t.path().join("lists/a.json"));
        let put = |f: &Path, text: &str, at: u64| {
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, text).unwrap();
            fs::File::options().write(true).open(f).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(at)).unwrap();
        };
        put(&local.join("game.bin"), "abc", 1_000);
        put(&local.join("cache/x.bin"), "x", 9_000);
        put(&local.join(crate::saves::MARKER), "first", 2_000);
        let asked = std::cell::Cell::new(0);
        let look = |theirs: &[(&str, u64, i64)]| {
            let list = theirs.iter().map(|(p, size, mtime)| FileEntry { path: p.to_string(), size: *size, mtime: *mtime, sha256: None }).collect();
            let skip = |rel: &Path| rel.starts_with("cache") || rel == Path::new(crate::saves::MARKER);
            let mut l = changed_since(&local, &skip, &kept, &memo, &|rel, at| rel.ends_with(".pack") && at < 2_000, || { asked.set(asked.get() + 1); Ok(list) }).unwrap();
            l.sort();
            (l.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>(), asked.get())
        };
        let shelf = [("game.bin", 3, 1_000)];
        assert_eq!(look(&shelf), (vec![], 1));
        assert_eq!(look(&shelf), (vec![], 1), "it knows");
        // a first save: new here, so it asks; then it's among the saves
        put(&local.join("save/a.sav"), "1", 3_000);
        assert_eq!(look(&shelf), (vec!["save/a.sav".into()], 2));
        put(&kept.join("save/a.sav"), "1", 3_000);
        put(&local.join("save/a.sav"), "22", 4_000);
        assert_eq!(look(&shelf), (vec!["save/a.sav".into()], 2), "played again: sent without asking");
        // a mod came from the shelf
        put(&local.join("mods/m.bin"), "m", 5_000);
        let shelf = [("game.bin", 3, 1_000), ("mods/m.bin", 1, 5_000)];
        assert_eq!(look(&shelf), (vec!["save/a.sav".into()], 3));
        assert_eq!(look(&shelf), (vec!["save/a.sav".into()], 3));
        // replaced on the shelf since: this PC's older copy isn't a save
        let newer = [("game.bin", 4, 7_000), ("mods/m.bin", 1, 5_000)];
        assert_eq!(look(&newer), (vec!["save/a.sav".into()], 3));
        // downloaded again
        put(&local.join(crate::saves::MARKER), "second", 8_000);
        put(&local.join("game.bin"), "abcd", 7_000);
        assert_eq!(look(&newer), (vec!["save/a.sav".into()], 4));
        // a list that can't be read
        fs::write(&memo, "{").unwrap();
        assert_eq!(look(&newer), (vec!["save/a.sav".into()], 5));
        // the game's files put here by hand, with their own dates: asked once, not saves
        put(&local.join("a.pack"), "sound", 500);
        put(&local.join("b.pack"), "other", 6_000);
        let newer = [("game.bin", 4, 7_000), ("mods/m.bin", 1, 5_000), ("a.pack", 5, 900), ("b.pack", 5, 900)];
        assert_eq!(look(&newer), (vec!["b.pack".into(), "save/a.sav".into()], 6));
        put(&kept.join("b.pack"), "other", 6_000);
        assert_eq!(look(&newer), (vec!["b.pack".into(), "save/a.sav".into()], 6));
    }

    /// The same file with another date isn't something new, when the shelf's checksum says so.
    #[test]
    fn another_date_isnt_another_file() {
        let t = tempfile::tempdir().unwrap();
        let local = t.path().join("pc");
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join("same.bin"), "abc").unwrap();
        fs::write(local.join("changed.bin"), "abd").unwrap();
        let sum = crate::integrity::hash_file(&local.join("same.bin"), &Cancel::default(), &mut |_| {}).unwrap();
        let list = ["same.bin", "changed.bin"].map(|p| FileEntry { path: p.into(), size: 3, mtime: 1_000, sha256: Some(sum.to_uppercase()) }).to_vec();
        let l = changed_since(&local, &|_| false, &t.path().join("kept"), &t.path().join("memo.json"), &|_, _| false, || Ok(list)).unwrap();
        assert_eq!(l, [PathBuf::from("changed.bin")]);
    }

    /// Wi-Fi that breaks off for a moment doesn't end a backup. The save goes before older files, a
    /// huge file last, and what's no save not at all.
    #[test]
    fn saves_get_there_over_a_shaky_connection() {
        use std::io::{Read, Write};
        let t = tempfile::tempdir().unwrap();
        for (f, at) in [("game/mods/big.szs", 1_000), ("game/save/GameData.bin", 2_000), ("game/cache/vk_pipelines.bin", 3_000)] {
            let p = t.path().join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, f).unwrap();
            fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(at)).unwrap();
        }
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let s = Server { base: format!("http://{}", l.local_addr().unwrap()), token: "t".into(), pool: None };
        // every second call is cut off without an answer
        let asked = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let seen = asked.clone();
        std::thread::spawn(move || {
            for (i, c) in l.incoming().enumerate() {
                let mut c = c.unwrap();
                let mut got = vec![];
                let mut buf = [0u8; 4096];
                let head = loop {
                    let n = c.read(&mut buf).unwrap();
                    got.extend_from_slice(&buf[..n]);
                    if let Some(e) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                        break e + 4;
                    }
                };
                let text = String::from_utf8_lossy(&got[..head]).into_owned();
                let len: usize = text.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").and_then(|n| n.parse().ok())).unwrap_or(0);
                while got.len() < head + len {
                    let n = c.read(&mut buf).unwrap();
                    got.extend_from_slice(&buf[..n]);
                }
                if i % 2 == 0 {
                    continue;
                }
                seen.lock().unwrap().push(text.lines().next().unwrap().to_string());
                let body = if text.starts_with("GET") { "[]" } else { "null" };
                write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let huge = fs::File::create(t.path().join("game/huge.bin")).unwrap();
        huge.set_len(BIG_SAVE + 1).unwrap();
        assert_eq!(push_to(&s, "recomp:Mario/3D World", t.path(), &|f| f.starts_with("game/cache/")).unwrap(), 3);
        let asked = asked.lock().unwrap();
        assert!(asked[0].starts_with("GET /api/saves"), "{asked:?}");
        assert!(asked[1].contains("GameData.bin") && asked[2].contains("big.szs") && asked[3].contains("huge.bin"), "{asked:?}");
        // what the server says no to isn't asked again
        let mut n = 0;
        assert!(steady::<()>(|| { n += 1; bail!("no") }).is_err() && n == 1);
        // one that's really away: a few tries, then the error
        let mut n = 0;
        assert!(steady::<()>(|| { n += 1; Err(Lost("away".into()).into()) }).is_err() && n == 4);
    }

    /// A new PC: what's on screen comes at once (the small cover, then only the picture asked
    /// for), and the job brings every game's cover before anything else.
    #[test]
    fn a_new_pc_gets_covers_first_and_what_is_on_screen_at_once() {
        use std::io::{BufRead, BufReader, Write};
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        std::env::set_var("XDG_CONFIG_HOME", t.path().join("config"));
        let bytes = |f: image::ImageFormat, w: u32| {
            let mut b = std::io::Cursor::new(vec![]);
            image::DynamicImage::from(image::RgbImage::new(w, w)).write_to(&mut b, f).unwrap();
            b.into_inner()
        };
        let (png, jpg) = (bytes(image::ImageFormat::Png, 40), bytes(image::ImageFormat::Jpeg, 4));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let asked = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let (seen, big, small) = (asked.clone(), png.clone(), jpg.clone());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut r = BufReader::new(c.try_clone().unwrap());
                let (mut first, mut line) = (String::new(), String::new());
                r.read_line(&mut first).unwrap();
                while r.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let (mut code, mut body) = ("200 OK", b"Steam-Fan-Server".to_vec());
                if first.contains("/api/art") {
                    seen.lock().unwrap().push(first.split("id=").nth(1).unwrap().split(' ').next().unwrap().replace("recomp%3AZelda%2F", ""));
                    body = if first.contains("kind=thumb") { small.clone() } else { big.clone() };
                    if first.contains("Broken") {
                        (code, body) = ("404 Not Found", b"no such picture".to_vec());
                    }
                }
                write!(c, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                c.write_all(&body).unwrap();
            }
        });
        let dir = |n: &str| t.path().join(n).to_string_lossy().into_owned();
        let cfg = Config { shelf: dir("none"), recomp_local: dir("Recomps"), fan_local: dir("Fan"), nonsteam_local: dir("Non"), rom_local: dir("Roms"), steam_root: dir("Steam"), servers: vec![base], ..Default::default() };
        forget();
        let game = |n: &str| Game {
            id: format!("recomp:Zelda/{n}"), kind: crate::shelf::Kind::Recomp, rel: format!("Zelda/{n}"), system: String::new(), name: n.into(), version: String::new(),
            group: "Zelda".into(), program: "game.exe".into(), platform: crate::Platform::Windows, appid: 0, buildid: String::new(), installdir: String::new(), size: 0, built: 0, packed: false,
        };
        const DATE: i64 = 1_700_000_000;
        let known = |n: &str| {
            let d = artwork::cache_dir(&game(n));
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join(REMOTE_ART), serde_json::to_string(&[(Art::Cover, DATE), (Art::Logo, DATE)]).unwrap()).unwrap();
            d
        };
        let take = || std::mem::take(&mut *asked.lock().unwrap());

        // on screen: the small cover, once
        let (g, d) = (game("One"), known("One"));
        let p = small_cover(&cfg, &g).unwrap();
        assert_eq!((fs::read(&p).unwrap(), crate::shelf::mtime(&p) / 1_000_000_000), (jpg.clone(), DATE));
        assert_eq!(small_cover(&cfg, &g), Some(p.clone()));
        assert_eq!(take(), ["One&kind=thumb"]);
        // its page: the logo, and nothing else
        assert!(fetch_one(&cfg, &g, Art::Logo).unwrap());
        assert!(!fetch_one(&cfg, &g, Art::Logo).unwrap());
        assert!(!fetch_one(&cfg, &g, Art::Hero).unwrap(), "the server has none");
        assert_eq!(take(), ["One&kind=logo"]);
        // the cover itself: the small one that came before still fits it
        assert!(fetch_one(&cfg, &g, Art::Cover).unwrap());
        assert_eq!((artwork::thumb(&g), small_cover(&cfg, &g)), (Some(p.clone()), None));
        assert_eq!(fs::read(&p).unwrap(), jpg);
        take();
        // a game nothing was heard about: left as it is
        let own = artwork::cache_dir(&game("Mine"));
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("cover.png"), &png).unwrap();
        assert!(!fetch_one(&cfg, &game("Mine"), Art::Cover).unwrap() && !fetch_art(&cfg, &game("Mine")).unwrap() && own.join("cover.png").is_file());

        // all of them: the covers come first, and one that fails doesn't stop the others
        for n in ["Two", "Three", "Broken", "Four"] {
            known(n);
        }
        let titles = crate::library::titles(["One", "Two", "Three", "Broken", "Four"].map(game).to_vec());
        let got = fetch_all(&cfg, &titles, &mut |_| {});
        assert_eq!(got.iter().map(|r| r.as_ref().ok().copied()).collect::<Vec<_>>(), [Some(false), Some(true), Some(true), None, Some(true)]);
        let order = take();
        let last_cover = order.iter().rposition(|a| a.contains("kind=cover") && !a.contains("Broken")).unwrap();
        let first_logo = order.iter().position(|a| a.contains("kind=logo")).unwrap();
        assert!(last_cover < first_logo, "{order:?}");
        // a picture the server took away goes
        fs::write(d.join(REMOTE_ART), "[]").unwrap();
        assert!(fetch_art(&cfg, &g).unwrap() && artwork::local(&g, Art::Cover).is_none() && !p.exists());
        std::env::remove_var("XDG_DATA_HOME");
        std::env::remove_var("XDG_CONFIG_HOME");
    }

    /// A server that's too busy to answer isn't an old one: asked again, and what it said before counts.
    #[test]
    fn a_busy_server_isnt_an_old_one() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CUT_OFF: AtomicUsize = AtomicUsize::new(2);
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let s = Server { base: format!("http://{}", l.local_addr().unwrap()), token: "t".into(), pool: None };
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let (mut got, mut buf) = (vec![], [0u8; 4096]);
                while !got.ends_with(b"\r\n\r\n") {
                    let n = c.read(&mut buf).unwrap();
                    got.extend_from_slice(&buf[..n]);
                }
                if CUT_OFF.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok() {
                    continue;
                }
                let body = r#"{"features":["recomps"]}"#;
                write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let known = Mutex::new(None);
        // cut off twice, then it answers
        assert!(can(&known, &s, "recomps").unwrap());
        assert!(!can(&known, &s, "folders").unwrap(), "it answered: this one it really can't");
        // a minute later it doesn't answer at all: what it said still holds
        CUT_OFF.store(1000, Ordering::SeqCst);
        known.lock().unwrap().as_mut().unwrap().0 = Instant::now().checked_sub(Duration::from_secs(61)).unwrap();
        assert!(can(&known, &s, "recomps").unwrap());
        // never answered: said so, and not remembered as "can't do anything"
        let never = Mutex::new(None);
        assert!(can(&never, &s, "recomps").unwrap_err().to_string().contains("doesn't answer"));
        assert!(never.lock().unwrap().is_none());
        CUT_OFF.store(0, Ordering::SeqCst);
        assert!(can(&never, &s, "recomps").unwrap());
    }

    /// Every answer stops half way: the file still arrives whole, each byte counted once. One that
    /// never gets further ends with an error.
    #[test]
    fn a_download_goes_on_where_it_broke_off() {
        use std::io::{Read, Write};
        let t = tempfile::tempdir().unwrap();
        let file: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let s = Server { base: format!("http://{}", l.local_addr().unwrap()), token: "t".into(), pool: None };
        let whole = file.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut got = vec![];
                let mut buf = [0u8; 4096];
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = c.read(&mut buf).unwrap();
                    got.extend_from_slice(&buf[..n]);
                }
                let text = String::from_utf8_lossy(&got).to_lowercase();
                let from: usize = text.lines().find_map(|l| l.strip_prefix("range: bytes=").and_then(|r| r.trim_end_matches('-').parse().ok())).unwrap_or(0);
                let rest = &whole[from..];
                let code = if from > 0 { "206 Partial Content" } else { "200 OK" };
                write!(c, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len()).unwrap();
                // (a file called "stuck" never brings anything)
                let n = if text.contains("stuck") { 0 } else { rest.len().min(30_000) };
                c.write_all(&rest[..n]).unwrap();
            }
        });
        let (to, mut counted) = (t.path().join("a.bin"), 0);
        s.download("/file?path=a.bin", &to, file.len() as u64, 1_000, &Cancel::default(), &mut |n| counted += n).unwrap();
        assert_eq!((fs::read(&to).unwrap() == file, counted), (true, file.len() as u64));
        let e = s.download("/file?path=stuck", &t.path().join("stuck"), file.len() as u64, 0, &Cancel::default(), &mut |_| {}).unwrap_err();
        assert!(format!("{e:#}").contains("goes on from here"), "{e:#}");
    }

    /// Many files come over a few connections that stay open, each checked against its checksum.
    #[test]
    fn many_files_share_a_few_connections() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
        static DAMAGED: AtomicUsize = AtomicUsize::new(0);
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let s = Server { base: format!("http://{}", l.local_addr().unwrap()), token: "t".into(), pool: None }.pooled();
        std::thread::spawn(move || {
            for c in l.incoming() {
                CONNECTIONS.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut c = c.unwrap();
                    let (mut got, mut buf) = (vec![], [0u8; 4096]);
                    loop {
                        while !got.ends_with(b"\r\n\r\n") {
                            match c.read(&mut buf) {
                                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                                _ => return,
                            }
                        }
                        let text = String::from_utf8_lossy(&got).into_owned();
                        got.clear();
                        let name = text.split("path=").nth(1).unwrap().split(' ').next().unwrap();
                        // f7 comes damaged once, "bad" always
                        let wrong = name == "bad" || (name == "f7" && DAMAGED.fetch_add(1, Ordering::SeqCst) == 0);
                        let body = if wrong { "x".repeat(name.len()) } else { name.to_string() };
                        write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
                    }
                });
            }
        });
        let t = tempfile::tempdir().unwrap();
        let file = |name: String| {
            let at = t.path().join("sum");
            fs::write(&at, &name).unwrap();
            let sum = crate::integrity::hash_file(&at, &Cancel::default(), &mut |_| {}).unwrap();
            FileEntry { size: name.len() as u64, mtime: 1_000, sha256: Some(sum), path: name }
        };
        let run = |files: Vec<FileEntry>| {
            let mut last = Progress::default();
            let get = |f: &FileEntry, stop: &Cancel, on: &mut dyn FnMut(i64)| get_checked(&s, "", "g", f, &t.path().join(&f.path), stop, on);
            let r = crate::downloads::fetch("test", false, &files.iter().collect::<Vec<_>>(), &get, &Cancel::default(), &mut |p| last = p.clone());
            (r, last)
        };
        let (r, p) = run((0..200).map(|i| file(format!("f{i}"))).collect());
        r.unwrap();
        assert_eq!((p.done_files, p.done_bytes), (200, p.total_bytes), "a file that came twice counts once");
        assert!((0..200).all(|i| fs::read_to_string(t.path().join(format!("f{i}"))).unwrap() == format!("f{i}")));
        assert!(CONNECTIONS.load(Ordering::SeqCst) <= crate::downloads::FIRST, "{CONNECTIONS:?} connections for 200 files");
        let (r, _) = run(vec![file("bad".into())]);
        assert!(r.unwrap_err().to_string().contains("doesn't match its checksum"));
    }

    /// How quick a real server is: `SF_SPEED_SERVER`, `STEAM_FAN_SERVER_TOKEN`, `SF_SPEED_GAME` (its id).
    /// Gets its small files for 20 seconds one at a time and 20 seconds several at once, into a
    /// temporary folder.
    #[test]
    #[ignore]
    fn speed() {
        let var = |k: &str| std::env::var(k).unwrap();
        let s = Server { base: clean(&var("SF_SPEED_SERVER")), token: var(TOKEN), pool: None };
        let id = var("SF_SPEED_GAME");
        let m: RemoteManifest = s.get_json(&format!("/manifest?id={}", q(&id))).unwrap();
        let small: Vec<&FileEntry> = m.files.iter().filter(|f| f.size < 300_000).collect();
        let t = tempfile::tempdir().unwrap();
        let say = |what: &str, files: u64, bytes: u64, took: Duration| {
            let (n, mb, t) = (files as f64, bytes as f64 / 1e6, took.as_secs_f64());
            println!("{what}: {files} files, {mb:.1} MB in {t:.1} s = {:.1} files/s, {:.2} MB/s", n / t, mb / t);
        };
        // different files each time: the server's memory would make the second round quicker
        let one: Vec<_> = small.iter().step_by(2).copied().collect();
        let many: Vec<_> = small.iter().skip(1).step_by(2).copied().collect();
        let limit = Duration::from_secs(20);
        let (began, mut n, mut bytes) = (Instant::now(), 0, 0);
        for f in one.iter().take_while(|_| began.elapsed() < limit) {
            get_checked(&s, "", &id, f, &t.path().join("one").join(&f.path), &Cancel::default(), &mut |_| {}).unwrap();
            (n, bytes) = (n + 1, bytes + f.size);
        }
        say("one at a time", n, bytes, began.elapsed());
        let (s, began, stop, mut last) = (s.pooled(), Instant::now(), Cancel::default(), Progress::default());
        let get = |f: &FileEntry, stop: &Cancel, on: &mut dyn FnMut(i64)| get_checked(&s, "", &id, f, &t.path().join("many").join(&f.path), stop, on);
        let r = crate::downloads::fetch("speed", false, &many, &get, &stop, &mut |p| {
            last = p.clone();
            if began.elapsed() > limit {
                stop.cancel();
            }
        });
        assert!(r.is_ok() || stop.is_cancelled(), "{r:?}");
        say("several at once", last.done_files, last.done_bytes, began.elapsed());
    }

    #[test]
    fn addresses_and_queries() {
        assert_eq!(clean("192.168.1.41:8484/"), "http://192.168.1.41:8484");
        assert_eq!(clean("https://nas.example.ts.net:8443"), "https://nas.example.ts.net:8443");
        assert_eq!(q("fan:Sonic The Hedgehog/Sonic World"), "fan%3ASonic%20The%20Hedgehog%2FSonic%20World");
        let cfg = Config::default();
        assert!(active(&cfg).is_none(), "no servers: folder mode");
    }
}
