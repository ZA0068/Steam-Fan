//! Games that update themselves. Some Ikemen GO fangames (BEYOND JUMP ULTIMATE STARS) ship
//! "IkemenLab-Updater": `updater.json` names the update server and the game's public key, and
//! `updater/installed.json` is the signed list of every file of the installed version (path,
//! size, SHA-256). The update server has `latest.json`, the signed list of each version, and
//! every file under `objects/<first 2 hex>/<sha256>`.
//!
//! Steam-Fan updates the shelf copy the way the game's own Updater.exe would, without running
//! it: only the files that differ, each checked against the list, the list checked against the
//! game's key. Nothing changes until every new file is downloaded and checked. The files it
//! replaces stay in `.steam-fan-undo` until the next update, so Undo puts the old version back.

use crate::config::Config;
use crate::shelf::Game;
use crate::transfer::{Cancel, Progress};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

pub const CONFIG: &str = "updater.json";
pub const INSTALLED: &str = "updater/installed.json";
const INSTALLED_SIG: &str = "updater/installed.json.sig";
/// The files the last update replaced (and its journal); in the game's folder, never sent to PCs.
pub const UNDO: &str = ".steam-fan-undo";
/// New files being downloaded; kept when an update stops, so the next try goes on from there.
pub const STAGING: &str = ".steam-fan-update";
const JOURNAL: &str = "undo.json";
const CHECKSUMS: &str = "checksums.sha256";
/// After Undo: the version undone (its sequence number). Updates up to it aren't put on by
/// themselves (only when asked).
const HOLD: &str = ".steam-fan-hold";
const UA: &str = concat!("Steam-Fan/", env!("CARGO_PKG_VERSION"));
/// Downloads at the same time (the game's own updater uses 4 too).
const AT_ONCE: usize = 4;
/// Files a player changes that the game's updater never replaces.
const USER_FILES: [&str; 3] = ["save/mods/online.json", "save/mods/menuproto/select.json", "save/mods/menuproto/stagesort.json"];

#[derive(Deserialize)]
struct Setup {
    #[serde(default)]
    game: String,
    url: String,
    #[serde(rename = "publicKey", default)]
    public_key: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// The signed list of a version's files.
#[derive(Deserialize, Clone, Debug)]
struct List {
    #[serde(default)]
    game: String,
    version: String,
    seq: u64,
    #[serde(default)]
    date: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    protect: Vec<String>,
    /// Files under save/ that come with the game (updated like any other file).
    #[serde(default, rename = "saveShip")]
    save_ship: Vec<String>,
    files: Vec<Entry>,
}

#[derive(Deserialize)]
struct Head {
    #[serde(default)]
    version: String,
    #[serde(default)]
    seq: u64,
    #[serde(default)]
    date: String,
}

#[derive(Deserialize)]
struct Latest {
    #[serde(default)]
    game: String,
    version: String,
    seq: u64,
    manifest: String,
    sig: String,
    sha256: String,
    size: u64,
}

/// What a game's folder has (nothing asked over the network).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Here {
    /// The installed version ("" when the game keeps no record of it).
    pub version: String,
    pub seq: u64,
    pub date: String,
    /// The version Undo goes back to.
    pub undo_to: Option<String>,
    /// Undone: that version (and older) is only put on again when asked.
    pub held: bool,
}

/// What the game's update server has, compared with the folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct News {
    /// What the folder has.
    pub version: String,
    pub seq: u64,
    pub latest: String,
    pub latest_seq: u64,
    pub date: String,
    pub notes: String,
    /// Files to download and their size (0 when only the version was asked).
    pub files: usize,
    pub bytes: u64,
    /// Files the new version doesn't have any more.
    pub removed: usize,
    /// Saves and protected files someone changed: the update leaves them as they are.
    pub kept: usize,
    /// Only the version was asked: files, bytes and notes aren't known.
    pub quick: bool,
}

impl News {
    pub fn newer(&self) -> bool {
        self.latest_seq > self.seq
    }

    pub fn text(&self) -> String {
        if !self.newer() {
            return format!("Up to date: {} is the newest version{}.", self.version, on(&self.date));
        }
        let was = if self.version.is_empty() { String::new() } else { format!(" (the shelf has {})", self.version) };
        if self.quick {
            return format!("{} is out{}{was}.", self.latest, on(&self.date));
        }
        let mut s = format!("{} is out{}{was}: {} files to download ({})", self.latest, on(&self.date), self.files, crate::transfer::human(self.bytes));
        if self.removed > 0 {
            s.push_str(&format!(", {} to remove", self.removed));
        }
        if self.kept > 0 {
            s.push_str(&format!("; {} changed saves stay as they are", self.kept));
        }
        s.push('.');
        s
    }
}

fn on(date: &str) -> String {
    let d = date.split_whitespace().next().unwrap_or("");
    if d.is_empty() { String::new() } else { format!(" ({d})") }
}

/// Does this game update itself? What version its folder has.
pub fn here(dir: &Path) -> Option<Here> {
    if !dir.join(CONFIG).is_file() {
        return None;
    }
    let head: Option<Head> = fs::read(dir.join(INSTALLED)).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let (version, seq, date) = head.map(|h| (h.version, h.seq, h.date)).unwrap_or_default();
    Some(Here { version, seq, date, undo_to: journal(dir).map(|j| j.from_version), held: hold(dir).is_some_and(|h| h >= seq) })
}

/// Steam-Fan's own folders in a game's folder: never copied to a PC or counted as the game's.
pub fn is_ours(rel: &Path) -> bool {
    rel.components().any(|c| matches!(c, Component::Normal(n) if n == UNDO || n == STAGING || n == HOLD))
}

fn hold(dir: &Path) -> Option<u64> {
    fs::read_to_string(dir.join(HOLD)).ok()?.trim().parse().ok()
}

fn setup(dir: &Path) -> Result<Setup> {
    let s: Setup = serde_json::from_slice(&fs::read(dir.join(CONFIG)).context("the game has no updater.json")?).context("the game's updater.json can't be read")?;
    if !(s.url.starts_with("https://") || s.url.starts_with("http://")) {
        bail!("updater.json's update address isn't a web address: {}", s.url);
    }
    if s.public_key.trim().is_empty() {
        bail!("updater.json has no key to check updates with: Steam-Fan doesn't put on updates it can't check");
    }
    Ok(s)
}

fn base_url(s: &Setup) -> String {
    let u = s.url.trim();
    if u.ends_with('/') { u.to_string() } else { format!("{u}/") }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(60)).user_agent(UA).build()
}

fn get_bytes(agent: &ureq::Agent, url: &str, max: u64) -> Result<Vec<u8>> {
    let r = agent.get(url).call().map_err(|e| crate::source::net_error(url, e))?;
    let mut v = vec![];
    r.into_reader().take(max + 1).read_to_end(&mut v)?;
    if v.len() as u64 > max {
        bail!("{url} is bigger than it should be");
    }
    Ok(v)
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The list must be signed with the game's own key (from updater.json).
fn signed(key_hex: &str, body: &[u8], sig: &[u8]) -> Result<()> {
    let key: [u8; 32] = unhex(key_hex).and_then(|k| k.try_into().ok()).context("updater.json's key isn't a valid key")?;
    let sig: [u8; 64] = std::str::from_utf8(sig).ok().and_then(unhex).and_then(|s| s.try_into().ok()).context("the update's signature is malformed: refusing it, nothing changed")?;
    let key = ed25519_dalek::VerifyingKey::from_bytes(&key).map_err(|_| anyhow!("updater.json's key isn't a valid key"))?;
    key.verify_strict(body, &ed25519_dalek::Signature::from_bytes(&sig))
        .map_err(|_| anyhow!("the update isn't signed with the game's key (damaged or tampered): refusing it, nothing changed"))
}

/// A path from the list: inside the game's folder, and not one of Steam-Fan's.
fn safe(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.contains('\\')
        && !rel.contains(':')
        && Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)))
        && !rel.split('/').any(|p| p.starts_with(".steam-fan"))
        && !rel.eq_ignore_ascii_case(INSTALLED)
        && !rel.eq_ignore_ascii_case(INSTALLED_SIG)
}

/// `rel` inside `dir` as it is on disk: the game was made on Windows, where a list's "Chars/x"
/// and the folder "chars/x" are the same.
fn on_disk(dir: &Path, rel: &str) -> String {
    let mut have = PathBuf::new();
    let mut out: Vec<String> = vec![];
    for part in rel.split('/') {
        let exact = dir.join(&have).join(part);
        let name = if exact.exists() {
            part.to_string()
        } else {
            fs::read_dir(dir.join(&have))
                .ok()
                .and_then(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| n.eq_ignore_ascii_case(part)))
                .unwrap_or_else(|| part.to_string())
        };
        have.push(&name);
        out.push(name);
    }
    out.join("/")
}

fn hash_of(p: &Path) -> Result<String> {
    crate::integrity::hash_file(p, &Cancel::default(), &mut |_| {})
}

fn matches(low: &str, pattern: &str) -> bool {
    let p = pattern.to_lowercase();
    if p.ends_with('/') { low.starts_with(&p) } else { low == p }
}

impl List {
    fn protected(&self, rel: &str) -> bool {
        let low = rel.to_lowercase();
        USER_FILES.contains(&low.as_str()) || self.protect.iter().any(|p| matches(&low, p))
    }

    /// A player's save: replaced only while it's still the one the game came with.
    fn save(&self, rel: &str) -> bool {
        let low = rel.to_lowercase();
        low.starts_with("save/") && !self.save_ship.iter().any(|p| matches(&low, p))
    }
}

/// What an update does to a folder.
struct Plan {
    old: List,
    new: List,
    /// The new list as the server has it, and its signature: written as the game's record.
    list_bytes: Vec<u8>,
    sig: Vec<u8>,
    fetch: Vec<Entry>,
    remove: Vec<String>,
    kept: usize,
    base: String,
}

impl Plan {
    fn news(&self) -> News {
        News {
            version: self.old.version.clone(),
            seq: self.old.seq,
            latest: self.new.version.clone(),
            latest_seq: self.new.seq,
            date: self.new.date.clone(),
            notes: self.new.notes.clone(),
            files: self.fetch.len(),
            bytes: self.fetch.iter().map(|e| e.size).sum(),
            removed: self.remove.len(),
            kept: self.kept,
            quick: false,
        }
    }
}

fn installed(dir: &Path) -> Result<List> {
    let b = fs::read(dir.join(INSTALLED)).context("the game keeps no record of its installed version (updater/installed.json): run its own \"Repair Game Files\" once")?;
    serde_json::from_slice(&b).context("the game's record of its installed version (updater/installed.json) can't be read")
}

fn latest(agent: &ureq::Agent, base: &str, s: &Setup) -> Result<Latest> {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let l: Latest = serde_json::from_slice(&get_bytes(agent, &format!("{base}latest.json?t={t}"), 64 * 1024)?).context("the update server's latest.json can't be read")?;
    if !s.game.is_empty() && !l.game.is_empty() && l.game != s.game {
        bail!("the update server is for {}, not {}: nothing changed", l.game, s.game);
    }
    Ok(l)
}

fn quick(dir: &Path, old: &Head) -> Result<News> {
    let s = setup(dir)?;
    let base = base_url(&s);
    let l = latest(&agent(), &base, &s)?;
    Ok(News { version: old.version.clone(), seq: old.seq, latest: l.version, latest_seq: l.seq, quick: true, ..Default::default() })
}

/// Ask the game's update server. Without `full` only its newest version is asked (one small
/// file); with it, also what would change (its list of files, ~1 MB).
pub fn check(dir: &Path, full: bool) -> Result<News> {
    if !full {
        let head: Head = fs::read(dir.join(INSTALLED)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Head { version: String::new(), seq: 0, date: String::new() });
        let mut n = quick(dir, &head)?;
        if !n.newer() {
            n.date = head.date;
        }
        return Ok(n);
    }
    match plan(dir)? {
        Ok(p) => Ok(p.news()),
        Err(n) => Ok(n),
    }
}

/// What an update would do, or the news that there's none.
fn plan(dir: &Path) -> Result<std::result::Result<Plan, News>> {
    let s = setup(dir)?;
    let old = installed(dir)?;
    let base = base_url(&s);
    let agent = agent();
    let l = latest(&agent, &base, &s)?;
    if l.seq <= old.seq {
        return Ok(Err(News { version: old.version.clone(), seq: old.seq, latest: l.version, latest_seq: l.seq, date: old.date.clone(), notes: old.notes.clone(), ..Default::default() }));
    }
    for p in [&l.manifest, &l.sig] {
        if !safe(p) {
            bail!("the update server names a strange file ({p}): nothing changed");
        }
    }
    let list_bytes = get_bytes(&agent, &format!("{base}{}", l.manifest), l.size.max(1))?;
    if list_bytes.len() as u64 != l.size || hex(&Sha256::digest(&list_bytes)) != l.sha256.to_lowercase() {
        bail!("the list of files came down damaged (it doesn't match latest.json): nothing changed");
    }
    let sig = get_bytes(&agent, &format!("{base}{}", l.sig), 1024)?;
    signed(&s.public_key, &list_bytes, &sig)?;
    let new: List = serde_json::from_slice(&list_bytes).context("the new list of files can't be read")?;
    if new.version != l.version || new.seq != l.seq || (!s.game.is_empty() && !new.game.is_empty() && new.game != s.game) {
        bail!("the list of files doesn't match latest.json (game or version): nothing changed");
    }
    let olds: HashMap<String, &Entry> = old.files.iter().map(|e| (e.path.to_lowercase(), e)).collect();
    let news: BTreeSet<String> = new.files.iter().map(|e| e.path.to_lowercase()).collect();
    let (mut fetch, mut remove, mut kept) = (vec![], vec![], 0);
    for e in &new.files {
        if !safe(&e.path) {
            bail!("the new list has a file outside the game's folder ({}): nothing changed", e.path);
        }
        if e.sha256.len() != 64 || unhex(&e.sha256).is_none() {
            bail!("the new list has a bad checksum for {}: nothing changed", e.path);
        }
        let disk = dir.join(on_disk(dir, &e.path));
        let meta = fs::metadata(&disk).ok().filter(|m| m.is_file());
        let was = olds.get(&e.path.to_lowercase());
        let same_as_before = was.is_some_and(|o| o.sha256.eq_ignore_ascii_case(&e.sha256));
        let right_size = meta.as_ref().is_some_and(|m| m.len() == e.size);
        if same_as_before && right_size {
            continue;
        }
        if meta.is_some() && (new.protected(&e.path) || new.save(&e.path)) {
            // only replaced while it's still what the game came with
            let original = was.is_some_and(|o| meta.as_ref().is_some_and(|m| m.len() == o.size) && hash_of(&disk).is_ok_and(|h| h.eq_ignore_ascii_case(&o.sha256)));
            if new.protected(&e.path) || !original {
                if !(right_size && hash_of(&disk).is_ok_and(|h| h.eq_ignore_ascii_case(&e.sha256))) {
                    kept += 1;
                }
                continue;
            }
        }
        if right_size && hash_of(&disk).is_ok_and(|h| h.eq_ignore_ascii_case(&e.sha256)) {
            continue; // already the new one
        }
        fetch.push(e.clone());
    }
    for o in &old.files {
        if news.contains(&o.path.to_lowercase()) || !safe(&o.path) || new.protected(&o.path) {
            continue;
        }
        let rel = on_disk(dir, &o.path);
        let disk = dir.join(&rel);
        if !disk.is_file() {
            continue;
        }
        if new.save(&o.path) && !hash_of(&disk).is_ok_and(|h| h.eq_ignore_ascii_case(&o.sha256)) {
            kept += 1;
            continue;
        }
        remove.push(rel);
    }
    Ok(Ok(Plan { old, new, list_bytes, sig, fetch, remove, kept, base }))
}

/// One update or undo at a time per game.
static BUSY: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct Busy(PathBuf);
impl Busy {
    fn take(dir: &Path) -> Result<Busy> {
        if !BUSY.lock().unwrap().insert(dir.to_path_buf()) {
            bail!("this game is being updated already");
        }
        Ok(Busy(dir.to_path_buf()))
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.lock().unwrap().remove(&self.0);
    }
}

enum Msg {
    Bytes(i64),
    Done(String),
    Failed(anyhow::Error),
}

/// Download one file into `staging`, checked against its size and checksum.
fn fetch_one(agent: &ureq::Agent, base: &str, e: &Entry, staging: &Path, stop: &dyn Fn() -> bool, sent: &dyn Fn(i64)) -> Result<()> {
    let dst = staging.join(&e.path);
    if fs::metadata(&dst).is_ok_and(|m| m.len() == e.size) && hash_of(&dst).is_ok_and(|h| h.eq_ignore_ascii_case(&e.sha256)) {
        sent(e.size as i64); // from an update that was stopped
        return Ok(());
    }
    fs::create_dir_all(dst.parent().unwrap())?;
    let part = PathBuf::from(format!("{}.part", dst.display()));
    let url = format!("{base}objects/{}/{}", &e.sha256[..2].to_lowercase(), e.sha256.to_lowercase());
    let mut last = None;
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2 * attempt));
        }
        let mut got = 0i64;
        let r = (|| -> Result<()> {
            let r = agent.get(&url).call().map_err(|er| crate::source::net_error(&url, er))?;
            let mut rd = r.into_reader().take(e.size + 1);
            let mut f = fs::File::create(&part)?;
            let mut h = Sha256::new();
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                if stop() {
                    bail!("stopped");
                }
                let n = rd.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
                f.write_all(&buf[..n])?;
                got += n as i64;
                sent(n as i64);
            }
            f.flush()?;
            if got as u64 != e.size || !hex(&h.finalize()).eq_ignore_ascii_case(&e.sha256) {
                bail!("{} came down damaged (it doesn't match the game's list)", e.path);
            }
            Ok(())
        })();
        match r {
            Ok(()) => {
                fs::rename(&part, &dst)?;
                return Ok(());
            }
            Err(err) => {
                let _ = fs::remove_file(&part);
                sent(-got);
                if stop() {
                    return Err(err);
                }
                last = Some(err);
            }
        }
    }
    Err(last.unwrap())
}

fn download_all(base: &str, files: &[Entry], staging: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    let agent = agent();
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let stop = || cancel.is_cancelled() || failed.load(Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel::<Msg>();
    let mut p = Progress { total_bytes: files.iter().map(|e| e.size).sum(), total_files: files.len() as u64, ..Default::default() };
    let mut first_err = None;
    std::thread::scope(|sc| {
        for _ in 0..AT_ONCE.min(files.len()) {
            let tx = tx.clone();
            let (agent, next, stop) = (&agent, &next, &stop);
            sc.spawn(move || loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= files.len() || stop() {
                    break;
                }
                let sent = |n: i64| {
                    let _ = tx.send(Msg::Bytes(n));
                };
                match fetch_one(agent, base, &files[i], staging, stop, &sent) {
                    Ok(()) => {
                        let _ = tx.send(Msg::Done(files[i].path.clone()));
                    }
                    Err(e) => {
                        let _ = tx.send(Msg::Failed(e));
                        break;
                    }
                }
            });
        }
        drop(tx);
        for m in rx {
            match m {
                Msg::Bytes(n) => p.done_bytes = (p.done_bytes as i64 + n).max(0) as u64,
                Msg::Done(path) => {
                    p.done_files += 1;
                    p.current = path;
                }
                Msg::Failed(e) => {
                    failed.store(true, Ordering::Relaxed);
                    first_err.get_or_insert(e);
                }
            }
            cb(&p);
        }
    });
    if cancel.is_cancelled() {
        bail!("stopped: nothing changed (what was downloaded is kept for the next try)");
    }
    if let Some(e) = first_err {
        return Err(e.context("the update stopped: nothing changed (what was downloaded is kept for the next try)"));
    }
    Ok(())
}

/// Verify on the shelf: download damaged or missing files again from the game's update server,
/// by the checksums Steam-Fan keeps (`sums`). Those put back are taken out of `left`.
pub fn repair(dir: &Path, left: &mut Vec<String>, sums: &crate::integrity::Manifest, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Vec<String>> {
    let s = setup(dir)?;
    let base = base_url(&s);
    let agent = agent();
    let staging = dir.join(STAGING).join("repair");
    let mut p = Progress { total_files: left.len() as u64, total_bytes: left.iter().filter_map(|r| sums.get(r)).map(|v| v.0).sum(), ..Default::default() };
    let mut fixed = vec![];
    left.retain(|rel| {
        let Some((size, sha)) = sums.get(rel) else { return true };
        if cancel.is_cancelled() || !safe(rel) || sha.len() != 64 {
            return true;
        }
        let e = Entry { path: rel.clone(), size: *size, sha256: sha.clone() };
        p.current = rel.clone();
        cb(&p);
        let ok = fetch_one(&agent, &base, &e, &staging, &|| cancel.is_cancelled(), &|_| {}).is_ok() && move_file(&staging.join(rel), &dir.join(rel)).is_ok();
        p.done_files += 1;
        p.done_bytes += size;
        cb(&p);
        if ok {
            fixed.push(rel.clone());
        }
        !ok
    });
    let _ = fs::remove_dir_all(dir.join(STAGING));
    Ok(fixed)
}

/// What Undo needs.
#[derive(Serialize, Deserialize, Default)]
struct Journal {
    from_version: String,
    from_seq: u64,
    to_version: String,
    to_seq: u64,
    /// Files moved into the undo folder (as named on disk).
    replaced: Vec<String>,
    /// Files that weren't there before.
    added: Vec<String>,
}

fn journal(dir: &Path) -> Option<Journal> {
    serde_json::from_slice(&fs::read(dir.join(UNDO).join(JOURNAL)).ok()?).ok()
}

fn move_file(from: &Path, to: &Path) -> Result<()> {
    if let Some(p) = to.parent() {
        fs::create_dir_all(p)?;
    }
    fs::rename(from, to).with_context(|| format!("can't move {} to {}", from.display(), to.display()))
}

/// Put the downloaded files in place; the replaced ones go to the undo folder.
fn apply(dir: &Path, p: &Plan, sums: Option<&Path>) -> Result<()> {
    let undo = dir.join(UNDO);
    let staging = dir.join(STAGING);
    if undo.exists() {
        fs::remove_dir_all(&undo).context("can't clear the last update's undo")?;
    }
    fs::create_dir_all(&undo)?;
    let mut j = Journal { from_version: p.old.version.clone(), from_seq: p.old.seq, to_version: p.new.version.clone(), to_seq: p.new.seq, ..Default::default() };
    let mut moves: Vec<(String, Option<&Entry>)> = vec![]; // (file on disk, what replaces it)
    for e in &p.fetch {
        moves.push((on_disk(dir, &e.path), Some(e)));
    }
    for rel in &p.remove {
        moves.push((rel.clone(), None));
    }
    for rel in [INSTALLED, INSTALLED_SIG] {
        let rel = on_disk(dir, rel);
        if dir.join(&rel).is_file() {
            j.replaced.push(rel);
        } else {
            j.added.push(rel);
        }
    }
    for (rel, _) in &moves {
        if dir.join(rel).is_file() {
            j.replaced.push(rel.clone());
        } else {
            j.added.push(rel.clone());
        }
    }
    if let Some(s) = sums.filter(|s| s.is_file()) {
        fs::copy(s, undo.join(CHECKSUMS))?;
    }
    // the journal first: whatever happens next, Undo knows what to put back
    fs::write(undo.join(JOURNAL), serde_json::to_vec_pretty(&j)?)?;
    let mut new_sums = sums.and_then(crate::integrity::read);
    for (rel, new) in &moves {
        let at = dir.join(rel);
        if at.is_file() {
            move_file(&at, &undo.join(rel))?;
        }
        if let Some(m) = new_sums.as_mut() {
            m.remove(rel);
        }
        if let Some(e) = new {
            move_file(&staging.join(&e.path), &at)?;
            if let Some(m) = new_sums.as_mut() {
                m.insert(rel.clone(), (e.size, e.sha256.to_lowercase()));
            }
        }
    }
    let rec = on_disk(dir, INSTALLED);
    let sig = on_disk(dir, INSTALLED_SIG);
    for (rel, body) in [(&rec, &p.list_bytes), (&sig, &p.sig)] {
        let at = dir.join(rel);
        if at.is_file() {
            move_file(&at, &undo.join(rel))?;
        }
        if let Some(parent) = at.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&at, body)?;
        if let Some(m) = new_sums.as_mut() {
            m.insert(rel.clone(), (body.len() as u64, hex(&Sha256::digest(body))));
        }
    }
    if let (Some(s), Some(m)) = (sums, new_sums) {
        crate::integrity::write(s, &m)?;
    }
    Ok(())
}

/// The newest version from the game's update server, on the shelf copy. `auto`: asked by a
/// check, not by someone: a version that was undone isn't put on again.
pub fn update(cfg: &Config, g: &Game, auto: bool, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    update_dir(&g.shelf_path(cfg), Some(&crate::integrity::manifest_path(cfg, g)), &g.name, auto, cancel, status, cb)
}

/// `sums`: Steam-Fan's checksums of the game, kept up to date (and put back by Undo).
pub fn update_dir(dir: &Path, sums: Option<&Path>, name: &str, auto: bool, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let _busy = Busy::take(dir)?;
    status("asking the game's update server");
    let p = match plan(dir)? {
        Ok(p) => p,
        Err(n) => return Ok(n.text()),
    };
    if auto && hold(dir).is_some_and(|h| h >= p.new.seq) {
        return Ok(format!("{} was undone: it's only put on again when you press Update", p.new.version));
    }
    let news = p.news();
    if !p.fetch.is_empty() {
        status(&format!("downloading {} to {}: {} files", name, p.new.version, p.fetch.len()));
        download_all(&p.base, &p.fetch, &dir.join(STAGING), cancel, cb)?;
    }
    if cancel.is_cancelled() {
        bail!("stopped: nothing changed");
    }
    status("putting the new files in place");
    if let Err(e) = apply(dir, &p, sums) {
        return Err(e.context(format!("the update stopped halfway: Undo puts {} back", p.old.version)));
    }
    let _ = fs::remove_dir_all(dir.join(STAGING));
    let _ = fs::remove_file(dir.join(HOLD));
    let mut msg = format!("Updated {name} from {} to {}: {} files ({})", p.old.version, p.new.version, news.files, crate::transfer::human(news.bytes));
    if news.removed > 0 {
        msg.push_str(&format!(", {} removed", news.removed));
    }
    if news.kept > 0 {
        msg.push_str(&format!("; {} changed saves kept", news.kept));
    }
    msg.push_str(&format!(". Undo puts {} back.", p.old.version));
    Ok(msg)
}

/// Put back the version from before the last update.
pub fn undo(cfg: &Config, g: &Game) -> Result<String> {
    undo_dir(&g.shelf_path(cfg), Some(&crate::integrity::manifest_path(cfg, g)))
}

pub fn undo_dir(dir: &Path, sums: Option<&Path>) -> Result<String> {
    let _busy = Busy::take(dir)?;
    let undo = dir.join(UNDO);
    let j = journal(dir).context("there's no update to undo")?;
    for rel in &j.added {
        let at = dir.join(rel);
        if at.is_file() && !undo.join(rel).exists() {
            fs::remove_file(&at)?;
        }
    }
    let mut back = 0;
    for rel in &j.replaced {
        let from = undo.join(rel);
        if from.is_file() {
            let to = dir.join(rel);
            if to.is_file() {
                fs::remove_file(&to)?;
            }
            move_file(&from, &to)?;
            back += 1;
        }
    }
    if let Some(s) = sums {
        if undo.join(CHECKSUMS).is_file() {
            fs::copy(undo.join(CHECKSUMS), s)?;
        }
    }
    fs::remove_dir_all(&undo)?;
    fs::write(dir.join(HOLD), j.to_seq.to_string())?;
    Ok(format!("Back to {}: {back} files put back, {} removed. {} is only put on again when you press Update.", j.from_version, j.added.len(), j.to_version))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(b: &[u8]) -> String {
        hex(&Sha256::digest(b))
    }

    #[test]
    fn paths_from_the_list_stay_inside() {
        assert!(safe("chars/Goku/goku.def"));
        assert!(safe("BJUS.exe"));
        for bad in ["../x", "/etc/passwd", "a/../../b", "C:/x", "a\\b", ".steam-fan-undo/x", "updater/installed.json", "UPDATER/INSTALLED.JSON.sig", ""] {
            assert!(!safe(bad), "{bad}");
        }
    }

    #[test]
    fn saves_and_protected_files() {
        let l = List {
            game: String::new(),
            version: "1".into(),
            seq: 1,
            date: String::new(),
            notes: String::new(),
            protect: vec!["data/mine.cfg".into(), "keep/".into()],
            save_ship: vec!["save/mods/MenuProto/data/".into(), "save/mods/MenuProto.json".into()],
            files: vec![],
        };
        assert!(l.save("save/config.json"));
        assert!(l.save("Save/stats.json"));
        assert!(!l.save("save/mods/menuproto/data/x.json"), "shipped with the game");
        assert!(!l.save("save/mods/MenuProto.json"));
        assert!(!l.save("chars/x.def"));
        assert!(l.protected("save/mods/online.json"));
        assert!(l.protected("data/mine.cfg"));
        assert!(l.protected("keep/a/b"));
        assert!(!l.protected("data/other.cfg"));
    }

    #[test]
    fn names_as_they_are_on_disk() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("chars/Goku")).unwrap();
        fs::write(t.path().join("chars/Goku/goku.def"), b"x").unwrap();
        assert_eq!(on_disk(t.path(), "Chars/goku/Goku.def"), "chars/Goku/goku.def");
        assert_eq!(on_disk(t.path(), "Chars/Vegeta/v.def"), "chars/Vegeta/v.def");
        assert_eq!(on_disk(t.path(), "new/file.txt"), "new/file.txt");
    }

    #[test]
    fn signatures() {
        // the key and a signed list from BEYOND JUMP ULTIMATE STARS would be too big here:
        // a key made for the test, signing the same way (ed25519 over the file, hex)
        use ed25519_dalek::{Signer, SigningKey};
        let k = SigningKey::from_bytes(&[7u8; 32]);
        let body = br#"{"version":"1.0.1","seq":2,"files":[]}"#;
        let sig = hex(&k.sign(body).to_bytes());
        let key = hex(k.verifying_key().as_bytes());
        assert!(signed(&key, body, sig.as_bytes()).is_ok());
        assert!(signed(&key, b"something else", sig.as_bytes()).is_err());
        assert!(signed(&key, body, b"nonsense").is_err());
        assert!(signed("12", body, sig.as_bytes()).is_err());
    }

    /// A small update server on this computer: latest.json, the signed list, the files.
    fn serve(files: HashMap<String, Vec<u8>>) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let files = files.clone();
                std::thread::spawn(move || {
                    let mut s = s;
                    let mut req = vec![0u8; 4096];
                    let n = s.read(&mut req).unwrap_or(0);
                    let line = String::from_utf8_lossy(&req[..n]).lines().next().unwrap_or("").to_string();
                    let path = line.split_whitespace().nth(1).unwrap_or("/").trim_start_matches('/').split('?').next().unwrap().to_string();
                    let (code, body) = match files.get(&path) {
                        Some(b) => ("200 OK", b.clone()),
                        None => ("404 Not Found", vec![]),
                    };
                    let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = s.write_all(&body);
                });
            }
        });
        format!("http://{addr}/")
    }

    #[test]
    fn update_then_undo() {
        use ed25519_dalek::{Signer, SigningKey};
        let k = SigningKey::from_bytes(&[9u8; 32]);
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("Game");
        let w = |rel: &str, b: &[u8]| {
            let p = game.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b).unwrap();
        };
        // version 1 as it was added: a program, a character, an old file, saves
        w("Game.exe", b"program 1");
        w("chars/Goku/goku.def", b"goku 1");
        w("old.txt", b"gone in 2");
        w("save/config.json", b"player's own settings"); // changed by the player
        w("save/stats.json", b"stats 1"); // as the game came
        w("save/mods/online.json", b"player's online name");
        let entry = |p: &str, b: &[u8]| Entry { path: p.into(), size: b.len() as u64, sha256: sha(b) };
        let list = |v: &str, seq: u64, files: Vec<Entry>| {
            serde_json::to_vec(&serde_json::json!({"format": 1, "game": "G", "version": v, "seq": seq, "date": "2026-12-17 15:08 UTC", "notes": "new things", "protect": [], "saveShip": [], "files": files})).unwrap()
        };
        let v1 = list(
            "1.0.1",
            1,
            vec![
                entry("Game.exe", b"program 1"),
                entry("chars/Goku/goku.def", b"goku 1"),
                entry("old.txt", b"gone in 2"),
                entry("save/config.json", b"settings 1"),
                entry("save/stats.json", b"stats 1"),
                entry("save/mods/online.json", b"online 1"),
            ],
        );
        w("updater/installed.json", &v1);
        w("updater/installed.json.sig", hex(&k.sign(&v1).to_bytes()).as_bytes());
        // version 2: a new program and character file (named in other letter cases), a new
        // stage; old.txt is gone; every save is new too
        let v2 = list(
            "1.0.2",
            2,
            vec![
                entry("game.exe", b"program 2"),
                entry("Chars/Goku/goku.def", b"goku 2"),
                entry("stages/new.def", b"stage"),
                entry("save/config.json", b"settings 2"),
                entry("save/stats.json", b"stats 2"),
                entry("save/mods/online.json", b"online 2"),
            ],
        );
        let mut files = HashMap::new();
        for (b, _) in [(b"program 2".to_vec(), ()), (b"goku 2".to_vec(), ()), (b"stage".to_vec(), ()), (b"settings 2".to_vec(), ()), (b"stats 2".to_vec(), ()), (b"online 2".to_vec(), ())] {
            let h = sha(&b);
            files.insert(format!("objects/{}/{h}", &h[..2]), b);
        }
        files.insert("m/2.json".into(), v2.clone());
        files.insert("m/2.json.sig".into(), hex(&k.sign(&v2).to_bytes()).into_bytes());
        files.insert(
            "latest.json".into(),
            serde_json::to_vec(&serde_json::json!({"format": 1, "game": "G", "version": "1.0.2", "seq": 2, "manifest": "m/2.json", "sig": "m/2.json.sig", "sha256": sha(&v2), "size": v2.len()})).unwrap(),
        );
        let url = serve(files.clone());
        w("updater.json", serde_json::json!({"game": "G", "url": url, "publicKey": hex(k.verifying_key().as_bytes())}).to_string().as_bytes());
        let sums = t.path().join("checksums.sha256");
        let before = crate::integrity::hash_tree(&game, &Cancel::default(), &mut |_| {}).unwrap();
        crate::integrity::write(&sums, &before).unwrap();

        let h = here(&game).unwrap();
        assert_eq!((h.version.as_str(), h.seq, h.undo_to.clone()), ("1.0.1", 1, None));
        let quick = check(&game, false).unwrap();
        assert!(quick.newer() && quick.quick && quick.latest == "1.0.2", "{quick:?}");
        let n = check(&game, true).unwrap();
        // program, character, stage, the save as the game came; not the player's own
        assert_eq!((n.files, n.removed, n.kept), (4, 1, 2), "{n:?}");
        assert!(n.text().contains("1.0.2 is out (2026-12-17) (the shelf has 1.0.1): 4 files"), "{}", n.text());

        let msg = update_dir(&game, Some(&sums), "Game", false, &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        assert!(msg.contains("from 1.0.1 to 1.0.2"), "{msg}");
        let read = |rel: &str| fs::read_to_string(game.join(rel)).ok();
        assert_eq!(read("Game.exe").as_deref(), Some("program 2"), "replaced under its name on disk");
        assert!(!game.join("game.exe").exists() || game.join("Game.exe") == game.join("game.exe"));
        assert_eq!(read("chars/Goku/goku.def").as_deref(), Some("goku 2"));
        assert!(!game.join("Chars").exists(), "no second folder in other letters");
        assert_eq!(read("stages/new.def").as_deref(), Some("stage"));
        assert_eq!(read("old.txt"), None);
        assert_eq!(read("save/config.json").as_deref(), Some("player's own settings"));
        assert_eq!(read("save/stats.json").as_deref(), Some("stats 2"));
        assert_eq!(read("save/mods/online.json").as_deref(), Some("player's online name"));
        assert_eq!(fs::read(game.join(INSTALLED)).unwrap(), v2, "the game's own record says 1.0.2");
        assert!(!game.join(STAGING).exists());
        let h = here(&game).unwrap();
        assert_eq!((h.version.as_str(), h.undo_to.as_deref(), h.held), ("1.0.2", Some("1.0.1"), false));
        // Steam-Fan's checksums follow, and don't count its undo folder as the game's
        let now = crate::integrity::hash_tree(&game, &Cancel::default(), &mut |_| {}).unwrap();
        assert_eq!(crate::integrity::read(&sums).unwrap(), now);
        assert!(now.keys().all(|k| !k.starts_with(UNDO)));
        assert!(!check(&game, true).unwrap().newer());

        let msg = undo_dir(&game, Some(&sums)).unwrap();
        assert!(msg.starts_with("Back to 1.0.1"), "{msg}");
        assert_eq!(crate::integrity::hash_tree(&game, &Cancel::default(), &mut |_| {}).unwrap(), before, "exactly as before");
        assert_eq!(crate::integrity::read(&sums).unwrap(), before);
        let h = here(&game).unwrap();
        assert_eq!((h.version.as_str(), h.undo_to.clone(), h.held), ("1.0.1", None, true));
        // a check doesn't put the undone version on again; asking does
        let auto = update_dir(&game, Some(&sums), "Game", true, &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        assert!(auto.contains("undone"), "{auto}");
        assert_eq!(here(&game).unwrap().version, "1.0.1");
        update_dir(&game, Some(&sums), "Game", false, &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        assert_eq!(here(&game).unwrap().version, "1.0.2");
    }

    /// A real game's folder (SF_UPDATER_GAME): check, update, undo, against its real update server.
    #[test]
    #[ignore]
    fn a_real_game() {
        let Some(dir) = std::env::var_os("SF_UPDATER_GAME").map(PathBuf::from) else { return };
        let before = here(&dir).expect("the folder has updater.json");
        let n = check(&dir, true).unwrap();
        println!("check: {}", n.text());
        let t = std::time::Instant::now();
        let msg = update_dir(&dir, None, "the game", false, &Cancel::default(), &mut |s| println!("  {s}"), &mut |_| {}).unwrap();
        println!("update ({:.1}s): {msg}", t.elapsed().as_secs_f32());
        let after = here(&dir).unwrap();
        assert_eq!(after.seq, n.latest_seq);
        assert!(!check(&dir, true).unwrap().newer());
        let msg = undo_dir(&dir, None).unwrap();
        println!("undo: {msg}");
        let back = here(&dir).unwrap();
        assert_eq!((back.version, back.seq), (before.version, before.seq));
    }

    #[test]
    fn a_bad_list_changes_nothing() {
        use ed25519_dalek::{Signer, SigningKey};
        let k = SigningKey::from_bytes(&[3u8; 32]);
        let other = SigningKey::from_bytes(&[4u8; 32]);
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("Game");
        fs::create_dir_all(game.join("updater")).unwrap();
        fs::write(game.join("Game.exe"), b"program 1").unwrap();
        let v1 = serde_json::to_vec(&serde_json::json!({"version": "1", "seq": 1, "files": [{"path": "Game.exe", "size": 9, "sha256": sha(b"program 1")}]})).unwrap();
        fs::write(game.join(INSTALLED), &v1).unwrap();
        let v2 = serde_json::to_vec(&serde_json::json!({"version": "2", "seq": 2, "files": [{"path": "Game.exe", "size": 9, "sha256": sha(b"program 2")}]})).unwrap();
        let h = sha(b"program 2");
        let mut files = HashMap::new();
        files.insert(format!("objects/{}/{h}", &h[..2]), b"program 2".to_vec());
        files.insert("2.json".into(), v2.clone());
        // signed with another key
        files.insert("2.json.sig".into(), hex(&other.sign(&v2).to_bytes()).into_bytes());
        files.insert("latest.json".into(), serde_json::to_vec(&serde_json::json!({"version": "2", "seq": 2, "manifest": "2.json", "sig": "2.json.sig", "sha256": sha(&v2), "size": v2.len()})).unwrap());
        let url = serve(files);
        fs::write(game.join(CONFIG), serde_json::json!({"url": url, "publicKey": hex(k.verifying_key().as_bytes())}).to_string()).unwrap();
        let e = update_dir(&game, None, "Game", false, &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap_err();
        assert!(format!("{e:#}").contains("isn't signed with the game's key"), "{e:#}");
        assert_eq!(fs::read(game.join("Game.exe")).unwrap(), b"program 1");
        assert!(!game.join(UNDO).exists() && !game.join(STAGING).exists());
    }
}
