//! Getting a game again from where it came from: its download link.
//!
//! * Plain file links (itch.io/GameJolt CDN links, GitHub releases, Dropbox) are downloaded directly.
//! * Google Drive share links are turned into their download address.
//! * Game Jolt game pages (`gamejolt.com/games/<name>/<id>`): the newest Windows build (see `gamejolt`).
//! * GameBanana pages (`gamebanana.com/mods/<id>`): the newest uploaded file (see `gamebanana`).
//! * GitHub projects (`github.com/STJr/SRB2`, `.../releases`): the latest release's Windows
//!   game file, e.g. `SRB2-v2215-Full.zip` (see `github`).
//! * MEGA links need the `megatools` program (`sudo pacman -S megatools`).
//! * Pages that need a browser (MediaFire, forum pages, captchas) can't be fetched:
//!   the error says so, and the app offers to open the page instead.

use crate::github::Want;
use crate::artwork::{self, Info};
use crate::config::Config;
use crate::shelf::Game;
use crate::transfer::{Cancel, Progress};
use anyhow::{bail, Context, Result};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Game sites are asked as a browser: some refuse anything else.
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) Steam-Fan/0.1";
/// Programs' downloads (emulators) are asked for as what Steam-Fan is: some sites check browsers
/// for bots (Ryujinx's shows a "not a bot" page) and give programs the file.
const PROGRAM_UA: &str = concat!("Steam-Fan/", env!("CARGO_PKG_VERSION"));
/// What to do when a game's link answers with a web page.
const GAME_BY_HAND: &str = "Download it in your browser, then use Re-download > Use a file I downloaded.";

fn downloads_root() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| crate::config::home().join(".cache")).join("steam-fan/downloads")
}

thread_local! {
    /// This job's download folder (each job runs in a thread of its own).
    static MINE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// A folder for this job's download: one of its own, so downloads at the same time (several
/// emulators, a game) don't empty each other's. Emptied for each download, like before.
fn download_dir() -> Result<PathBuf> {
    let root = downloads_root();
    prune_downloads(&root);
    let dir = MINE.with(|m| m.borrow().clone()).unwrap_or_else(|| {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        root.join(format!("{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)))
    });
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    MINE.with(|m| *m.borrow_mut() = Some(dir.clone()));
    Ok(dir)
}

/// Downloads left behind by a run that stopped halfway: gone once nothing in them changed for a day.
fn prune_downloads(root: &Path) {
    let day = std::time::Duration::from_secs(86400);
    let old = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map_or(false, |a| a > day);
    let Ok(rd) = fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            // a download still being written changes its file's date
            let quiet = old(&p) && fs::read_dir(&p).map_or(true, |r| r.flatten().all(|f| old(&f.path())));
            if quiet {
                let _ = fs::remove_dir_all(&p);
            }
        } else if old(&p) {
            let _ = fs::remove_file(&p);
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Host {
    Direct(String),
    Mega,
    /// A Game Jolt game page: its number.
    GameJolt(u64),
    /// A GameBanana page: its kind (`Mod`, `Wip`...) and number.
    GameBanana(&'static str, u64),
    /// A GitHub project's releases: owner, repo, tag (none: the latest).
    GitHub(String, String, Option<String>),
    /// Needs a browser; the name says which site.
    Manual(&'static str),
}

pub fn host_of(url: &str) -> Host {
    let low = url.to_lowercase();
    let domain = low.split("//").nth(1).unwrap_or(&low).split('/').next().unwrap_or("").to_string();
    let has = |d: &str| domain == d || domain.ends_with(&format!(".{d}"));
    if has("mega.nz") || has("mega.co.nz") {
        return Host::Mega;
    }
    if let Some(id) = crate::gamejolt::game_id(url) {
        return Host::GameJolt(id);
    }
    if let Some((m, id)) = crate::gamebanana::item_of(url) {
        return Host::GameBanana(m, id);
    }
    if let Some((o, r, t)) = crate::github::repo_of(url) {
        return Host::GitHub(o, r, t);
    }
    if has("drive.google.com") || has("docs.google.com") {
        let id = url
            .split("/d/")
            .nth(1)
            .map(|r| r.split(['/', '?']).next().unwrap_or(""))
            .or_else(|| url.split("id=").nth(1).map(|r| r.split('&').next().unwrap_or("")))
            .unwrap_or("");
        if id.is_empty() {
            return Host::Manual("Google Drive (folder links)");
        }
        return Host::Direct(format!("https://drive.usercontent.google.com/download?id={id}&export=download&confirm=t"));
    }
    if has("dropbox.com") {
        let u = url.replace("dl=0", "dl=1");
        return Host::Direct(if u.contains("dl=1") { u } else if u.contains('?') { format!("{u}&dl=1") } else { format!("{u}?dl=1") });
    }
    // Everything else is tried as a direct download: forum attachment links (SFGHQ's
    // dl-attach.php), itch.io/GameJolt file links, GitHub releases... If the reply is a web
    // page instead of a file, the download stops and says so (see `direct`).
    Host::Direct(url.to_string())
}

fn file_name_from(url: &str, disposition: Option<&str>) -> String {
    if let Some(d) = disposition {
        for part in d.split(';') {
            let p = part.trim();
            if let Some(v) = p.strip_prefix("filename*=UTF-8''").or_else(|| p.strip_prefix("filename=")) {
                let v = v.trim_matches('"');
                if !v.is_empty() {
                    return v.replace('/', "-");
                }
            }
        }
    }
    let path = url.split('?').next().unwrap_or(url);
    let last = path.rsplit('/').next().unwrap_or("");
    if last.contains('.') { last.to_string() } else { "download.zip".to_string() }
}

/// `ua`: who to say is asking. `by_hand`: what to do if the link answers with a web page.
fn direct_named(url: &str, name: Option<&str>, dir: &Path, ua: &str, by_hand: &str, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    // a long timeout: a game can be gigabytes
    let agent = ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(20)).timeout_read(std::time::Duration::from_secs(120)).build();
    let r = agent.get(url).set("User-Agent", ua).call().map_err(|e| net_error(url, e))?;
    let ctype = r.header("Content-Type").unwrap_or("").to_lowercase();
    if ctype.starts_with("text/html") {
        bail!("the link answered with a web page, not a file (it may need a login, a captcha or a click). {by_hand}");
    }
    let total: u64 = r.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let name = match name.filter(|n| !n.is_empty()) {
        Some(n) => n.replace('/', "-"),
        None => file_name_from(url, r.header("Content-Disposition")),
    };
    let out = dir.join(name);
    let mut f = fs::File::create(&out)?;
    let mut rd = r.into_reader();
    let mut buf = vec![0u8; 1 << 20];
    let mut p = Progress { total_bytes: total, total_files: 1, current: out.file_name().unwrap().to_string_lossy().into_owned(), ..Default::default() };
    let mut last = std::time::Instant::now();
    loop {
        if cancel.is_cancelled() {
            bail!("stopped");
        }
        let n = rd.read(&mut buf)?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n])?;
        p.done_bytes += n as u64;
        if last.elapsed().as_millis() > 150 {
            cb(&p);
            last = std::time::Instant::now();
        }
    }
    f.sync_all()?;
    Ok(out)
}

fn mega(url: &str, dir: &Path) -> Result<PathBuf> {
    let d = dir.to_string_lossy().into_owned();
    let tries: [(&str, Vec<&str>); 3] = [
        ("megatools", vec!["dl", "--no-progress", "--path", &d, url]),
        ("megadl", vec!["--no-progress", "--path", &d, url]),
        ("mega-get", vec![url, &d]),
    ];
    for (prog, args) in tries {
        let Ok(out) = Command::new(prog).args(&args).output() else { continue };
        if out.status.success() {
            let file = fs::read_dir(dir)?.flatten().map(|e| e.path()).find(|p| p.is_file() || p.is_dir());
            return file.context("MEGA download produced no file");
        }
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("MEGA download failed: {}", err.lines().last().unwrap_or("unknown error"));
    }
    bail!("MEGA links need megatools: sudo pacman -S megatools")
}

/// Download the game file from its link into a fresh temporary folder. Returns the file.
pub fn fetch(url: &str, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    fetch_or(url, GAME_BY_HAND, cancel, cb)
}

/// `fetch`, for a game that's there already: its own kind of file, where a link has several.
pub fn fetch_game(url: &str, g: &Game, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    fetch_want(url, Want::of(g), GAME_BY_HAND, cancel, cb)
}

/// `fetch`; `by_hand`: what to do when the link needs a browser.
pub(crate) fn fetch_or(url: &str, by_hand: &str, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    fetch_want(url, Want::Windows, by_hand, cancel, cb)
}

fn fetch_want(url: &str, want: Want, by_hand: &str, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    let dir = download_dir()?;
    match host_of(url) {
        Host::Direct(u) => direct_named(&u, None, &dir, UA, by_hand, cancel, cb),
        Host::Mega => mega(url, &dir),
        Host::GameJolt(id) => {
            let (u, b) = crate::gamejolt::resolve(id)?;
            direct_named(&u, Some(&b.filename), &dir, UA, by_hand, cancel, cb)
        }
        Host::GameBanana(m, id) => {
            let f = crate::gamebanana::resolve(m, id)?;
            direct_named(&f.url, Some(&f.name), &dir, UA, by_hand, cancel, cb)
        }
        Host::GitHub(o, r, t) => {
            let a = crate::github::resolve(&o, &r, t.as_deref(), want)?;
            let f = direct_named(&a.url, Some(&a.name), &dir, UA, by_hand, cancel, cb)?;
            if let Some(sum) = &a.sha256 {
                if crate::integrity::hash_file(&f, cancel, &mut |_| {})? != *sum {
                    bail!("{} didn't arrive whole: it doesn't match GitHub's checksum. Try again", a.name);
                }
            }
            Ok(f)
        }
        Host::Manual(site) => bail!("{site} can't be downloaded automatically. {by_hand}"),
    }
}

/// What the link serves right now (size, date, tag), to notice a newer upload. None: can't tell for this kind of link.
pub fn remote_stamp(url: &str) -> Result<Option<String>> {
    stamp_want(url, Want::Windows)
}

/// `remote_stamp`, for the file this game would get.
pub fn game_stamp(url: &str, g: &Game) -> Result<Option<String>> {
    stamp_want(url, Want::of(g))
}

fn stamp_want(url: &str, want: Want) -> Result<Option<String>> {
    let u = match host_of(url) {
        Host::Direct(u) => u,
        Host::GameJolt(id) => return Ok(Some(crate::gamejolt::latest_build(id)?.stamp())),
        Host::GameBanana(m, id) => return Ok(Some(crate::gamebanana::resolve(m, id)?.stamp())),
        Host::GitHub(o, r, t) => return Ok(Some(crate::github::resolve(&o, &r, t.as_deref(), want)?.stamp())),
        _ => return Ok(None),
    };
    let r = match ureq::head(&u).set("User-Agent", UA).timeout(std::time::Duration::from_secs(20)).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(405, _)) => ureq::get(&u).set("User-Agent", UA).set("Range", "bytes=0-0").call().map_err(|e| net_error(&u, e))?,
        Err(e) => return Err(net_error(&u, e)),
    };
    let parts: Vec<String> = ["ETag", "Last-Modified", "Content-Length", "Content-Range"]
        .iter()
        .filter_map(|h| r.header(h).map(|v| v.to_string()))
        .collect();
    Ok((!parts.is_empty()).then(|| parts.join(" | ")))
}

/// What a link leads to, without downloading it (`steam-fan link <url>`).
pub fn describe(url: &str) -> Result<String> {
    Ok(match host_of(url) {
        Host::Direct(u) => {
            let st = remote_stamp(url).unwrap_or_else(|e| Some(format!("cannot reach it: {e:#}")));
            format!("direct download\n  from:  {u}\n  serves: {}", st.unwrap_or_else(|| "unknown".into()))
        }
        Host::Mega => "MEGA (downloaded with megatools)".into(),
        Host::GameJolt(id) => {
            let (u, b) = crate::gamejolt::resolve(id)?;
            format!(
                "Game Jolt game {id}\n  build: {} ({}, version {})\n  file:  {} ({} bytes)\n  from:  {u}",
                b.id,
                b.os,
                if b.version.is_empty() { "?" } else { &b.version },
                b.filename,
                b.size
            )
        }
        Host::GameBanana(m, id) => {
            let f = crate::gamebanana::resolve(m, id)?;
            format!("GameBanana {m} {id}\n  file:  {} ({} bytes, file {})\n  from:  {}", f.name, f.size, f.id, f.url)
        }
        Host::GitHub(o, r, t) => {
            let a = crate::github::resolve(&o, &r, t.as_deref(), Want::Windows)?;
            format!("GitHub {o}/{r}, release {}\n  file:  {} ({} bytes)\n  from:  {}", a.tag, a.name, a.size, a.url)
        }
        Host::Manual(site) => format!("{site}: needs a browser"),
    })
}

/// A network error in words: what went wrong and what to try.
pub fn net_error(url: &str, e: ureq::Error) -> anyhow::Error {
    let host = url.split("//").nth(1).unwrap_or(url).split(['/', '?', ':']).next().unwrap_or(url).to_string();
    match e {
        ureq::Error::Status(code, _) => anyhow::anyhow!(
            "{host} answered {code}{}",
            match code {
                401 | 403 => ": it refuses this download (it may need a login, or it blocks VPNs)",
                404 | 410 => ": the file isn't there any more",
                429 => ": too many requests, try again later",
                520..=527 => ": the site's own server is broken behind Cloudflare, try later",
                500..=599 => ": the site has a problem, try later",
                _ => "",
            }
        ),
        ureq::Error::Transport(t) => match t.kind() {
            ureq::ErrorKind::Dns => anyhow::anyhow!(
                "can't find {host}: this computer couldn't look up the site's address. \
                 Is the internet down? A VPN or its DNS filter (Proton VPN's NetShield, for example) can block sites too: \
                 try with the VPN off, or let the server download it"
            ),
            ureq::ErrorKind::ConnectionFailed | ureq::ErrorKind::Io => anyhow::anyhow!(
                "can't connect to {host} ({t}): the site may be down, or a VPN or firewall blocks it"
            ),
            ureq::ErrorKind::InvalidUrl | ureq::ErrorKind::UnknownScheme => anyhow::anyhow!("that's not a web address: {url}"),
            _ => anyhow::anyhow!("{host}: {t}"),
        },
    }
}

/// A program's download (an emulator's release file), saved under `name`. `page`: where to get
/// it by hand if the site won't give it.
pub fn fetch_program(url: &str, name: &str, page: &str, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    let dir = download_dir()?;
    let by_hand = format!("Download it from {page} in your browser, then use file… in Settings > Emulators.");
    direct_named(url, Some(name), &dir, PROGRAM_UA, &by_hand, cancel, cb)
}

/// This job's download is used: gone (other jobs' downloads stay).
pub fn downloads_dir_clean() {
    if let Some(d) = MINE.with(|m| m.borrow_mut().take()) {
        let _ = fs::remove_dir_all(d);
    }
}

/// Is there a newer file at the game's download link?
pub fn check_update(g: &Game) -> Result<String> {
    let info = artwork::info(g);
    if info.download.trim().is_empty() {
        bail!("no download link: add it under About > Edit");
    }
    match game_stamp(info.download.trim(), g)? {
        None => Ok("This kind of link (MEGA, a web page) can't be checked for updates; open it to see.".into()),
        Some(now) if info.download_stamp.is_empty() => Ok(format!("Can't tell yet: nothing was downloaded from this link by Steam-Fan. It serves: {now}")),
        Some(now) if now == info.download_stamp => Ok("Up to date: the link still serves the same file.".into()),
        Some(_) => Ok("A different file is at the link now: probably a new version. Use Re-download.".into()),
    }
}

pub fn save_stamp(cfg: &Config, g: &Game, info: &mut Info) {
    if let Ok(Some(st)) = game_stamp(info.download.trim(), g) {
        info.download_stamp = st;
        let _ = artwork::save_info(cfg, g, info);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hosts() {
        assert_eq!(host_of("https://mega.nz/file/YQUg0J4L#Qck"), Host::Mega);
        assert_eq!(
            host_of("https://drive.google.com/file/d/1AbC_d/view?usp=sharing"),
            Host::Direct("https://drive.usercontent.google.com/download?id=1AbC_d&export=download&confirm=t".into())
        );
        assert_eq!(host_of("https://www.dropbox.com/s/x/game.zip?dl=0"), Host::Direct("https://www.dropbox.com/s/x/game.zip?dl=1".into()));
        assert_eq!(host_of("https://github.com/STJr/SRB2"), Host::GitHub("STJr".into(), "SRB2".into(), None));
        let asset = "https://github.com/STJr/SRB2/releases/download/SRB2_release_2.2.15/SRB2-v2215-Full.zip";
        assert_eq!(host_of(asset), Host::Direct(asset.into()));
        let sfghq = "https://sonicfangameshq.com/forums/dl-attach.php?uri=attachments/sonic-quantum-collision_sage2020_etherealspeed-zip.8819/";
        assert_eq!(host_of(sfghq), Host::Direct(sfghq.into()));
        assert_eq!(host_of("https://gamejolt.com/games/ChaosShards/415280"), Host::GameJolt(415280));
        assert_eq!(host_of("https://gamebanana.com/mods/548177"), Host::GameBanana("Mod", 548177));
        assert_eq!(host_of("https://gamebanana.com/dl/1699200"), Host::Direct("https://gamebanana.com/dl/1699200".into()));
        assert_eq!(host_of("https://drive.google.com/drive/folders/abc"), Host::Manual("Google Drive (folder links)"));
        assert_eq!(host_of("https://github.com/a/b/releases/download/v1/game.zip"), Host::Direct("https://github.com/a/b/releases/download/v1/game.zip".into()));
        assert_eq!(file_name_from("https://x/y/Game%20v2.zip?x=1", None), "Game%20v2.zip");
        assert_eq!(file_name_from("https://x/dl", Some("attachment; filename=\"SRB2.zip\"")), "SRB2.zip");
    }

    #[test]
    fn unknown_site_is_explained() {
        let e = ureq::get("http://srb2.invalid/").timeout(std::time::Duration::from_secs(5)).call().unwrap_err();
        let msg = net_error("http://srb2.invalid/", e).to_string();
        assert!(msg.contains("srb2.invalid"), "{msg}");
        // without a network some systems fail the lookup, others the connection: both say why
        assert!(msg.contains("can't find") || msg.contains("can't connect"), "{msg}");
    }
}
