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
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// The token this PC got when it was paired, kept with the other secrets.
pub const TOKEN: &str = "STEAM_FAN_SERVER_TOKEN";

pub struct Server {
    pub base: String,
    token: String,
}

fn agent(read_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(4)).timeout_read(Duration::from_secs(read_secs)).build()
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
    Some(Server { base: found, token: secrets::get(TOKEN) })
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

/// Can the server do this (a name from its health answer's `features`)? An older server doesn't
/// say; asked at most once a minute.
/// What the server said it can do, and when (asked again after a minute).
static KNOWN: Mutex<Option<(Instant, String, Vec<String>)>> = Mutex::new(None);

pub fn server_knows(cfg: &Config, feature: &str) -> bool {
    let Some(s) = active(cfg) else { return false };
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, base, list)) = known.as_ref() {
        if *base == s.base && at.elapsed().as_secs() < 60 {
            return list.iter().any(|f| f == feature);
        }
    }
    #[derive(Deserialize)]
    struct Health {
        #[serde(default)]
        features: Vec<String>,
    }
    let list = s.get_json::<Health>("/health").map(|h| h.features).unwrap_or_default();
    let yes = list.iter().any(|f| f == feature);
    *known = Some((Instant::now(), s.base.clone(), list));
    yes
}

/// A version's own screenshots need a server that keeps them apart from the game's: an older
/// one would put them on the whole game.
pub(crate) fn require_own_shots(cfg: &Config) -> Result<()> {
    // no server answering: say that, not "too old"
    let s = require(cfg)?;
    if !server_knows(cfg, "own-shots") {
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
pub fn update_server(cfg: &Config, status: &mut dyn FnMut(&str)) -> Result<Build> {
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
    s.upload::<Build>("/server-update", &program, &Cancel::default(), &mut |_| {})?;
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
            crate::source::net_error("http://steam-fan-server", e)
        }
    }
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("{}/api{path}", self.base)
    }
    fn req(&self, method: &str, path: &str, read_secs: u64) -> ureq::Request {
        agent(read_secs).request(method, &self.url(path)).set("Authorization", &format!("Bearer {}", self.token))
    }

    pub fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.req("GET", path, 120).call().map_err(api_error)?.into_json().context("the server's answer isn't JSON")
    }

    pub fn send_json<T: DeserializeOwned>(&self, method: &str, path: &str, body: serde_json::Value) -> Result<T> {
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
        self.req("POST", path, 300).send_bytes(bytes).map_err(api_error)?;
        Ok(())
    }

    pub fn put_bytes(&self, path: &str, bytes: &[u8]) -> Result<()> {
        self.req("PUT", path, 120).send_bytes(bytes).map_err(api_error)?;
        Ok(())
    }

    pub fn delete(&self, path: &str) -> Result<()> {
        self.req("DELETE", path, 60).call().map_err(api_error)?;
        Ok(())
    }

    /// Send a file as the body of a request (game archives: streamed, not read into memory).
    pub fn upload<T: DeserializeOwned>(&self, path: &str, file: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<T> {
        struct Counting<'a> {
            f: fs::File,
            p: Progress,
            cb: &'a mut dyn FnMut(&Progress),
            cancel: &'a Cancel,
        }
        impl Read for Counting<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.cancel.is_cancelled() {
                    return Err(std::io::Error::other("stopped"));
                }
                let n = self.f.read(buf)?;
                self.p.done_bytes += n as u64;
                (self.cb)(&self.p);
                Ok(n)
            }
        }
        let size = fs::metadata(file)?.len();
        let p = Progress { total_bytes: size, total_files: 1, current: "sending to the server".into(), ..Default::default() };
        let r = Counting { f: fs::File::open(file)?, p, cb, cancel };
        self.req("POST", path, 3600)
            .set("Content-Length", &size.to_string())
            .send(r)
            .map_err(|e| match &e {
                // cut off while sending: the server ended it (or restarted, or the network dropped)
                ureq::Error::Transport(t) if t.kind() == ureq::ErrorKind::Io && !cancel.is_cancelled() => anyhow::anyhow!(
                    "the server stopped taking the file part-way. It may have refused it: the reason is in its log \
                     (Container Manager → Container → steam-fan-server → Log, or `docker logs steam-fan-server`)"
                ),
                _ => api_error(e),
            })?
            .into_json()
            .context("the server's answer isn't JSON")
    }

    /// Download into `dst`, resuming a cut-off download (`.steam-fan-part` next to it).
    /// The file gets `mtime` as its date, so later checks see it's the same as the server's.
    pub fn download(&self, path: &str, dst: &Path, size: u64, mtime: i64, cancel: &Cancel, on_bytes: &mut dyn FnMut(u64)) -> Result<()> {
        fs::create_dir_all(dst.parent().context("no folder")?)?;
        let part = dst.with_file_name(format!(".{}.steam-fan-part", dst.file_name().unwrap().to_string_lossy()));
        let mut have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if have > size {
            have = 0;
        }
        let mut req = self.req("GET", path, 300);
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
        on_bytes(have);
        let mut rd = resp.into_reader();
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            if cancel.is_cancelled() {
                bail!("stopped");
            }
            let n = rd.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            on_bytes(n as u64);
        }
        out.flush()?;
        if mtime > 0 {
            out.set_modified(UNIX_EPOCH + Duration::from_secs(mtime as u64))?;
        }
        drop(out);
        let got = fs::metadata(&part)?.len();
        if got != size {
            bail!("{} arrived incomplete ({got} of {size} bytes); press Play again to resume", dst.display());
        }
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

/// Pair this PC with a server: the code comes from `steam-fan-server pair` on the NAS.
/// The token is kept in the secrets file.
pub fn pair(base: &str, code: &str, device: &str) -> Result<()> {
    let base = clean(base);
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

/// This computer's name, for pairing.
pub fn device_name() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .or_else(|| fs::read_to_string("/etc/hostname").ok())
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
    let snap: Snapshot = s.get_json("/snapshot")?;
    for g in &snap.games {
        db.set_program(&g.id, &g.program, g.platform)?;
        if g.built > 0 {
            db.set_built(&g.id, g.built)?;
        }
    }
    let n = snap.games.len();
    let mut groups = HashMap::new();
    groups.insert("server".to_string(), GroupScan { path: "server".into(), mtime: 0, subgroups: vec![], games: snap.games.clone() });
    db.save_groups(&groups)?;
    // info, and which pictures and screenshots each entry has
    for t in crate::library::titles(snap.games) {
        let id = t.id();
        let dir = artwork::cache_dir(&t.game);
        fs::create_dir_all(&dir)?;
        if crate::pending::waiting(&id) {
            // a change made here waits to be sent: what the server has would undo it
        } else {
            match snap.info.get(&id) {
                Some(i) => fs::write(dir.join("info.toml"), toml::to_string_pretty(i)?)?,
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
    let t = fs::read_to_string(artwork::cache_dir(g).join(REMOTE_ART)).ok()?;
    let want: Vec<(Art, i64)> = serde_json::from_str(&t).ok()?;
    Some(want.into_iter().map(|(a, _)| a).collect())
}

/// Does a game's picture cache lack something the server has, or hold one it removed?
/// Only then is the server asked (no network here). A cached picture is shown right away,
/// even when the server is away.
pub fn art_stale(g: &Game) -> bool {
    if crate::pending::waiting(&g.title_id()) {
        return false;
    }
    let dir = artwork::cache_dir(g);
    let Some(want) = fs::read_to_string(dir.join(REMOTE_ART)).ok().and_then(|t| serde_json::from_str::<Vec<(Art, i64)>>(&t).ok()) else {
        return false;
    };
    Art::all().into_iter().any(|a| {
        let have = artwork::local(g, a);
        match want.iter().find(|(k, _)| *k == a) {
            None => have.is_some(),
            Some((_, mtime)) => !have.map_or(false, |p| crate::shelf::mtime(&p) / 1_000_000_000 >= *mtime),
        }
    })
}

/// Bring a game's pictures from the server into the artwork cache (only new or changed ones).
/// Returns whether anything changed.
/// Not while a change made here waits for the server (it would be undone).
pub fn fetch_art(cfg: &Config, g: &Game) -> Result<bool> {
    if crate::pending::waiting(&g.title_id()) {
        return Ok(false);
    }
    let dir = artwork::cache_dir(g);
    let want: Vec<(Art, i64)> = fs::read_to_string(dir.join(REMOTE_ART)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut changed = false;
    let mut server = None;
    for a in Art::all() {
        let have = artwork::local(g, a);
        match want.iter().find(|(k, _)| *k == a) {
            None => {
                if let Some(p) = have {
                    let _ = fs::remove_file(p);
                    changed = true;
                }
            }
            Some((_, mtime)) => {
                let fresh = have.as_ref().map_or(false, |p| crate::shelf::mtime(p) / 1_000_000_000 >= *mtime);
                if fresh {
                    continue;
                }
                if server.is_none() {
                    server = Some(require(cfg)?);
                }
                let bytes = server.as_ref().unwrap().get_bytes(&format!("/art?id={}&kind={}", q(&g.title_id()), a.name()))?;
                if let Some(p) = have {
                    let _ = fs::remove_file(p);
                }
                artwork::forget_views(&dir, a.name());
                let ext = match image::guess_format(&bytes) {
                    Ok(image::ImageFormat::Jpeg) => "jpg",
                    Ok(image::ImageFormat::WebP) => "webp",
                    _ => "png",
                };
                let p = dir.join(format!("{}.{ext}", a.name()));
                fs::write(&p, &bytes)?;
                fs::File::options().write(true).open(&p)?.set_modified(UNIX_EPOCH + Duration::from_secs(*mtime as u64))?;
                changed = true;
            }
        }
    }
    if changed {
        let _ = fs::remove_file(dir.join("cover-thumb.jpg"));
    }
    Ok(changed)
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
    let p = s.cache().join(name);
    if !p.is_file() {
        let bytes = require(cfg)?.get_bytes(&format!("/art?{}&shot={}", s.query(), q(name)))?;
        fs::create_dir_all(p.parent().unwrap())?;
        fs::write(&p, bytes)?;
    }
    Ok(p)
}

// ---------------------------------------------------------------- game files

#[derive(Debug, Clone, Deserialize)]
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
}

pub fn manifest(cfg: &Config, g: &Game) -> Result<RemoteManifest> {
    require(cfg)?.get_json(&format!("/manifest?id={}", q(&g.id)))
}

fn secs(p: &Path) -> Option<i64> {
    fs::metadata(p).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// Is this local file the server's (same size and date, as set when it was downloaded)?
fn same(p: &Path, f: &FileEntry) -> bool {
    fs::metadata(p).map_or(false, |m| m.is_file() && m.len() == f.size) && secs(p) == Some(f.mtime)
}

/// Copy a game from the server to this PC: only missing or changed files, each checked
/// against its checksum when the server has one.
pub fn install(cfg: &Config, db: &Db, g: &Game, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    let s = require(cfg)?;
    let m: RemoteManifest = s.get_json(&format!("/manifest?id={}", q(&g.id)))?;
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
    let mut p = Progress { total_bytes: need, total_files: todo.len() as u64, ..Default::default() };
    for f in &todo {
        p.current = f.path.clone();
        let target = dst.join(&f.path);
        let before = p.done_bytes;
        let mut on = |n: u64| {
            p.done_bytes += n;
            cb(&p);
        };
        let path = format!("/file?id={}&path={}", q(&g.id), q(&f.path));
        s.download(&path, &target, f.size, f.mtime, cancel, &mut on)?;
        if let Some(want) = &f.sha256 {
            let got = crate::integrity::hash_file(&target, cancel, &mut |_| {})?;
            if &got != want {
                // once more from the start
                p.done_bytes = before;
                let _ = fs::remove_file(&target);
                let mut on = |n: u64| {
                    p.done_bytes += n;
                    cb(&p);
                };
                s.download(&path, &target, f.size, f.mtime, cancel, &mut on)?;
                if &crate::integrity::hash_file(&target, cancel, &mut |_| {})? != want {
                    bail!("{} doesn't match its checksum, also downloaded again: the server's copy may be damaged (Verify it there)", f.path);
                }
            }
        }
        p.done_files += 1;
        cb(&p);
    }
    if m.checksums {
        db.log(&g.id, "download checked against its checksums");
    }
    if matches!(g.kind, crate::shelf::Kind::Fan | crate::shelf::Kind::NonSteam | crate::shelf::Kind::Rom) {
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
    let m = manifest(cfg, g)?;
    let by: HashMap<&str, &FileEntry> = m.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let mut out = vec![];
    for e in walkdir::WalkDir::new(local).follow_links(false) {
        let e = e?;
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e.path().strip_prefix(local)?.to_path_buf();
        if exclude(&rel) {
            continue;
        }
        let key = rel.to_string_lossy().replace('\\', "/");
        match by.get(key.as_str()) {
            Some(f) if same(e.path(), f) => {}
            _ => out.push(rel),
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- saves

/// Bring newer save files from the server into this PC's copy of the save area.
pub fn pull_saves(cfg: &Config, g: &Game) -> Result<u64> {
    pull_tree(cfg, &g.id, &g.save_path(cfg))
}

/// Send newer save files from this PC's copy of the save area to the server.
pub fn push_saves(cfg: &Config, g: &Game) -> Result<u64> {
    push_tree(cfg, &g.id, &g.save_path(cfg))
}

/// Newer files of a save area on the server (a game's, or an emulator's data) into `root`.
pub fn pull_tree(cfg: &Config, id: &str, root: &Path) -> Result<u64> {
    let s = require(cfg)?;
    let list: Vec<FileEntry> = s.get_json(&format!("/saves?id={}", q(id)))?;
    let mut n = 0;
    for f in list {
        let p = root.join(&f.path);
        if secs(&p).map_or(false, |t| t >= f.mtime) {
            continue;
        }
        s.download(&format!("/save?id={}&path={}", q(id), q(&f.path)), &p, f.size, f.mtime, &Cancel::default(), &mut |_| {})?;
        n += 1;
    }
    Ok(n)
}

/// Newer files of `root` to a save area on the server. Nothing there is ever deleted.
pub fn push_tree(cfg: &Config, id: &str, root: &Path) -> Result<u64> {
    if !root.is_dir() {
        return Ok(0);
    }
    let s = require(cfg)?;
    let list: Vec<FileEntry> = s.get_json(&format!("/saves?id={}", q(id)))?;
    let theirs: HashMap<String, i64> = list.into_iter().map(|f| (f.path, f.mtime)).collect();
    let mut n = 0;
    for e in walkdir::WalkDir::new(root).follow_links(false) {
        let e = e?;
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e.path().strip_prefix(root)?.to_string_lossy().replace('\\', "/");
        if rel.ends_with(".steam-fan-part") {
            continue;
        }
        let mine = secs(e.path()).unwrap_or(0);
        if theirs.get(&rel).map_or(false, |t| *t >= mine) {
            continue;
        }
        let bytes = fs::read(e.path())?;
        s.put_bytes(&format!("/save?id={}&path={}&mtime={mine}", q(id), q(&rel)), &bytes)?;
        n += 1;
    }
    Ok(n)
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
    let s = require(cfg)?;
    let m: RemoteManifest = s.get_json(&format!("/manifest?id={}", q(id)))?;
    let todo: Vec<&FileEntry> = m.files.iter().filter(|f| !same(&dst.join(&f.path), f)).collect();
    fs::create_dir_all(dst)?;
    let mut p = Progress { total_bytes: todo.iter().map(|f| f.size).sum(), total_files: todo.len() as u64, ..Default::default() };
    for f in &todo {
        p.current = f.path.clone();
        let mut on = |n: u64| {
            p.done_bytes += n;
            cb(&p);
        };
        s.download(&format!("/file?id={}&path={}", q(id), q(&f.path)), &dst.join(&f.path), f.size, f.mtime, cancel, &mut on)?;
        p.done_files += 1;
        cb(&p);
    }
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
    if server_knows(cfg, "emulator-sources") {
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
    if !server_knows(cfg, "emulator-system") {
        bail!("{}", OLD_FOR_SYSTEM_FILES);
    }
    require(cfg)?.get_json("/emulator-system")
}

// ---------------------------------------------------------------- the shelf's trash

const OLD_FOR_TRASH: &str = "Steam-Fan-Server on the NAS is older than removing games from the shelf: press Update server (Settings > Steam-Fan-Server) first";

/// Does the server have a trash? Asked before this PC's copy is removed.
pub fn trash_ready(cfg: &Config) -> Result<()> {
    require(cfg)?;
    if !server_knows(cfg, "shelf-trash") {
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

const OLD_FOR_SYSTEM_FILES: &str = "Steam-Fan-Server on the NAS is older than System files: press Update server (Settings > Steam-Fan-Server) first";

/// Send keys, a firmware or a BIOS (a file, an archive, or a folder zipped first) to the server,
/// which puts what's needed in place on its shelf.
pub fn system_file_upload(cfg: &Config, id: &str, kind: &str, source: &Path, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    if !server_knows(cfg, "emulator-system") {
        bail!("{}", OLD_FOR_SYSTEM_FILES);
    }
    let s = require(cfg)?;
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
    let s = require(cfg)?;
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
            fs::create_dir_all(nl.parent().unwrap())?;
            fs::rename(&old, &nl)?;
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
    let s = require(cfg)?;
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
    Ok(PathBuf::from(msg))
}

/// Add a game to the server's shelf from an archive or folder on this PC.
pub fn import(cfg: &Config, db: &mut Db, source: &Path, kind: crate::shelf::Kind, group: &str, name: &str, version: &str, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let s = require(cfg)?;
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
    #[derive(Deserialize)]
    struct Started {
        job: u64,
    }
    let path = format!("/import?kind={}&group={}&name={}&version={}&filename={}", kind.prefix(), q(group), q(name), q(version), q(&fname));
    status("sending to the server");
    let st: Result<Started> = s.upload(&path, &file, cancel, cb);
    if source.is_dir() {
        let _ = fs::remove_file(&file);
    }
    let msg = s.wait(st?.job, cancel, status, cb)?;
    refresh(cfg, db)?;
    Ok(msg)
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
    let m: RemoteManifest = s.get_json(&format!("/manifest?id={}", q(&g.id)))?;
    let local = g.local_path(cfg);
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
            s.download(&format!("/file?id={}&path={}", q(&g.id), q(&f.path)), &target, f.size, f.mtime, cancel, &mut |_| {})?;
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

    #[test]
    fn addresses_and_queries() {
        assert_eq!(clean("192.168.1.41:8484/"), "http://192.168.1.41:8484");
        assert_eq!(clean("https://nas.example.ts.net:8443"), "https://nas.example.ts.net:8443");
        assert_eq!(q("fan:Sonic The Hedgehog/Sonic World"), "fan%3ASonic%20The%20Hedgehog%2FSonic%20World");
        let cfg = Config::default();
        assert!(active(&cfg).is_none(), "no servers: folder mode");
    }
}
