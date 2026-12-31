//! Adding a new game to the shelf from a downloaded zip (or 7z/rar) or a folder.
//!
//! 1. `inspect` looks inside without unpacking and guesses what it is.
//! 2. `unpack` unpacks into a temporary folder on this PC and drops the usual
//!    clutter: wrapper folders (also with a readme beside them; the readme comes along),
//!    `__MACOSX`, `Thumbs.db`. An archive inside the archive (a zip holding a rar) is
//!    unpacked too, when it holds the program.
//! 3. `place` copies the result onto the shelf where it belongs.

use crate::config::Config;
use crate::shelf::{self, Kind};
use crate::transfer::{self, Cancel, Progress};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::io::Read;
use std::process::Command;

#[derive(Debug, Clone, Serialize)]
pub struct Inspect {
    pub source: String,
    pub is_archive: bool,
    /// Suggested name: the archive or folder name, tidied.
    pub name: String,
    pub kind: Kind,
    /// Emulator system folder, when it looks like an emulator game.
    pub system: String,
    /// Programs or game files found inside (first few).
    pub found: Vec<String>,
    pub files: usize,
    pub size: u64,
    /// The game is in an archive inside this one (its name); it's unpacked too.
    pub inner: String,
}

const ARCHIVES: [&str; 9] = [".zip", ".7z", ".rar", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".tar.zst", ".tar.bz2"];

pub fn is_archive(p: &Path) -> bool {
    p.is_file() && p.file_name().is_some_and(|n| is_archive_name(&n.to_string_lossy()))
}

fn tidy_name(p: &Path) -> String {
    let mut n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let low = n.to_lowercase();
    if let Some(e) = ARCHIVES.iter().find(|e| low.ends_with(*e)) {
        n.truncate(n.len() - e.len());
    }
    n.replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// (path inside, size) of every file in an archive, without unpacking.
fn archive_entries(p: &Path) -> Result<Vec<(String, u64)>> {
    let low = p.to_string_lossy().to_lowercase();
    if low.ends_with(".zip") {
        let mut z = zip::ZipArchive::new(fs::File::open(p)?).context("not a readable zip file")?;
        let mut out = vec![];
        for i in 0..z.len() {
            let f = z.by_index_raw(i)?;
            if f.is_file() {
                out.push((f.name().to_string(), f.size()));
            }
        }
        return Ok(out);
    }
    // everything else through bsdtar (libarchive, on every Arch system) or 7z
    for (prog, args) in [("bsdtar", vec!["-tvf"]), ("7z", vec!["l", "-ba", "-slt"])] {
        let Ok(out) = Command::new(prog).args(&args).arg(p).output() else { continue };
        if !out.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        if prog == "bsdtar" {
            // -rw-r--r--  0 user group  12345 Jan  1  2020 path/inside
            return Ok(text
                .lines()
                .filter(|l| !l.starts_with('d'))
                .filter_map(|l| {
                    let f: Vec<&str> = l.split_whitespace().collect();
                    let size = f.get(4)?.parse().ok()?;
                    let name = f.get(8..)?.join(" ");
                    Some((name, size))
                })
                .collect());
        }
        let mut out = vec![];
        let (mut path, mut size, mut dir) = (String::new(), 0u64, false);
        for l in text.lines().chain(std::iter::once("")) {
            if let Some(v) = l.strip_prefix("Path = ") {
                path = v.to_string();
            } else if let Some(v) = l.strip_prefix("Size = ") {
                size = v.parse().unwrap_or(0);
            } else if let Some(v) = l.strip_prefix("Attributes = ") {
                dir = v.starts_with('D');
            } else if l.is_empty() && !path.is_empty() {
                if !dir {
                    out.push((std::mem::take(&mut path), size));
                }
                path.clear();
                dir = false;
            }
        }
        return Ok(out);
    }
    bail!("can't open this kind of archive: install libarchive (bsdtar) or 7zip")
}

fn folder_entries(p: &Path) -> Vec<(String, u64)> {
    walkdir::WalkDir::new(p)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            (e.path().strip_prefix(p).unwrap().to_string_lossy().into_owned(), len)
        })
        .collect()
}

/// What kind of game the files look like.
pub fn guess(cfg: &Config, names: &[String]) -> (Kind, String, Vec<String>) {
    let ext_of = |n: &str| Path::new(n).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    for emu in &cfg.emulators {
        let exts: Vec<String> = emu.extensions.iter().map(|e| e.to_lowercase()).collect();
        let hits: Vec<String> = names.iter().filter(|n| exts.contains(&ext_of(n))).take(5).cloned().collect();
        if !hits.is_empty() {
            return (Kind::Rom, emu.system.clone(), hits);
        }
    }
    let progs: Vec<String> = names
        .iter()
        .filter(|n| shelf::is_program(Path::new(n).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default().as_str()))
        .take(5)
        .cloned()
        .collect();
    (Kind::Fan, String::new(), progs)
}

/// A Linux program without a file ending right inside a download, by its name and size (what's
/// in it shows only once it's unpacked). None when it has a program with one there.
fn native_entry(entries: &[(String, u64)]) -> Option<String> {
    let files: Vec<(&str, u64)> = entries.iter().map(|(n, s)| (n.trim_start_matches("./"), *s)).filter(|(n, _)| !n.ends_with('/') && !n.contains("__MACOSX")).collect();
    // the folder everything is in
    let top = files.first()?.0.split_once('/').map(|(t, _)| format!("{t}/")).filter(|t| files.iter().all(|(n, _)| n.starts_with(t))).unwrap_or_default();
    let top: Vec<(&str, u64)> = files.iter().filter(|(n, _)| !n[top.len()..].contains('/')).copied().collect();
    let name = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
    if top.iter().any(|(n, _)| shelf::is_program(&name(n))) {
        return None;
    }
    // (a licence or a readme without an ending is a few kB)
    let mut big: Vec<(&str, u64)> = top.into_iter().filter(|(n, s)| shelf::no_ending(&name(n)) && *s > 500_000).collect();
    big.sort_by_key(|(n, s)| (shelf::is_helper(&name(n)), std::cmp::Reverse(*s)));
    big.first().map(|(n, _)| n.to_string())
}

pub fn inspect(cfg: &Config, source: &Path) -> Result<Inspect> {
    if !source.exists() {
        bail!("{} doesn't exist", source.display());
    }
    let archive = is_archive(source);
    let entries = if archive {
        archive_entries(source)?
    } else if source.is_dir() {
        folder_entries(source)
    } else {
        vec![(source.file_name().unwrap().to_string_lossy().into_owned(), fs::metadata(source)?.len())]
    };
    let names: Vec<String> = entries.iter().map(|(n, _)| n.clone()).filter(|n| !n.contains("__MACOSX")).collect();
    let (mut kind, mut system, mut found) = guess(cfg, &names);
    if let Some(p) = native_entry(&entries) {
        (kind, system, found) = (Kind::Fan, String::new(), vec![p]);
    }
    // nothing to play, but an archive inside: look into that one
    let mut inner = String::new();
    if kind == Kind::Fan && (crate::recomps::looks_like(&names) || tidy_name(source).to_lowercase().contains("recomp")) {
        kind = Kind::Recomp;
    }
    if archive && found.is_empty() {
        if let Some((name, size)) = entries.iter().find(|(n, _)| is_archive_name(n) && !n.contains("__MACOSX")) {
            inner = name.clone();
            if *size <= PEEK_LIMIT {
                if let Ok(names) = peek_inner(source, name) {
                    (kind, system, found) = guess(cfg, &names);
                    found = found.into_iter().map(|f| format!("{inner} → {f}")).collect();
                }
            }
        }
    }
    Ok(Inspect {
        source: source.to_string_lossy().into_owned(),
        is_archive: archive,
        name: tidy_name(source),
        kind,
        system,
        found,
        files: names.len(),
        size: entries.iter().map(|(_, s)| s).sum(),
        inner,
    })
}

/// An inner archive bigger than this isn't looked into before adding (it'd take a while);
/// it's still unpacked when the game is added.
const PEEK_LIMIT: u64 = 1 << 30;

pub(crate) fn is_archive_name(n: &str) -> bool {
    let n = n.to_lowercase();
    ARCHIVES.iter().any(|e| n.ends_with(e))
}

/// The files in an archive inside an archive: the inner one is taken out into a temporary
/// folder and listed.
fn peek_inner(outer: &Path, inner: &str) -> Result<Vec<String>> {
    let dir = temp_root().join(format!("peek-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let res = (|| {
        let file = extract_one(outer, inner, &dir)?;
        Ok(archive_entries(&file)?.into_iter().map(|(n, _)| n).collect())
    })();
    let _ = fs::remove_dir_all(&dir);
    res
}

/// Take one file out of an archive into `dir`. Returns where it is.
fn extract_one(archive: &Path, entry: &str, dir: &Path) -> Result<PathBuf> {
    let name = Path::new(entry).file_name().context("bad name in the archive")?;
    let out = dir.join(name);
    if archive.to_string_lossy().to_lowercase().ends_with(".zip") {
        let mut z = zip::ZipArchive::new(fs::File::open(archive)?)?;
        let mut f = z.by_name(entry)?;
        std::io::copy(&mut f, &mut fs::File::create(&out)?)?;
        return Ok(out);
    }
    let ok = Command::new("bsdtar").arg("-xf").arg(archive).arg("-C").arg(dir).arg(entry).status().map_or(false, |s| s.success())
        || Command::new("7z").arg("x").arg("-y").arg(format!("-o{}", dir.display())).arg(archive).arg(entry).status().map_or(false, |s| s.success());
    let at = dir.join(entry);
    if ok && at.is_file() {
        if at != out {
            fs::rename(&at, &out)?;
        }
        return Ok(out);
    }
    bail!("can't take {entry} out of the archive")
}

fn temp_root() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| crate::config::home().join(".cache")).join("steam-fan/import")
}

/// Remove everything unpacked that was left behind (a server that was stopped mid-way).
/// Only when nothing is being unpacked: it takes the folders of unpacks in progress too.
pub fn clean_temp() {
    clear_away(&temp_root());
}

/// `clean_temp` for the shelf's own folder of games arriving (see `unpack_on_shelf`).
pub fn clean_incoming(cfg: &Config) {
    clear_away(&cfg.shelf().join(INCOMING));
}

/// Moved aside at once, deleted in the background (it can be gigabytes); with what an earlier
/// cleaning didn't finish.
pub fn clear_away(dir: &Path) {
    let (Some(parent), Some(name)) = (dir.parent().map(Path::to_path_buf), dir.file_name().map(|n| n.to_string_lossy().into_owned())) else { return };
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let left = format!("{name}-left-");
    let _ = fs::rename(dir, parent.join(format!("{left}{nanos}")));
    std::thread::spawn(move || {
        for e in shelf::listing(&parent).unwrap_or_default() {
            if e.is_dir && e.name.starts_with(&left) {
                let _ = fs::remove_dir_all(parent.join(&e.name));
            }
        }
    });
}

/// Games being unpacked or received on the shelf itself, before they're moved into place.
pub(crate) const INCOMING: &str = ".steam-fan-incoming";

static ON_SHELF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Unpack added games on the shelf itself and move them into place: no copy afterwards.
/// For the server, whose shelf is its own disk (a PC's shelf is a network share: there the
/// unpacking is quicker on the PC's own disk).
pub fn unpack_on_shelf() {
    ON_SHELF.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn incoming(cfg: &Config) -> Option<PathBuf> {
    ON_SHELF.load(std::sync::atomic::Ordering::Relaxed).then(|| cfg.shelf().join(INCOMING))
}

/// How big an archive is unpacked, when its list of files says.
pub fn unpacked_size(source: &Path) -> Option<u64> {
    archive_entries(source).ok().map(|l| l.iter().map(|e| e.1).sum::<u64>()).filter(|n| *n > 0)
}

/// Is there room to unpack this archive on this computer's own disk?
pub fn room_to_unpack(source: &Path) -> bool {
    match (unpacked_size(source), transfer::free_space(&temp_root())) {
        (Some(need), Some(free)) => free > need + need / 50,
        _ => true,
    }
}

/// An archive unpacked into temporary folders of its own, removed when it's dropped:
/// two unpacks at once never take each other's files away.
#[derive(Debug)]
pub struct Unpacked {
    /// The folder holding the game.
    pub root: PathBuf,
    dirs: Vec<PathBuf>,
}

impl std::ops::Deref for Unpacked {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.root
    }
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        for d in &self.dirs {
            let _ = fs::remove_dir_all(d);
        }
    }
}

/// Unpack an archive into a fresh temporary folder (see `Unpacked`).
pub fn unpack(source: &Path) -> Result<Unpacked> {
    unpack_with(source, &Cancel::default(), &mut |_| {})
}

/// `unpack`, stopped (the unpacking program too) when `cancel` is pressed, saying how far it is.
pub fn unpack_with(source: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Unpacked> {
    unpack_in(&temp_root(), source, cancel, cb)
}

/// `unpack_with`, everything where it is in the archive: its outer folder stays, and archives in
/// it stay packed (a mod's own folder has its name).
pub(crate) fn unpack_whole(source: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Unpacked> {
    unpack_fresh(&temp_root(), source, cancel, cb)
}

/// `unpack_with`, into a new folder in `base`.
fn unpack_in(base: &Path, source: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Unpacked> {
    let mut u = unpack_fresh(base, source, cancel, cb)?;
    let dest = u.root.clone();
    let mut root = game_root(&dest);
    // an archive inside the archive, holding the program (a zip with a rar in it): unpacked
    // in its place, a few levels deep at most
    for level in 1..=3 {
        let Some(inner) = inner_game_archive(&root) else { break };
        // beside the outer folder, not in it: the outer one is removed afterwards
        let here = dest.with_file_name(format!("{}-inner{level}", dest.file_name().unwrap().to_string_lossy()));
        u.dirs.push(here.clone());
        let _ = fs::remove_dir_all(&here);
        fs::create_dir_all(&here)?;
        unpack_into(&inner, &here, unpacked_size(&inner).unwrap_or(0), cancel, cb)?;
        fs::remove_file(&inner)?;
        let found = game_root(&here);
        // what lay beside the inner archive (a readme) comes along
        for e in shelf::listing(&root).unwrap_or_default() {
            if e.is_file && !found.join(&e.name).exists() {
                let _ = fs::rename(root.join(&e.name), found.join(&e.name));
            }
        }
        let _ = fs::remove_dir_all(&root);
        root = found;
    }
    u.root = root;
    Ok(u)
}

/// An archive in a new folder in `base`, as it is.
fn unpack_fresh(base: &Path, source: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Unpacked> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.subsec_nanos();
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dest = base.join(format!("{}-{nanos}-{n}", std::process::id()));
    let total = unpacked_size(source).unwrap_or(0);
    if let Some(free) = transfer::free_space(&dest).filter(|f| total > 0 && *f < total + total / 50) {
        bail!(
            "not enough room to unpack {}: it's {} unpacked, and {} has {} free",
            source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            transfer::human(total),
            base.display(),
            transfer::human(free)
        );
    }
    // removed again if anything below fails
    let u = Unpacked { root: dest.clone(), dirs: vec![dest.clone()] };
    let _ = fs::remove_dir_all(&dest);
    fs::create_dir_all(&dest)?;
    unpack_into(source, &dest, total, cancel, cb)?;
    Ok(u)
}

/// An archive lying in an unpacked game that has no program of its own, when the
/// archive holds one.
fn inner_game_archive(root: &Path) -> Option<PathBuf> {
    let has_program = walkdir::WalkDir::new(root).max_depth(6).into_iter().flatten().any(|e| e.file_type().is_file() && shelf::is_program(&e.file_name().to_string_lossy()));
    if has_program {
        return None;
    }
    shelf::listing(root)
        .ok()?
        .into_iter()
        .filter(|e| e.is_file && is_archive_name(&e.name))
        .map(|e| root.join(e.name))
        .find(|p| archive_entries(p).map_or(false, |l| l.iter().any(|(n, _)| shelf::is_program(Path::new(n).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default().as_str()))))
}

/// How far an unpacking is: what has landed in its folder so far, against what the archive's
/// list of files says (the unpacking programs don't tell).
struct Watch<'a> {
    dir: &'a Path,
    total: u64,
    cb: &'a mut dyn FnMut(&Progress),
    last: std::time::Instant,
}

impl Watch<'_> {
    fn tick(&mut self) {
        if self.total == 0 || self.last.elapsed() < std::time::Duration::from_secs(2) {
            return;
        }
        self.last = std::time::Instant::now();
        let done: u64 = walkdir::WalkDir::new(self.dir).into_iter().flatten().filter(|e| e.file_type().is_file()).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum();
        (self.cb)(&Progress { done_bytes: done.min(self.total), total_bytes: self.total, current: "unpacking".into(), ..Default::default() });
    }
}

/// Run an unpacking program: did it work? (`None`: it isn't there.) Cancelling stops it.
fn run(cmd: &mut Command, cancel: &Cancel, w: &mut Watch) -> Result<Option<bool>> {
    let Ok(mut child) = cmd.spawn() else { return Ok(None) };
    loop {
        if let Some(s) = child.try_wait()? {
            return Ok(Some(s.success()));
        }
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            bail!("cancelled");
        }
        w.tick();
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

fn unpack_into(source: &Path, dest: &Path, total: u64, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    let mut w = Watch { dir: dest, total, cb, last: std::time::Instant::now() };
    let low = source.to_string_lossy().to_lowercase();
    if low.ends_with(".zip") {
        std::thread::scope(|sc| {
            let job = sc.spawn(|| -> Result<()> {
                let mut z = zip::ZipArchive::new(fs::File::open(source)?)?;
                z.extract(dest).context("cannot unpack the zip file")?;
                keep_zip_dates(&mut z, dest);
                Ok(())
            });
            while !job.is_finished() {
                w.tick();
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            job.join().map_err(|_| anyhow::anyhow!("unpacking the zip file crashed"))?
        })?;
        if cancel.is_cancelled() {
            bail!("cancelled");
        }
    } else {
        // the next program when one isn't there or can't read it; a cancel stops here
        let mut found = false;
        let mut tries: [Box<dyn Fn() -> Command>; 3] = [
            Box::new(|| {
                let mut c = Command::new("bsdtar");
                c.arg("-xf").arg(source).arg("-C").arg(dest);
                c
            }),
            Box::new(|| {
                let mut c = Command::new("7z");
                c.arg("x").arg("-y").arg(format!("-o{}", dest.display())).arg(source);
                c
            }),
            Box::new(|| {
                let mut c = Command::new("unrar");
                c.arg("x").arg("-o+").arg(source).arg(format!("{}/", dest.display()));
                c
            }),
        ];
        // a 7z file: 7-Zip first, it unpacks on several cores (bsdtar on one: 2.7× slower here)
        if low.ends_with(".7z") {
            tries.swap(0, 1);
        }
        let mut ok = false;
        for t in tries {
            match run(&mut t(), cancel, &mut w)? {
                Some(true) => {
                    ok = true;
                    break;
                }
                Some(false) => found = true,
                None => {}
            }
        }
        if !ok {
            if found {
                bail!("the archive couldn't be unpacked: it may be damaged or need a password, or the disk is full");
            }
            bail!("can't unpack this archive: install libarchive (bsdtar) or 7zip");
        }
    }
    let _ = fs::remove_dir_all(dest.join("__MACOSX"));
    Ok(())
}

/// Files keep the dates stored in the zip (bsdtar and 7z do this themselves): a version's
/// program date tells which version is newest.
fn keep_zip_dates(z: &mut zip::ZipArchive<fs::File>, dest: &Path) {
    for i in 0..z.len() {
        let Ok(f) = z.by_index_raw(i) else { continue };
        if f.is_dir() {
            continue;
        }
        let (Some(rel), Some(d)) = (f.enclosed_name(), f.last_modified()) else { continue };
        let Some(t) = zip_time(d.year(), d.month(), d.day(), d.hour(), d.minute(), d.second()) else { continue };
        if let Ok(file) = fs::File::options().write(true).open(dest.join(rel)) {
            let _ = file.set_modified(t);
        }
    }
}

/// A zip date (no time zone; taken as UTC) as a point in time.
fn zip_time(y: u16, mo: u8, d: u8, h: u8, mi: u8, s: u8) -> Option<std::time::SystemTime> {
    if !(1980..2200).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    // days since 1970-01-01 (Howard Hinnant's days_from_civil)
    let (y, m) = (y as i64 - if mo <= 2 { 1 } else { 0 }, mo as i64);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let secs = days * 86400 + h as i64 * 3600 + mi as i64 * 60 + s as i64;
    Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs.max(0) as u64))
}

/// Files beside a wrapper folder that don't make it a game: a readme comes along into
/// the game's folder; Windows' clutter is dropped.
fn beside_wrapper(name: &str) -> Option<bool> {
    let low = name.to_lowercase();
    if ["thumbs.db", "desktop.ini", ".ds_store"].contains(&low.as_str()) {
        return Some(false);
    }
    let ext = Path::new(&low).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let doc = ["txt", "md", "nfo", "url", "pdf", "rtf", "htm", "html", "lnk", "webloc"].contains(&ext.as_str()) || low.starts_with("readme") || low.starts_with("read me");
    doc.then_some(true)
}

/// If a folder holds nothing but one folder (and maybe a readme), the game is in that one.
fn game_root(dir: &Path) -> PathBuf {
    let mut cur = dir.to_path_buf();
    loop {
        let items: Vec<_> = shelf::listing(&cur).unwrap_or_default();
        // dot files (.DS_Store) aren't listed; Thumbs.db is
        let dirs: Vec<_> = items.iter().filter(|e| e.is_dir && e.name != "__MACOSX").collect();
        let rest: Vec<_> = items.iter().filter(|e| !e.is_dir).collect();
        if dirs.len() != 1 || !rest.iter().all(|e| beside_wrapper(&e.name).is_some()) {
            return cur;
        }
        let inner = cur.join(&dirs[0].name);
        for e in rest {
            let p = cur.join(&e.name);
            match beside_wrapper(&e.name) {
                Some(true) if !inner.join(&e.name).exists() => {
                    let _ = fs::rename(&p, inner.join(&e.name));
                }
                _ => {
                    let _ = fs::remove_file(&p);
                }
            }
        }
        cur = inner;
    }
}

/// A folder about to hold versions must not be a game itself (programs right inside).
pub fn check_version_parent(parent: &Path, except: Option<&Path>) -> Result<()> {
    if except == Some(parent) {
        return Ok(()); // the game being turned into one of its versions
    }
    if let Ok(items) = shelf::listing(parent) {
        if !shelf::holds_versions(&items) && shelf::top_program(parent, &items) {
            bail!(
                "{} is already a single game. Open it and use Move / Rename to give it a version first, then add this one beside it.",
                parent.display()
            );
        }
    }
    Ok(())
}

/// Where a new game would go on the shelf. With a version: `<group>/<name>/<version>`.
pub fn destination(cfg: &Config, kind: Kind, group: &str, name: &str, version: &str) -> Result<PathBuf> {
    let clean = |s: &str| shelf::safe_name(&s.replace('/', "-"));
    // the group may have a subgroup: "Sonic The Hedgehog/Classic"
    let group = group.split('/').map(shelf::safe_name).filter(|p| !p.is_empty() && p != "." && p != "..").collect::<Vec<_>>().join("/");
    let (name, version) = (clean(name), clean(version));
    if group.is_empty() || name.is_empty() {
        bail!("give the game a name and a group");
    }
    Ok(match kind {
        _ if kind.is_program() && !version.is_empty() => cfg.shelf().join(kind.folder()).join(group).join(name).join(version),
        Kind::Fan | Kind::NonSteam | Kind::Recomp => cfg.shelf().join(kind.folder()).join(group).join(name),
        // the system, and maybe a folder in it: SWITCH/Mario
        Kind::Rom => {
            let (system, sub) = group.split_once('/').unwrap_or((group.as_str(), ""));
            shelf::rom_games_root(&cfg.shelf().join("roms").join(system), cfg.emulator(system)).join(sub).join(name)
        }
        Kind::Steam => bail!("Steam games are archived by the NAS"),
    })
}

/// A game being put on the shelf: no second add to the same folder until it's done. An add
/// that doesn't get there takes back the versions mark it put on a new game's folder (the
/// mark alone made the next add of that game look like one already on the shelf).
struct Adding {
    dst: PathBuf,
    /// The game's folder this add marked as kept in versions (it was new, or held only that mark).
    marked: Option<PathBuf>,
}

static ADDING: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

impl Adding {
    fn start(dst: &Path) -> Result<Adding> {
        let mut busy = ADDING.lock().unwrap_or_else(|e| e.into_inner());
        if busy.iter().any(|d| d == dst) {
            bail!("{} is being added already: wait for that to finish (or cancel it)", dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        }
        busy.push(dst.to_path_buf());
        Ok(Adding { dst: dst.to_path_buf(), marked: None })
    }
}

/// Holds nothing but the versions mark (or nothing at all).
fn only_marked(dir: &Path) -> bool {
    shelf::listing(dir).map_or(true, |l| l.iter().all(|e| e.name == shelf::VERSIONS_MARKER))
}

impl Drop for Adding {
    fn drop(&mut self) {
        ADDING.lock().unwrap_or_else(|e| e.into_inner()).retain(|d| *d != self.dst);
        if let Some(game) = &self.marked {
            if !self.dst.exists() && game.exists() && only_marked(game) {
                let _ = fs::remove_file(game.join(shelf::VERSIONS_MARKER));
                let _ = fs::remove_dir(game);
            }
        }
    }
}

/// Put a game on the shelf: unpack if needed, then copy. Returns where it went, and
/// the checksums of what was copied (taken from the unpacked files on this PC).
pub fn place(
    cfg: &Config,
    source: &Path,
    kind: Kind,
    group: &str,
    name: &str,
    version: &str,
    cancel: &Cancel,
    status: &mut dyn FnMut(&str),
    cb: &mut dyn FnMut(&Progress),
) -> Result<(PathBuf, crate::integrity::Manifest)> {
    let (dst, _adding) = prepare(cfg, kind, group, name, version)?;
    let m = place_at(cfg, source, &dst, cancel, status, cb)?;
    Ok((dst, m))
}

/// Where a new game goes, checked, with its folders ready; held for it until it's there.
fn prepare(cfg: &Config, kind: Kind, group: &str, name: &str, version: &str) -> Result<(PathBuf, Adding)> {
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let dst = destination(cfg, kind, group, name, version)?;
    let versioned = kind != Kind::Rom && !version.trim().is_empty();
    if versioned {
        check_version_parent(dst.parent().unwrap(), None)?;
    }
    // the same game added twice at once (dropped again while the first is still unpacking)
    let mut adding = Adding::start(&dst)?;
    if dst.exists() && !only_marked(&dst) {
        bail!("{} is already on the shelf; pick another name", dst.display());
    }
    // only a versions mark there (left by an add that didn't get through): it goes, or this
    // game's own folders would look like its versions
    if !versioned {
        let _ = fs::remove_file(dst.join(shelf::VERSIONS_MARKER));
    }
    if kind != Kind::Rom {
        // into a new folder inside a folder: made as a folder of games
        let group_dir = if versioned { dst.parent().and_then(Path::parent) } else { dst.parent() };
        if let Some(d) = group_dir {
            crate::folders::ready(cfg, kind, d)?;
        }
    } else {
        // a folder in the system (SWITCH/Mario), named as `destination` names it
        let parts: Vec<String> = group.split('/').map(shelf::safe_name).filter(|p| !p.is_empty() && p != "." && p != "..").collect();
        if parts.len() > 1 {
            crate::folders::ready_rom(cfg, &parts[0], &parts[1..].join("/"))?;
        }
    }
    if versioned {
        let game = dst.parent().unwrap();
        let new = only_marked(game);
        fs::create_dir_all(game)?;
        fs::write(game.join(shelf::VERSIONS_MARKER), "")?;
        if new {
            adding.marked = Some(game.to_path_buf());
        }
    }
    Ok((dst, adding))
}

/// A game sent file by file (unpacked on a PC): written into the shelf's incoming folder as it
/// arrives (`receive`), then moved into its place (`settle`). Gone again if it doesn't get there.
pub struct Arriving {
    dst: PathBuf,
    dir: PathBuf,
    _adding: Adding,
    settled: bool,
}

/// Get ready for a game that will be sent file by file (see `Arriving`).
pub fn arriving(cfg: &Config, kind: Kind, group: &str, name: &str, version: &str) -> Result<Arriving> {
    let (dst, adding) = prepare(cfg, kind, group, name, version)?;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = cfg.shelf().join(INCOMING).join(format!("{}-{}-{n}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(Arriving { dst, dir, _adding: adding, settled: false })
}

impl Arriving {
    /// Write the files as they come in; their checksums.
    pub fn receive(&self, r: &mut dyn Read, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<crate::integrity::Manifest> {
        crate::folder_stream::receive(r, &self.dir, cancel, cb)
    }

    /// Into its place on the shelf. Returns where that is.
    pub fn settle(mut self, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
        if move_into_place(&self.dir, &self.dst).is_err() {
            transfer::copy_tree(&self.dir, &self.dst, &|_| false, cancel, cb)?;
        }
        self.settled = true;
        Ok(self.dst.clone())
    }
}

impl Drop for Arriving {
    fn drop(&mut self) {
        if !self.settled || self.dir.exists() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

/// Move a folder to `dst` (missing, or an empty folder) on the same disk: a rename, nothing copied.
fn move_into_place(from: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst.parent().context("no folder")?)?;
    if dst.is_dir() {
        fs::remove_dir(dst)?;
    }
    fs::rename(from, dst)?;
    Ok(())
}

/// Unpack (if needed) and copy `source` into the folder `dst`, with checksums of what was copied.
/// On the server the unpacking happens on the shelf and the game is moved into place instead.
pub fn place_at(
    cfg: &Config,
    source: &Path,
    dst: &Path,
    cancel: &Cancel,
    status: &mut dyn FnMut(&str),
    cb: &mut dyn FnMut(&Progress),
) -> Result<crate::integrity::Manifest> {
    place_with(source, dst, incoming(cfg), cancel, status, cb)
}

/// `place_at`, unpacking in `on_shelf` (a folder on the shelf's disk) when it's given.
fn place_with(
    source: &Path,
    dst: &Path,
    on_shelf: Option<PathBuf>,
    cancel: &Cancel,
    status: &mut dyn FnMut(&str),
    cb: &mut dyn FnMut(&Progress),
) -> Result<crate::integrity::Manifest> {
    // an archive's unpacked folder goes when this is done (`Unpacked`), not anyone else's
    let unpacked = if is_archive(source) {
        status("unpacking");
        Some(match &on_shelf {
            Some(base) => unpack_in(base, source, cancel, cb)?,
            None => unpack_with(source, cancel, cb)?,
        })
    } else {
        None
    };
    let root = unpacked.as_ref().map_or_else(|| source.to_path_buf(), |u| u.root.clone());
    let res = (|| {
        status("checksums");
        let mut m = crate::integrity::hash_tree(&root, cancel, cb)?;
        // a recomp that was played: not its logs, nor what's only good on this PC
        let stays = crate::recomps::stays_here(&root);
        m.retain(|rel, _| !stays(Path::new(rel)));
        // unpacked on the shelf already: moved into place, not copied
        if unpacked.is_some() && on_shelf.is_some() && root.is_dir() {
            status("putting it on the shelf");
            if move_into_place(&root, dst).is_ok() {
                return Ok(m);
            }
        }
        status("copying to the shelf");
        fs::create_dir_all(dst)?;
        transfer::copy_tree(&root, dst, &stays, cancel, cb)?;
        Ok(m)
    })();
    drop(unpacked);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn zip_import() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_CACHE_HOME", t.path().join("cache"));
        let shelf = t.path().join("shelf");
        fs::create_dir_all(shelf.join("fangames")).unwrap();
        fs::write(shelf.join("fangames/.keep"), "").unwrap();
        let cfg = Config { shelf: shelf.to_string_lossy().into(), ..Default::default() };
        // zip with an extra folder level and mac clutter
        let zp = t.path().join("Sonic_Robo_Blast_2.zip");
        let mut z = zip::ZipWriter::new(fs::File::create(&zp).unwrap());
        let o: zip::write::SimpleFileOptions = Default::default();
        z.start_file("SRB2/srb2win.exe", o).unwrap();
        z.write_all(b"MZ").unwrap();
        z.start_file("SRB2/data/main.pk3", o).unwrap();
        z.write_all(b"data").unwrap();
        z.start_file("__MACOSX/._x", o).unwrap();
        z.finish().unwrap();
        let i = inspect(&cfg, &zp).unwrap();
        assert_eq!(i.name, "Sonic Robo Blast 2");
        assert_eq!(i.kind, Kind::Fan);
        assert_eq!(i.found, ["SRB2/srb2win.exe"]);
        let (dst, m) = place(&cfg, &zp, Kind::Fan, "Sonic The Hedgehog", &i.name, "", &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        assert_eq!(m.len(), 2);
        assert!(dst.join("srb2win.exe").exists());
        assert!(dst.join("data/main.pk3").exists());
        assert!(!dst.join("__MACOSX").exists());

        // a second version beside the first is refused until the first has a version itself
        assert!(place(&cfg, &zp, Kind::Fan, "Sonic The Hedgehog", &i.name, "v2", &Cancel::default(), &mut |_| {}, &mut |_| {}).is_err());
        let (v, _) = place(&cfg, &zp, Kind::Fan, "Sonic The Hedgehog", "Sonic of the Ring", "V 0.6", &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        assert!(v.ends_with("Sonic of the Ring/V 0.6") && v.join("srb2win.exe").exists());
        assert!(v.parent().unwrap().join(shelf::VERSIONS_MARKER).exists());

        // a ROM is recognised by its type
        let (k, sys, _) = guess(&cfg, &["Galaxy/game.iso".to_string()]);
        assert_eq!((k, sys.as_str()), (Kind::Rom, "wii"));
    }

    fn zip_of(path: &Path, files: &[(&str, &[u8])]) {
        let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let o: zip::write::SimpleFileOptions = Default::default();
        for (n, b) in files {
            z.start_file(*n, o).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn wrappers_with_a_readme_and_archives_inside() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_CACHE_HOME", t.path().join("cache"));
        let cfg = Config::default();
        // Game/Game v2/game.exe with a readme and Thumbs.db beside the inner folder
        let a = t.path().join("a.zip");
        zip_of(&a, &[("Game/Game v2/game.exe", b"MZ"), ("Game/Game v2/data.win", b"d"), ("Game/README.txt", b"r"), ("Game/Thumbs.db", b"x")]);
        let root = unpack(&a).unwrap();
        assert!(root.ends_with("Game v2"), "{root:?}");
        assert!(root.join("game.exe").exists() && root.join("README.txt").exists() && !root.join("Thumbs.db").exists());
        // a folder that is the game (a program beside the folder) stays as it is
        let b = t.path().join("b.zip");
        zip_of(&b, &[("Game/game.exe", b"MZ"), ("Game/data/x", b"d")]);
        assert!(unpack(&b).unwrap().join("game.exe").exists());
        // a zip holding a zip holding the game, with a readme beside it
        let inner = t.path().join("Game 1.0.zip");
        zip_of(&inner, &[("Game 1.0/game.exe", b"MZ"), ("Game 1.0/data.win", b"d")]);
        let c = t.path().join("c.zip");
        zip_of(&c, &[("Game 1.0.zip", &fs::read(&inner).unwrap()), ("how to play.txt", b"h")]);
        let i = inspect(&cfg, &c).unwrap();
        assert_eq!(i.inner, "Game 1.0.zip");
        assert_eq!(i.found, ["Game 1.0.zip → Game 1.0/game.exe"]);
        let root = unpack(&c).unwrap();
        assert!(root.join("game.exe").exists() && root.join("data.win").exists() && root.join("how to play.txt").exists(), "{root:?}");
        assert!(!root.join("Game 1.0.zip").exists());
        // an archive that is the game's own data (no program in it) is left alone
        let d = t.path().join("d.zip");
        let data = t.path().join("music.zip");
        zip_of(&data, &[("track1.ogg", b"o")]);
        zip_of(&d, &[("Game/game.exe", b"MZ"), ("Game/music.zip", &fs::read(&data).unwrap())]);
        assert!(unpack(&d).unwrap().join("music.zip").exists());
    }

    #[test]
    fn two_unpacks_keep_their_own_files() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a.zip"), t.path().join("b.zip"));
        zip_of(&a, &[("A/a.exe", b"MZ")]);
        zip_of(&b, &[("B/b.exe", b"MZ")]);
        let ua = unpack(&a).unwrap();
        let ub = unpack(&b).unwrap();
        let (ra, rb) = (ua.root.clone(), ub.root.clone());
        drop(ua);
        assert!(!ra.exists(), "its own folder goes when it's done");
        assert!(rb.join("b.exe").exists(), "the other unpack's files stay");
        drop(ub);
        assert!(!rb.exists());
    }

    #[test]
    fn cancel_stops_the_unpacking_program() {
        let cancel = Cancel::default();
        let c = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            c.cancel();
        });
        let t = tempfile::tempdir().unwrap();
        let mut cb = |_: &Progress| {};
        let mut w = Watch { dir: t.path(), total: 0, cb: &mut cb, last: std::time::Instant::now() };
        let t0 = std::time::Instant::now();
        let r = run(Command::new("sleep").arg("30"), &cancel, &mut w);
        assert!(r.is_err(), "cancelled, not a failed program (no fallback to the next one)");
        assert!(t0.elapsed() < std::time::Duration::from_secs(5), "stopped at once");
        assert_eq!(run(&mut Command::new("no-such-unpacker-here"), &Cancel::default(), &mut w).unwrap(), None, "missing: try the next one");
        assert_eq!(run(&mut Command::new("false"), &Cancel::default(), &mut w).unwrap(), Some(false), "there, but it failed");
    }

    #[test]
    fn the_same_game_is_added_once_at_a_time() {
        let dst = Path::new("/shelf/fangames/Crossover/Beyond Jump Ultimate Stars Ikemen");
        let first = Adding::start(dst).unwrap();
        let again = Adding::start(dst).err().expect("refused while the first one runs").to_string();
        assert!(again.contains("is being added already"), "{again}");
        assert!(Adding::start(&dst.with_file_name("Other game")).is_ok(), "other games still go");
        drop(first);
        assert!(Adding::start(dst).is_ok(), "fine again when it's done");
    }

    #[test]
    fn unpacked_on_the_shelf_is_moved_not_copied() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("game.zip");
        zip_of(&a, &[("Game/game.exe", b"MZ"), ("Game/data/level.dat", b"level")]);
        let incoming = t.path().join("shelf/.steam-fan-incoming");
        let dst = t.path().join("shelf/fangames/Crossover/Game");
        let mut said = vec![];
        let m = place_with(&a, &dst, Some(incoming.clone()), &Cancel::default(), &mut |s| said.push(s.to_string()), &mut |_| {}).unwrap();
        assert!(dst.join("game.exe").exists() && dst.join("data/level.dat").exists());
        assert_eq!(m.keys().collect::<Vec<_>>(), ["data/level.dat", "game.exe"]);
        assert!(said.contains(&"putting it on the shelf".to_string()) && !said.contains(&"copying to the shelf".to_string()), "{said:?}");
        assert!(shelf::listing(&incoming).unwrap_or_default().is_empty(), "nothing left in the incoming folder");
    }

    #[test]
    fn a_game_sent_file_by_file_lands_in_its_place() {
        let t = tempfile::tempdir().unwrap();
        let cfg = Config { shelf: t.path().join("shelf").to_string_lossy().into(), ..Default::default() };
        fs::create_dir_all(cfg.shelf().join("fangames")).unwrap();
        let src = t.path().join("unpacked on the PC");
        fs::create_dir_all(src.join("data")).unwrap();
        fs::write(src.join("BJUS.exe"), b"MZ").unwrap();
        fs::write(src.join("data/chars.def"), b"chars").unwrap();
        let mut sent = vec![];
        crate::folder_stream::Sender::new(&src).unwrap().read_to_end(&mut sent).unwrap();

        let a = arriving(&cfg, Kind::Fan, "Crossover", "BJUS", "").unwrap();
        let again = arriving(&cfg, Kind::Fan, "Crossover", "BJUS", "").err().expect("one at a time").to_string();
        assert!(again.contains("being added already"), "{again}");
        let m = a.receive(&mut sent.as_slice(), &Cancel::default(), &mut |_| {}).unwrap();
        assert_eq!(m.len(), 2);
        let dst = a.settle(&Cancel::default(), &mut |_| {}).unwrap();
        assert_eq!(dst, cfg.shelf().join("fangames/Crossover/BJUS"));
        assert!(dst.join("BJUS.exe").exists() && dst.join("data/chars.def").exists());
        assert!(shelf::listing(&cfg.shelf().join(INCOMING)).unwrap_or_default().is_empty());
        assert!(arriving(&cfg, Kind::Fan, "Crossover", "BJUS", "").err().expect("it's there now").to_string().contains("already on the shelf"));

        // cut off part-way: nothing stays behind
        let b = arriving(&cfg, Kind::Fan, "Crossover", "Other", "").unwrap();
        assert!(b.receive(&mut &sent[..sent.len() - 3], &Cancel::default(), &mut |_| {}).is_err());
        drop(b);
        assert!(!cfg.shelf().join("fangames/Crossover/Other").exists());
        assert!(shelf::listing(&cfg.shelf().join(INCOMING)).unwrap_or_default().is_empty());

        // a version that doesn't get there takes back the mark it put on the new game's folder
        let c = arriving(&cfg, Kind::Fan, "Crossover", "BJUS Ikemen", "1.0.9").unwrap();
        assert!(cfg.shelf().join("fangames/Crossover/BJUS Ikemen").join(shelf::VERSIONS_MARKER).exists());
        drop(c);
        assert!(!cfg.shelf().join("fangames/Crossover/BJUS Ikemen").exists(), "no empty marked folder left");

        // one left from before (the NAS restarted mid-add): the game goes in all the same, unmarked
        let left = cfg.shelf().join("fangames/Crossover/BJUS Ikemen");
        fs::create_dir_all(&left).unwrap();
        fs::write(left.join(shelf::VERSIONS_MARKER), "").unwrap();
        let d = arriving(&cfg, Kind::Fan, "Crossover", "BJUS Ikemen", "").unwrap();
        d.receive(&mut sent.as_slice(), &Cancel::default(), &mut |_| {}).unwrap();
        let dst = d.settle(&Cancel::default(), &mut |_| {}).unwrap();
        assert!(dst.join("BJUS.exe").exists() && !dst.join(shelf::VERSIONS_MARKER).exists());

        // a version added beside versions that are there keeps their mark when it fails
        let v1 = cfg.shelf().join("fangames/Crossover/Mugen/V1");
        fs::create_dir_all(&v1).unwrap();
        fs::write(v1.join("mugen.exe"), b"MZ").unwrap();
        fs::write(v1.parent().unwrap().join(shelf::VERSIONS_MARKER), "").unwrap();
        drop(arriving(&cfg, Kind::Fan, "Crossover", "Mugen", "V2").unwrap());
        assert!(v1.parent().unwrap().join(shelf::VERSIONS_MARKER).exists() && v1.exists());
        // and a folder made by hand still isn't taken over
        let made = cfg.shelf().join("fangames/Crossover/Mine");
        fs::create_dir_all(&made).unwrap();
        fs::write(made.join(shelf::COLLECTION_MARKER), "").unwrap();
        assert!(arriving(&cfg, Kind::Fan, "Crossover", "Mine", "").err().expect("a folder of games").to_string().contains("already on the shelf"));
    }

    #[test]
    fn unpacking_says_how_far_it_is() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("a"), vec![0u8; 300]).unwrap();
        let mut got = vec![];
        let mut cb = |p: &Progress| got.push((p.done_bytes, p.total_bytes));
        let mut w = Watch { dir: t.path(), total: 1000, cb: &mut cb, last: std::time::Instant::now() - std::time::Duration::from_secs(3) };
        w.tick();
        w.tick(); // not again so soon
        assert_eq!(got, [(300, 1000)]);
    }

    #[test]
    fn zip_dates() {
        let t = zip_time(2025, 12, 15, 10, 30, 0).unwrap();
        assert_eq!(t.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 1765794600);
        assert!(zip_time(1979, 1, 1, 0, 0, 0).is_none());
    }
}
