//! Adding a new game to the shelf from a downloaded zip (or 7z/rar) or a folder.
//!
//! 1. `inspect` looks inside without unpacking and guesses what it is.
//! 2. `unpack` unpacks into a temporary folder on this PC and drops the usual
//!    clutter: wrapper folders (also with a readme beside them; the readme comes along),
//!    `__MACOSX`, `Thumbs.db`. An archive inside the archive (a zip holding a rar) is
//!    unpacked too, when it holds the program.
//! 3. `place` copies the result onto the shelf where it belongs, without what isn't part of the
//!    game (`sorting::clutter`).
//!
//! An archive that can't be unpacked (it needs a password, or it's damaged) goes onto the shelf
//! as it is: it can be downloaded from there, not played.
//!
//! Unpacking is careful with the computer: one archive at a time, behind everything else that
//! runs, with a limit on the memory the unpacking program may take, and it stops before the disk
//! is full or when more comes out than the archive says it holds.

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
    /// Why it can't be unpacked ("": it can). It can still go on the shelf, packed.
    pub packed: String,
    /// It asks for a password.
    pub locked: bool,
    /// What's in it that isn't part of the game, and stays out.
    pub clutter: Vec<String>,
    pub clutter_size: u64,
}

/// The game files of a console game that an emulator starts, as the settings have them.
pub fn game_types(cfg: &Config) -> Vec<String> {
    let mut v: Vec<String> = cfg.emulators.iter().flat_map(|e| &e.extensions).map(|e| e.trim_start_matches('.').to_lowercase()).collect();
    v.sort();
    v.dedup();
    v
}

/// An archive that can't be unpacked as it is.
#[derive(Debug)]
pub struct Stuck {
    pub needs_password: bool,
}

impl std::fmt::Display for Stuck {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(if self.needs_password { "the archive needs a password" } else { "the archive couldn't be unpacked: it's damaged, or it needs a password" })
    }
}

impl std::error::Error for Stuck {}

// (the longer endings first: a name loses the first one that fits)
const ARCHIVES: [&str; 12] = [".7z.001", ".zip.001", ".rar.001", ".zip", ".7z", ".rar", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".tar.zst", ".tar.bz2"];

/// Which part an archive in several is: `Game.part2.rar` and `Game.7z.002` are 2. None: it's whole.
fn part_number(name: &str) -> Option<u32> {
    let low = name.to_lowercase();
    if let Some((_, n)) = low.strip_suffix(".rar").and_then(|a| a.rsplit_once(".part")) {
        return n.parse().ok();
    }
    let (a, n) = low.rsplit_once('.')?;
    (n.len() == 3 && [".7z", ".zip", ".rar"].iter().any(|e| a.ends_with(e))).then(|| n.parse().ok()).flatten()
}

/// Every part of an archive that came in several, itself among them.
fn all_parts(p: &Path) -> Vec<PathBuf> {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let stem = |n: &str| -> String {
        let n = n.to_lowercase();
        // (old rar sets: Game.rar, Game.r00, Game.r01 …)
        let old = n.rsplit_once('.').filter(|(_, e)| *e == "rar" || (e.len() == 3 && e.starts_with('r') && e[1..].bytes().all(|b| b.is_ascii_digit())));
        match (part_number(&n), old) {
            (Some(_), _) if n.ends_with(".rar") => n.rsplit_once(".part").map(|x| x.0.to_string()).unwrap_or(n),
            (Some(_), _) => n.rsplit_once('.').map(|x| x.0.to_string()).unwrap_or(n),
            (None, Some((a, _))) => format!("{a}.rar"),
            _ => n,
        }
    };
    let want = stem(&name);
    let mut all: Vec<PathBuf> = fs::read_dir(p.parent().unwrap_or(Path::new("."))).into_iter().flatten().flatten().filter(|e| stem(&e.file_name().to_string_lossy()) == want).map(|e| e.path()).collect();
    if all.is_empty() {
        all.push(p.to_path_buf());
    }
    all.sort();
    all
}

pub fn is_archive(p: &Path) -> bool {
    p.is_file() && p.file_name().is_some_and(|n| is_archive_name(&n.to_string_lossy()))
}

fn tidy_name(p: &Path) -> String {
    let mut n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let low = n.to_lowercase();
    if let Some(e) = ARCHIVES.iter().find(|e| low.ends_with(*e)) {
        n.truncate(n.len() - e.len());
        let low = n.to_lowercase();
        if let Some((a, _)) = low.rsplit_once(".part").filter(|(_, x)| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit())) {
            n.truncate(a.len());
        }
    }
    n.replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An unpacking program, never waiting for an answer (7-Zip asks for a password otherwise).
/// Windows' own `tar` is the same program as `bsdtar`.
fn tool(name: &str) -> Command {
    let mut c = Command::new(if cfg!(windows) && name == "bsdtar" { "tar" } else { name });
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // no console window; behind everything else
        c.creation_flags(0x0800_0000 | 0x0000_4000);
    }
    c
}

/// Does this archive need a password?
fn locked(p: &Path) -> bool {
    if p.to_string_lossy().to_lowercase().ends_with(".zip") {
        if let Some(mut z) = fs::File::open(p).ok().and_then(|f| zip::ZipArchive::new(f).ok()) {
            return (0..z.len()).any(|i| z.by_index_raw(i).is_ok_and(|f| f.encrypted()));
        }
    }
    // (an empty password: one that hides even its list of files fails, and says why)
    let Ok(out) = tool("7z").args(["l", "-slt", "-p"]).arg(p).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).output() else { return false };
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    said.contains("Encrypted = +") || said.to_lowercase().contains("wrong password")
}

/// (path inside, size) of every file in an archive, without unpacking.
fn archive_entries(p: &Path) -> Result<Vec<(String, u64)>> {
    let low = p.to_string_lossy().to_lowercase();
    if low.ends_with(".zip") {
        if let Ok(mut z) = zip::ZipArchive::new(fs::File::open(p)?) {
            let mut out = vec![];
            for i in 0..z.len() {
                let f = z.by_index_raw(i)?;
                if f.is_file() {
                    out.push((f.name().to_string(), f.size()));
                }
            }
            return Ok(out);
        }
    }
    // everything else through bsdtar (libarchive, on every Arch system) or 7z
    for (prog, args) in [("bsdtar", vec!["-tvf"]), ("7z", vec!["l", "-ba", "-slt", "-p"])] {
        let Ok(out) = tool(prog).args(&args).arg(p).stdout(std::process::Stdio::piped()).output() else { continue };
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
    if there("bsdtar") || there("7z") {
        return Err(Stuck { needs_password: locked(p) }.into());
    }
    bail!("can't open this kind of archive: install libarchive (bsdtar) or 7zip")
}

/// Is this unpacking program on this computer?
fn there(name: &str) -> bool {
    tool(name).arg("--help").status().is_ok()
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
    first_part(source)?;
    let types = game_types(cfg);
    let (mut packed, mut needs_password) = (String::new(), false);
    let entries = if archive {
        needs_password = locked(source);
        if needs_password {
            packed = Stuck { needs_password }.to_string();
        }
        match archive_entries(source) {
            Ok(l) => l,
            // nothing to be seen, but it can still go on the shelf as it is
            Err(e) if e.is::<Stuck>() => {
                packed = e.to_string();
                vec![]
            }
            Err(e) => return Err(e),
        }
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
    if kind != Kind::Recomp && crate::recomps::looks_like(&names) {
        // (one that was set up may have the console game beside it)
        let progs: Vec<String> = names.iter().filter(|n| shelf::is_program(n.rsplit('/').next().unwrap_or(n))).take(5).cloned().collect();
        if kind == Kind::Rom && !progs.is_empty() {
            found = progs;
        }
        (kind, system) = (Kind::Recomp, String::new());
    }
    if kind == Kind::Fan && tidy_name(source).to_lowercase().contains("recomp") {
        kind = Kind::Recomp;
    }
    if archive && found.is_empty() {
        if let Some((name, size)) = entries.iter().find(|(n, _)| is_archive_name(n) && part_number(n).is_none_or(|p| p == 1) && !n.contains("__MACOSX")) {
            inner = name.clone();
            // (one in several parts isn't looked into: they'd all have to come out)
            if *size <= PEEK_LIMIT && packed.is_empty() && part_number(name).is_none() {
                if let Ok(names) = peek_inner(source, name) {
                    (kind, system, found) = guess(cfg, &names);
                    found = found.into_iter().map(|f| format!("{inner} → {f}")).collect();
                }
            }
        }
    }
    // a folder with the game still packed in it
    if source.is_dir() && found.is_empty() {
        if let Some(a) = inner_game_archive(source, &types) {
            inner = a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if let Ok(l) = archive_entries(&a) {
                let names: Vec<String> = l.into_iter().map(|e| e.0).collect();
                (kind, system, found) = guess(cfg, &names);
                found = found.into_iter().map(|f| format!("{inner} → {f}")).collect();
            }
        }
    }
    let name = crate::sorting::without_copy_number(&tidy_name(source));
    let name = match kind {
        // (a file's ending isn't part of its name)
        Kind::Rom => crate::sorting::rom_name(name.rsplit_once('.').filter(|(_, e)| source.is_file() && types.iter().any(|t| t.eq_ignore_ascii_case(e))).map_or(name.as_str(), |x| x.0)),
        _ => name,
    };
    let clutter = crate::sorting::clutter(kind, &types, &entries);
    Ok(Inspect {
        source: source.to_string_lossy().into_owned(),
        is_archive: archive,
        name,
        kind,
        system,
        found,
        files: names.len(),
        size: entries.iter().map(|(_, s)| s).sum::<u64>().max(if packed.is_empty() { 0 } else { fs::metadata(source).map_or(0, |m| m.len()) }),
        inner,
        packed,
        locked: needs_password,
        clutter_size: clutter.iter().map(|c| c.1).sum(),
        clutter: clutter.into_iter().map(|c| c.0).collect(),
    })
}

/// Of an archive in several parts, only the first can be opened.
fn first_part(source: &Path) -> Result<()> {
    let name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match part_number(&name) {
        Some(n) if n != 1 => bail!("{name} is part {n} of an archive: give the first part, the others are found beside it"),
        _ => Ok(()),
    }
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
    let ok = tool("bsdtar").arg("-xf").arg(archive).arg("-C").arg(dir).arg(entry).status().map_or(false, |s| s.success())
        || tool("7z").args(["x", "-y", "-p"]).arg(format!("-o{}", dir.display())).arg(archive).arg(entry).status().map_or(false, |s| s.success());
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
    unpack_in(&temp_root(), source, How::default(), cancel, cb)
}

/// What unpacking an archive needs to know.
#[derive(Clone, Copy, Default)]
pub struct How<'a> {
    /// The console games' file types (`game_types`): an archive inside the archive that holds one
    /// is the game, and comes out too. Empty: only PC programs count.
    pub types: &'a [String],
    pub password: &'a str,
}

/// `unpack_with`, everything where it is in the archive: its outer folder stays, and archives in
/// it stay packed (a mod's own folder has its name).
pub(crate) fn unpack_whole(source: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Unpacked> {
    unpack_fresh(&temp_root(), source, "", cancel, cb)
}

/// `unpack_with`, into a new folder in `base`.
fn unpack_in(base: &Path, source: &Path, how: How, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Unpacked> {
    let mut u = unpack_fresh(base, source, how.password, cancel, cb)?;
    let dest = u.root.clone();
    let mut root = game_root(&dest);
    // an archive inside the archive, holding the program (a zip with a rar in it): unpacked
    // in its place, a few levels deep at most
    for level in 1..=3 {
        let Some(inner) = inner_game_archive(&root, how.types) else { break };
        // beside the outer folder, not in it: the outer one is removed afterwards
        let here = dest.with_file_name(format!("{}-inner{level}", dest.file_name().unwrap().to_string_lossy()));
        u.dirs.push(here.clone());
        let _ = fs::remove_dir_all(&here);
        fs::create_dir_all(&here)?;
        let total = unpacked_size(&inner).unwrap_or(0);
        room_for(&inner, base, total)?;
        unpack_into(&inner, &here, total, how.password, cancel, cb)?;
        // (with its other parts, when it came in several)
        for p in all_parts(&inner) {
            fs::remove_file(&p)?;
        }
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
fn unpack_fresh(base: &Path, source: &Path, password: &str, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Unpacked> {
    first_part(source)?;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.subsec_nanos();
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dest = base.join(format!("{}-{nanos}-{n}", std::process::id()));
    let total = unpacked_size(source).unwrap_or(0);
    room_for(source, base, total)?;
    // removed again if anything below fails
    let u = Unpacked { root: dest.clone(), dirs: vec![dest.clone()] };
    let _ = fs::remove_dir_all(&dest);
    fs::create_dir_all(&dest)?;
    unpack_into(source, &dest, total, password, cancel, cb)?;
    Ok(u)
}

/// Is there room in `base` for what comes out of an archive?
fn room_for(source: &Path, base: &Path, total: u64) -> Result<()> {
    if let Some(free) = transfer::free_space(base).filter(|f| total > 0 && *f < total + total / 50) {
        bail!(
            "not enough room to unpack {}: it's {} unpacked, and {} has {} free",
            source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            transfer::human(total),
            base.display(),
            transfer::human(free)
        );
    }
    Ok(())
}

/// An archive lying in an unpacked game that has no program (or console game, by its `types`) of
/// its own, when the archive holds one.
fn inner_game_archive(root: &Path, types: &[String]) -> Option<PathBuf> {
    let is_game = |path: &str| {
        let n = path.rsplit('/').next().unwrap_or(path);
        shelf::is_program(n) || Path::new(n).extension().is_some_and(|e| types.iter().any(|t| e.eq_ignore_ascii_case(t)))
    };
    let has_game = walkdir::WalkDir::new(root).max_depth(6).into_iter().flatten().any(|e| e.file_type().is_file() && is_game(&e.file_name().to_string_lossy()));
    if has_game {
        return None;
    }
    shelf::listing(root)
        .ok()?
        .into_iter()
        .filter(|e| e.is_file && is_archive_name(&e.name) && part_number(&e.name).is_none_or(|n| n == 1))
        .map(|e| root.join(e.name))
        .find(|p| archive_entries(p).map_or(false, |l| l.iter().any(|(n, _)| is_game(n))))
}

/// How far an unpacking is: what has landed in its folder so far, against what the archive's
/// list of files says (the unpacking programs don't tell).
struct Watch<'a> {
    dir: &'a Path,
    total: u64,
    cb: &'a mut dyn FnMut(&Progress),
    last: std::time::Instant,
}

/// What stays free on the disk, whatever an archive says it holds.
const KEEP_FREE: u64 = 1 << 30;

impl Watch<'_> {
    fn tick(&mut self) -> Result<()> {
        if self.last.elapsed() < std::time::Duration::from_secs(2) {
            return Ok(());
        }
        let done: u64 = walkdir::WalkDir::new(self.dir).into_iter().flatten().filter(|e| e.file_type().is_file()).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum();
        self.at(done)?;
        self.last = std::time::Instant::now();
        Ok(())
    }

    /// So much came out. Stops it when that's more than can be right, or the disk fills up.
    fn at(&mut self, done: u64) -> Result<()> {
        if self.total > 0 && done > self.total + self.total / 10 + (100 << 20) {
            bail!("more comes out of this archive than it says it holds: stopped, it isn't to be trusted");
        }
        if transfer::free_space(self.dir).is_some_and(|f| f < KEEP_FREE) {
            bail!("the disk is almost full: stopped unpacking before it is");
        }
        if self.total > 0 {
            (self.cb)(&Progress { done_bytes: done.min(self.total), total_bytes: self.total, current: "unpacking".into(), ..Default::default() });
        }
        Ok(())
    }
}

/// Behind everything else that runs, and with a limit on its memory (an archive can ask for more
/// than the computer has).
fn gently(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        #[cfg(target_os = "linux")]
        let most = (memory() / 5 * 3) as libc::rlim_t;
        // SAFETY: only calls that are allowed between fork and exec
        unsafe {
            cmd.pre_exec(move || {
                libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                #[cfg(target_os = "linux")]
                {
                    // the disk too: after everything else (ioprio_set: this process, best effort, last)
                    libc::syscall(libc::SYS_ioprio_set, 1, 0, (2 << 13) | 7);
                    if most > 0 {
                        libc::setrlimit(libc::RLIMIT_DATA, &libc::rlimit { rlim_cur: most, rlim_max: most });
                    }
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

/// The computer's memory in bytes (0: not known).
#[cfg(target_os = "linux")]
fn memory() -> u64 {
    let kb = fs::read_to_string("/proc/meminfo").ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("MemTotal:")?.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()));
    kb.unwrap_or(0) * 1024
}

/// Run an unpacking program: did it work? (`None`: it isn't there.) Cancelling stops it.
fn run(cmd: &mut Command, cancel: &Cancel, w: &mut Watch) -> Result<Option<bool>> {
    gently(cmd);
    let Ok(mut child) = cmd.spawn() else { return Ok(None) };
    loop {
        if let Some(s) = child.try_wait()? {
            return Ok(Some(s.success()));
        }
        let go_on = if cancel.is_cancelled() { Err(anyhow::anyhow!("cancelled")) } else { w.tick() };
        if let Err(e) = go_on {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// One archive at a time: several at once are slower for all of them, and for the computer.
fn my_turn(cancel: &Cancel) -> Result<std::sync::MutexGuard<'static, ()>> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    loop {
        match ONE.try_lock() {
            Ok(g) => return Ok(g),
            Err(std::sync::TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(_) if cancel.is_cancelled() => bail!("cancelled"),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(250)),
        }
    }
}

fn unpack_into(source: &Path, dest: &Path, total: u64, password: &str, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    let _one = my_turn(cancel)?;
    let mut w = Watch { dir: dest, total, cb, last: std::time::Instant::now() };
    let low = source.to_string_lossy().to_lowercase();
    let zip = low.ends_with(".zip");
    // (known at once, and no program is asked that would ask for it in turn)
    if password.is_empty() && locked(source) {
        return Err(Stuck { needs_password: true }.into());
    }
    if !(zip && unzip(source, dest, cancel, &mut w)?) {
        // the next program when one isn't there or can't read it; a cancel stops here
        let mut found = false;
        // (`-p` with nothing behind it: no password, and no question for one)
        let (seven, rar) = (format!("-p{password}"), if password.is_empty() { "-p-".to_string() } else { format!("-p{password}") });
        let mut tries: Vec<Box<dyn Fn() -> Command>> = vec![
            Box::new(|| {
                let mut c = tool("7z");
                c.arg("x").arg("-y").arg(&seven).arg(format!("-o{}", dest.display())).arg(source);
                c
            }),
            Box::new(|| {
                let mut c = tool("unrar");
                c.arg("x").arg("-o+").arg(&rar).arg(source).arg(format!("{}/", dest.display()));
                c
            }),
        ];
        let tar: Box<dyn Fn() -> Command> = Box::new(|| {
            let mut c = tool("bsdtar");
            c.arg("-xf").arg(source).arg("-C").arg(dest);
            c
        });
        // bsdtar first, but not for a 7z file (7-Zip unpacks on several cores: 2.7× quicker here) or
        // one in several parts; and never for one with a password, which it can't do
        if password.is_empty() {
            let last = low.ends_with(".7z") || part_number(&low).is_some();
            tries.insert(usize::from(last), tar);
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
                if transfer::free_space(dest).is_some_and(|f| f < KEEP_FREE) {
                    bail!("the archive couldn't be unpacked: the disk is full");
                }
                return Err(Stuck { needs_password: locked(source) }.into());
            }
            bail!("can't unpack this archive: install libarchive (bsdtar) or 7zip");
        }
    }
    let _ = fs::remove_dir_all(dest.join("__MACOSX"));
    no_way_out(dest);
    Ok(())
}

/// Links in an unpacked archive that lead out of its folder are taken away: nothing of the
/// computer's own files gets into a game that way.
fn no_way_out(dest: &Path) {
    let Ok(top) = dest.canonicalize() else { return };
    for e in walkdir::WalkDir::new(dest).follow_links(false).into_iter().flatten().filter(|e| e.path_is_symlink()) {
        if !e.path().canonicalize().is_ok_and(|p| p.starts_with(&top)) {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// Unpack a zip file here. False: it has to be another program (a password, a kind of packing
/// this one doesn't know).
fn unzip(source: &Path, dest: &Path, cancel: &Cancel, w: &mut Watch) -> Result<bool> {
    let Ok(mut z) = zip::ZipArchive::new(fs::File::open(source)?) else { return Ok(false) };
    if (0..z.len()).any(|i| z.by_index_raw(i).map_or(true, |f| f.encrypted())) {
        return Ok(false);
    }
    let mut done = 0u64;
    let mut buf = vec![0u8; 1 << 20];
    for i in 0..z.len() {
        if cancel.is_cancelled() {
            bail!("cancelled");
        }
        let Ok(mut f) = z.by_index(i) else { return Ok(false) };
        // (never a path that leads out of the folder)
        let Some(rel) = f.enclosed_name() else { continue };
        let to = dest.join(rel);
        if f.is_dir() {
            fs::create_dir_all(&to)?;
            continue;
        }
        if let Some(d) = to.parent() {
            fs::create_dir_all(d)?;
        }
        if f.is_symlink() {
            let mut at = String::new();
            if f.by_ref().take(4096).read_to_string(&mut at).is_ok() {
                #[cfg(unix)]
                let _ = std::os::unix::fs::symlink(&at, &to);
            }
            continue;
        }
        // (a link that was unpacked before isn't followed)
        if to.is_symlink() {
            let _ = fs::remove_file(&to);
        }
        let mut out = fs::File::create(&to).with_context(|| format!("cannot write {}", to.display()))?;
        loop {
            let n = match f.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                // damaged: another program may still get it out, or says so
                Err(_) => return Ok(false),
            };
            if cancel.is_cancelled() {
                bail!("cancelled");
            }
            std::io::Write::write_all(&mut out, &buf[..n]).with_context(|| format!("cannot write {} (disk full?)", to.display()))?;
            done += n as u64;
            if w.last.elapsed() >= std::time::Duration::from_millis(500) {
                w.at(done)?;
                w.last = std::time::Instant::now();
            }
        }
        #[cfg(unix)]
        if let Some(m) = f.unix_mode().filter(|m| m & 0o777 != 0) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&to, fs::Permissions::from_mode((m & 0o777) | 0o600));
        }
    }
    keep_zip_dates(&mut z, dest);
    Ok(true)
}

/// A download ready to go onto the shelf.
pub enum Ready {
    /// As it lies there: a folder, a game file.
    AsIs(PathBuf),
    Unpacked(Unpacked),
    /// An archive that can't be unpacked, and why.
    Packed(PathBuf, String),
}

impl Ready {
    pub fn root(&self) -> &Path {
        match self {
            Ready::AsIs(p) | Ready::Packed(p, _) => p,
            Ready::Unpacked(u) => &u.root,
        }
    }
    pub fn packed(&self) -> Option<&str> {
        match self {
            Ready::Packed(_, why) => Some(why),
            _ => None,
        }
    }
}

/// Get a download ready: unpacked (also a folder whose game is still packed in it), and without
/// what isn't part of the game, which is the second part of the answer. (A folder on this PC stays
/// as it is: those files are only left out.)
pub fn ready(cfg: &Config, source: &Path, kind: Kind, password: &str, on_shelf: Option<&Path>, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<(Ready, Vec<String>)> {
    let types = game_types(cfg);
    let how = How { types: if kind == Kind::Rom { &types } else { &[] }, password };
    let archive = if is_archive(source) { Some(source.to_path_buf()) } else { source.is_dir().then(|| inner_game_archive(source, how.types)).flatten() };
    let got = match archive {
        None => Ready::AsIs(source.to_path_buf()),
        Some(a) => {
            status("unpacking");
            let base = on_shelf.map_or_else(temp_root, Path::to_path_buf);
            match unpack_in(&base, &a, how, cancel, cb) {
                Ok(u) => Ready::Unpacked(u),
                Err(e) if e.is::<Stuck>() && password.is_empty() => {
                    let why = e.to_string();
                    if all_parts(&a).len() > 1 || source.is_dir() {
                        return Err(e.context("an archive in several parts can't be kept packed: unpack it yourself, and add the folder"));
                    }
                    Ready::Packed(a, why)
                }
                Err(e) if e.downcast_ref::<Stuck>().is_some_and(|s| s.needs_password) => bail!("that password doesn't open {}", a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                Err(e) => return Err(e),
            }
        }
    };
    let out: Vec<String> = match &got {
        Ready::AsIs(p) if p.is_file() => vec![],
        Ready::Packed(..) => vec![],
        g => crate::sorting::clutter(kind, &types, &folder_entries(g.root())).into_iter().map(|c| c.0).collect(),
    };
    if let Ready::Unpacked(u) = &got {
        for rel in &out {
            let p = u.root.join(rel);
            let _ = fs::remove_file(&p);
            // (and the folder it was alone in)
            let mut up = p.parent();
            while let Some(d) = up.filter(|d| *d != u.root && d.starts_with(&u.root)) {
                if fs::remove_dir(d).is_err() {
                    break;
                }
                up = d.parent();
            }
        }
    }
    if !out.is_empty() {
        status(&left_out(&out));
    }
    Ok((got, out))
}

/// `left out 3 files that aren't part of the game: cover.jpg, …`
pub fn left_out(out: &[String]) -> String {
    let names: Vec<&str> = out.iter().take(4).map(|n| n.rsplit('/').next().unwrap_or(n)).collect();
    let more = if out.len() > 4 { format!(" and {} more", out.len() - 4) } else { String::new() };
    format!("left out {}: {}{more}", if out.len() == 1 { "1 file that isn't part of the game".into() } else { format!("{} files that aren't part of the game", out.len()) }, names.join(", "))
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
    password: &str,
    cancel: &Cancel,
    status: &mut dyn FnMut(&str),
    cb: &mut dyn FnMut(&Progress),
) -> Result<(PathBuf, crate::integrity::Manifest)> {
    let (dst, _adding) = prepare(cfg, kind, group, name, version)?;
    let m = place_with(cfg, source, &dst, kind, password, incoming(cfg), cancel, status, cb)?;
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
    kind: Kind,
    cancel: &Cancel,
    status: &mut dyn FnMut(&str),
    cb: &mut dyn FnMut(&Progress),
) -> Result<crate::integrity::Manifest> {
    place_with(cfg, source, dst, kind, "", incoming(cfg), cancel, status, cb)
}

/// `place_at`, unpacking in `on_shelf` (a folder on the shelf's disk) when it's given.
#[allow(clippy::too_many_arguments)]
fn place_with(
    cfg: &Config,
    source: &Path,
    dst: &Path,
    kind: Kind,
    password: &str,
    on_shelf: Option<PathBuf>,
    cancel: &Cancel,
    status: &mut dyn FnMut(&str),
    cb: &mut dyn FnMut(&Progress),
) -> Result<crate::integrity::Manifest> {
    // an archive's unpacked folder goes when this is done (`Unpacked`), not anyone else's
    let (got, out) = ready(cfg, source, kind, password, on_shelf.as_deref(), cancel, status, cb)?;
    if let Some(why) = got.packed() {
        status(&format!("{why}: it goes onto the shelf packed"));
    }
    let root = got.root().to_path_buf();
    status("checksums");
    let mut m = crate::integrity::hash_tree(&root, cancel, cb)?;
    // a recomp that was played: not its logs, nor what's only good on this PC
    let recomp = crate::recomps::stays_here(&root);
    let stays = |rel: &Path| recomp(rel) || out.iter().any(|o| rel == Path::new(o));
    m.retain(|rel, _| !stays(Path::new(rel)));
    // unpacked on the shelf already: moved into place, not copied
    if matches!(got, Ready::Unpacked(_)) && on_shelf.is_some() && root.is_dir() {
        status("putting it on the shelf");
        if move_into_place(&root, dst).is_ok() {
            return Ok(m);
        }
    }
    status("copying to the shelf");
    fs::create_dir_all(dst)?;
    transfer::copy_tree(&root, dst, &stays, cancel, cb)?;
    Ok(m)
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
        let (dst, m) = place(&cfg, &zp, Kind::Fan, "Sonic The Hedgehog", &i.name, "", "", &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        assert_eq!(m.len(), 2);
        assert!(dst.join("srb2win.exe").exists());
        assert!(dst.join("data/main.pk3").exists());
        assert!(!dst.join("__MACOSX").exists());

        // a second version beside the first is refused until the first has a version itself
        assert!(place(&cfg, &zp, Kind::Fan, "Sonic The Hedgehog", &i.name, "v2", "", &Cancel::default(), &mut |_| {}, &mut |_| {}).is_err());
        let (v, _) = place(&cfg, &zp, Kind::Fan, "Sonic The Hedgehog", "Sonic of the Ring", "V 0.6", "", &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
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

    fn cfg_at(t: &Path) -> Config {
        fs::create_dir_all(t.join("shelf/roms/switch/Games")).unwrap();
        fs::create_dir_all(t.join("shelf/fangames")).unwrap();
        fs::write(t.join("shelf/roms/switch/Games/.keep"), "").unwrap();
        fs::write(t.join("shelf/fangames/.keep"), "").unwrap();
        Config { shelf: t.join("shelf").to_string_lossy().into(), rom_local: t.join("pc").to_string_lossy().into(), ..Default::default() }
    }

    fn put(cfg: &Config, from: &Path, kind: Kind, group: &str, name: &str, password: &str) -> Result<(PathBuf, crate::integrity::Manifest, String)> {
        let mut said = String::new();
        let r = place(cfg, from, kind, group, name, "", password, &Cancel::default(), &mut |s| said.push_str(&format!("{s}\n")), &mut |_| {})?;
        Ok((r.0, r.1, said))
    }

    fn inside(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = folder_entries(d).into_iter().map(|e| e.0).collect();
        v.sort();
        v
    }

    fn seven(args: &[&str], at: &Path) -> bool {
        tool("7z").args(args).current_dir(at).status().is_ok_and(|s| s.success())
    }

    #[test]
    fn a_console_game_comes_out_of_everything_it_was_packed_in() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_CACHE_HOME", t.path().join("cache"));
        let cfg = cfg_at(t.path());
        // a zip in a zip, with adverts and a cover beside it on both levels
        let inner = t.path().join("Mario.zip");
        zip_of(&inner, &[("Mario/Mario [0100].xci", b"XCI"), ("Mario/Update/up.nsp", b"NSP"), ("Mario/cover.jpg", b"j"), ("Mario/site.url", b"u")]);
        let outer = t.path().join("Super_Mario_RPG_[0100BC0018138000][v0].zip");
        zip_of(&outer, &[("x/Mario.zip", &fs::read(&inner).unwrap()), ("x/READ ME.txt", b"r")]);
        let i = inspect(&cfg, &outer).unwrap();
        assert_eq!((i.kind, i.system.as_str(), i.name.as_str()), (Kind::Rom, "switch", "Super Mario RPG"));
        let (dst, m, said) = put(&cfg, &outer, i.kind, "switch", &i.name, "").unwrap();
        assert_eq!(inside(&dst), ["Mario [0100].xci", "Update/up.nsp"]);
        assert_eq!(m.keys().collect::<Vec<_>>(), ["Mario [0100].xci", "Update/up.nsp"]);
        assert!(said.contains("left out 3 files that aren't part of the game"), "{said}");
        assert!(outer.exists(), "the download stays");

        // a big 7z file in the zip: not a program without an ending, though that begins with a number
        for (n, want) in [("game.7z", false), ("Game.3DS", false), ("smm2recomp", true), ("Game-v1.3", true), ("libz.so.1", false)] {
            assert_eq!(shelf::no_ending(n), want, "{n}");
        }
        assert_eq!(native_entry(&[("inner.7z".into(), 30_000_000)]), None);

        // a folder whose game is still packed in it
        let f = t.path().join("Pikmin 4 (World)");
        fs::create_dir_all(&f).unwrap();
        zip_of(&f.join("game.zip"), &[("Pikmin 4.xci", b"XCI")]);
        fs::write(f.join("info.nfo"), b"n").unwrap();
        let i = inspect(&cfg, &f).unwrap();
        assert_eq!((i.kind, i.name.as_str(), i.inner.as_str()), (Kind::Rom, "Pikmin 4", "game.zip"));
        let (dst, ..) = put(&cfg, &f, i.kind, "switch", &i.name, "").unwrap();
        assert_eq!(inside(&dst), ["Pikmin 4.xci"]);
        assert!(f.join("game.zip").exists() && f.join("info.nfo").exists(), "the folder given stays as it is");

        // a plain folder: what isn't the game is left out, and stays where it was
        let g = t.path().join("Yoshi");
        fs::create_dir_all(&g).unwrap();
        fs::write(g.join("Yoshi.nsp"), b"NSP").unwrap();
        fs::write(g.join("cover.png"), b"p").unwrap();
        let (dst, ..) = put(&cfg, &g, Kind::Rom, "switch", "Yoshi", "").unwrap();
        assert_eq!(inside(&dst), ["Yoshi.nsp"]);
        assert!(g.join("cover.png").exists());
    }

    #[test]
    fn what_cant_be_unpacked_goes_on_the_shelf_packed() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_CACHE_HOME", t.path().join("cache"));
        let cfg = cfg_at(t.path());
        fs::write(t.path().join("Zelda.nsp"), b"NSP").unwrap();
        if !seven(&["a", "-pmario", "-mhe=on", "hidden.7z", "Zelda.nsp"], t.path()) || !seven(&["a", "-pmario", "locked.zip", "Zelda.nsp"], t.path()) {
            return; // no 7-Zip here
        }
        for (file, name) in [("hidden.7z", "Zelda 1"), ("locked.zip", "Zelda 2")] {
            let from = t.path().join(file);
            let i = inspect(&cfg, &from).unwrap();
            assert!(i.locked && i.packed.contains("password"), "{file}: {i:?}");
            let (dst, m, said) = put(&cfg, &from, Kind::Rom, "switch", name, "").unwrap();
            assert_eq!((inside(&dst), m.len()), (vec![file.to_string()], 1));
            assert!(said.contains("goes onto the shelf packed"), "{said}");
            // the wrong one, and the right one
            let e = put(&cfg, &from, Kind::Rom, "switch", &format!("{name} x"), "luigi").unwrap_err().to_string();
            assert!(e.contains("that password doesn't open"), "{e}");
            let (dst, ..) = put(&cfg, &from, Kind::Rom, "switch", &format!("{name} open"), "mario").unwrap();
            assert_eq!(inside(&dst), ["Zelda.nsp"]);
        }
        // damaged: packed too
        fs::write(t.path().join("broken.7z"), b"7z\xbc\xaf\x27\x1cnothing of use").unwrap();
        let (dst, ..) = put(&cfg, &t.path().join("broken.7z"), Kind::Rom, "switch", "Broken", "").unwrap();
        assert_eq!(inside(&dst), ["broken.7z"]);

        // the library: it can be downloaded, and isn't played
        let mut db = crate::db::Db::in_memory().unwrap();
        crate::library::refresh(&cfg, &mut db, true, |_| {}).unwrap();
        let mut games = db.games().unwrap();
        crate::library::find_programs(&cfg, &db, &mut games, &[], false, |_| {}).unwrap();
        // (read by a Steam-Fan that didn't know packed games: read again, though nothing changed)
        let mut old = db.groups().unwrap();
        for g in old.values_mut() {
            g.form = 0;
            g.games.iter_mut().for_each(|g| g.packed = false);
        }
        db.save_groups(&old).unwrap();
        assert!(!crate::library::refresh(&cfg, &mut db, false, |_| {}).unwrap().read.is_empty());
        let packed = |n: &str| db.games().unwrap().into_iter().find(|g| g.name == n).unwrap();
        assert!(packed("Zelda 1").packed && packed("Broken").packed && !packed("Zelda 1 open").packed);
        let g = packed("Zelda 1");
        crate::library::install(&cfg, &db, &g, &Cancel::default(), &mut |_| {}).unwrap();
        assert!(g.local_path(&cfg).join("hidden.7z").exists());
    }

    #[test]
    fn an_archive_in_parts() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_CACHE_HOME", t.path().join("cache"));
        assert_eq!((part_number("a.part01.rar"), part_number("a.7z.002"), part_number("a.rar"), part_number("v1.002"), part_number("a.zip")), (Some(1), Some(2), None, None, None));
        assert_eq!(tidy_name(Path::new("Sonic World.part1.rar")), "Sonic World");
        assert_eq!(tidy_name(Path::new("Sonic World.7z.001")), "Sonic World");
        let cfg = cfg_at(t.path());
        let d = t.path().join("Sonic World");
        fs::create_dir_all(&d).unwrap();
        let mut x = 88172645463325252u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        };
        let noise: Vec<u8> = (0..300_000).map(|_| next()).collect();
        fs::write(t.path().join("sonic.exe"), &noise).unwrap();
        if !seven(&["a", "-v100k", "Sonic World/game.7z", "sonic.exe"], t.path()) {
            return;
        }
        assert!(d.join("game.7z.002").exists());
        assert!(inspect(&cfg, &d.join("game.7z.002")).unwrap_err().to_string().contains("give the first part"));
        assert_eq!(all_parts(&d.join("game.7z.001")).len(), fs::read_dir(&d).unwrap().count());
        // the first part, and the folder with all of them
        for (from, name) in [(d.join("game.7z.001"), "One"), (d.clone(), "Two")] {
            let (dst, ..) = put(&cfg, &from, Kind::Fan, "Sonic", name, "").unwrap();
            assert_eq!(inside(&dst), ["sonic.exe"]);
            assert_eq!(fs::read(dst.join("sonic.exe")).unwrap(), noise);
        }
        // packed again in a zip: they come out, and none of the parts stays
        let z = t.path().join("all.zip");
        let parts: Vec<(String, Vec<u8>)> = inside(&d).into_iter().map(|n| (n.clone(), fs::read(d.join(&n)).unwrap())).collect();
        zip_of(&z, &parts.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect::<Vec<_>>());
        let (dst, ..) = put(&cfg, &z, Kind::Fan, "Sonic", "Three", "").unwrap();
        assert_eq!(inside(&dst), ["sonic.exe"]);
    }

    #[test]
    fn nothing_gets_out_of_its_folder() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("secret"), b"mine").unwrap();
        let p = t.path().join("bad.zip");
        let mut z = zip::ZipWriter::new(fs::File::create(&p).unwrap());
        let o: zip::write::SimpleFileOptions = Default::default();
        z.start_file("Game/game.exe", o).unwrap();
        z.write_all(b"MZ").unwrap();
        z.start_file("../../escaped.txt", o).unwrap();
        z.write_all(b"x").unwrap();
        z.add_symlink("Game/out", t.path().join("secret").to_string_lossy(), o).unwrap();
        z.add_symlink("Game/in", "game.exe", o).unwrap();
        z.finish().unwrap();
        let u = unpack(&p).unwrap();
        assert!(u.join("game.exe").exists());
        #[cfg(unix)]
        assert!(!u.join("out").is_symlink() && u.join("in").is_symlink());
        assert!(!t.path().join("escaped.txt").exists() && !u.dirs[0].parent().unwrap().parent().unwrap().join("escaped.txt").exists());
        // more than the list says
        let mut cb = |_: &Progress| {};
        let mut w = Watch { dir: t.path(), total: 1000, cb: &mut cb, last: std::time::Instant::now() };
        assert!(w.at(1000).is_ok());
        assert!(w.at(400 << 20).unwrap_err().to_string().contains("more comes out"));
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
        let m = place_with(&Config::default(), &a, &dst, Kind::Fan, "", Some(incoming.clone()), &Cancel::default(), &mut |s| said.push(s.to_string()), &mut |_| {}).unwrap();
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
        w.tick().unwrap();
        w.tick().unwrap(); // not again so soon
        assert_eq!(got, [(300, 1000)]);
    }

    #[test]
    fn zip_dates() {
        let t = zip_time(2025, 12, 15, 10, 30, 0).unwrap();
        assert_eq!(t.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 1765794600);
        assert!(zip_time(1979, 1, 1, 0, 0, 0).is_none());
    }
}
