//! The Windows version of a game whose own program is for Linux, as most recomps are.
//!
//! Only what's different is kept: the Windows program, its own files, and what was built for it.
//! That's on the shelf in `windows/<kind>/<the game's folder>/`, beside the games and not in them,
//! so a Linux PC never gets it and an update of the Linux version never touches it. The game's
//! files (gigabytes) are there once, and both versions use them.
//!
//! A Windows PC gets both together from Steam-Fan-Server: the game's folder without what's for
//! Linux only (`shared`), and the Windows version's files over it. To it that's one game with a
//! Windows program. It goes along when the game is moved, renamed or thrown away.

use crate::config::Config;
use crate::db::Db;
use crate::integrity::Manifest;
use crate::shelf::{self, Game, Platform};
use crate::transfer::{self, human, Cancel, Progress};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What a server that keeps them says it knows.
pub const FEATURE: &str = "windows-versions";
/// Their folder on the shelf.
pub const FOLDER: &str = "windows";
/// What a PC adds when it asks the server for a game's files (`&system=windows`).
pub const SYSTEM: &str = "windows";
/// What Steam-Fan knows about one, in its folder.
const NOTES: &str = ".steam-fan-windows.json";

static CHANGING: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Notes {
    program: String,
    sums: Manifest,
}

fn notes(dir: &Path) -> Option<Notes> {
    serde_json::from_slice(&fs::read(dir.join(NOTES)).ok()?).ok()
}

fn write_notes(dir: &Path, n: &Notes) -> Result<()> {
    let part = dir.join(format!("{NOTES}.steam-fan-part"));
    fs::write(&part, serde_json::to_vec(n)?)?;
    fs::rename(&part, dir.join(NOTES))?;
    Ok(())
}

// ---------------------------------------------------------------- this PC

/// Is this a PC that Linux programs don't run on? (`STEAM_FAN_SYSTEM=windows`: a Linux PC that gets
/// what a Windows PC would, to try a Windows version through Proton.)
fn not_linux() -> bool {
    !crate::platform::LINUX || std::env::var("STEAM_FAN_SYSTEM").is_ok_and(|v| v == SYSTEM)
}

/// Does this PC take the Windows version of a game? Only from a server: that puts the two together.
pub fn here(cfg: &Config) -> bool {
    not_linux() && cfg.server_mode()
}

/// Can this PC play it, as far as its program goes?
pub fn plays(g: &Game) -> bool {
    !g.program.is_empty() && !(g.platform == Platform::Linux && not_linux())
}

/// Why it can't.
pub const NONE_YET: &str = "the shelf has only its Linux version: a Windows version has to be added first (on its page, on the PC that keeps the shelf)";

// ---------------------------------------------------------------- on the shelf

pub fn dir(cfg: &Config, g: &Game) -> PathBuf {
    cfg.shelf().join(FOLDER).join(g.kind.folder()).join(&g.rel)
}

/// Its program, when the shelf has one. (Put there by hand: found by looking.)
pub fn program(cfg: &Config, g: &Game) -> Option<String> {
    if !g.kind.is_program() || g.platform != Platform::Linux {
        return None;
    }
    let d = dir(cfg, g);
    if !d.is_dir() {
        return None;
    }
    notes(&d).map(|n| n.program).filter(|p| !p.is_empty() && d.join(p).is_file()).or_else(|| pick(&d, &g.shelf_path(cfg), g))
}

/// Its folder, when the shelf has one.
pub fn there(cfg: &Config, g: &Game) -> Option<PathBuf> {
    program(cfg, g).map(|_| dir(cfg, g))
}

/// The checksums of its files.
pub fn sums(dir: &Path) -> Option<Manifest> {
    notes(dir).map(|n| n.sums).filter(|m| !m.is_empty())
}

/// The Windows program in `d`. The game's own description may name it, too: some are for both.
fn pick(d: &Path, game: &Path, g: &Game) -> Option<String> {
    crate::recomps::card(game).and_then(|c| c.program(d)).filter(|p| shelf::is_windows_program(p)).or_else(|| shelf::pick_windows_program(d, &g.name))
}

/// Folders where a Linux version has its programs and tools. Those of a Windows version come with it.
const TOOLS: [&str; 12] = ["usr", "lib", "deps", "tools", "python", "zig", "game-build", "toolchain", "runtime", "prebuilt", "build-linux", "hactool"];

fn top(rel: &str) -> &str {
    rel.split_once('/').map_or("", |(t, _)| t)
}

/// Could this be a program or a library, going by its name? (What's in a console game's files isn't
/// looked at: there are tens of thousands.)
fn maybe_program(rel: &str) -> bool {
    let low = rel.to_lowercase();
    if low.split('/').any(|p| p == "romfs") {
        return false;
    }
    let name = low.rsplit('/').next().unwrap_or(&low);
    name.contains(".so.") || [".so", ".appimage", ".x86_64", ".x86", ".elf", ".bin"].iter().any(|e| name.ends_with(e)) || shelf::no_ending(name)
}

/// A program or library for Linux on a PC? (A console's own programs can have the same format, for
/// another processor. Both versions need those.)
fn for_linux(p: &Path) -> bool {
    use std::io::Read;
    let mut b = [0u8; 20];
    let read = fs::File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok();
    read && &b[..4] == b"\x7fELF" && matches!(u16::from_le_bytes([b[18], b[19]]), 3 | 62)
}

/// Of the files of the game's own folder (`root`), the ones a Windows PC gets too. `over`: the files
/// of the Windows version, which take their place.
pub fn shared<'a>(root: &Path, files: &[&'a str], over: &[&str]) -> HashSet<&'a str> {
    let base = if root.is_file() { root.parent().unwrap_or(root) } else { root };
    let linux: HashSet<&str> = files.iter().filter(|f| maybe_program(f) && for_linux(&base.join(f))).copied().collect();
    let tools: HashSet<&str> = linux.iter().map(|f| top(f)).filter(|t| TOOLS.contains(t)).collect();
    // (on Windows, `Data` and `data` are one folder)
    let over: HashSet<String> = over.iter().map(|f| f.to_lowercase()).collect();
    files.iter().filter(|f| !linux.contains(**f) && !tools.contains(top(f)) && !over.contains(&f.to_lowercase())).copied().collect()
}

/// Is `rel` in the game's own folder, and not for Linux only?
pub(crate) fn is_shared(root: &Path, rel: &str) -> bool {
    let p = root.join(rel);
    p.is_file() && !for_linux(&p)
}

/// The files in there, without a console game's own and the tools.
fn walk(d: &Path) -> impl Iterator<Item = walkdir::DirEntry> {
    walkdir::WalkDir::new(d)
        .max_depth(6)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !(e.file_type().is_dir() && (e.file_name() == "romfs" || (e.depth() == 1 && TOOLS.iter().any(|t| e.file_name() == *t)))))
        .flatten()
        .filter(|e| e.file_type().is_file())
}

fn ends(p: &Path, all: &[&str]) -> bool {
    p.extension().is_some_and(|x| all.iter().any(|a| x.eq_ignore_ascii_case(a)))
}

/// The big pieces the Linux version has built (`data/game/libsuper3d_game.so`), the biggest first.
pub(crate) fn pieces(root: &Path) -> Vec<PathBuf> {
    const BIG: u64 = 20 << 20;
    let size = |e: &walkdir::DirEntry| e.metadata().map_or(0, |m| m.len());
    let mut all: Vec<(u64, PathBuf)> = walk(root)
        .filter(|e| ends(e.path(), &["so"]) && size(e) >= BIG && for_linux(e.path()))
        .filter_map(|e| Some((size(&e), e.path().strip_prefix(root).ok()?.to_path_buf())))
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().map(|(_, p)| p).collect()
}

/// Has the Linux version built a piece that the Windows version (`over`) has nothing like? Its own
/// setup builds that on a Windows PC, once.
fn missing(root: &Path, over: &Path) -> bool {
    let stem = |p: &Path| {
        let s = p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        s.strip_prefix("lib").map(str::to_string).unwrap_or(s)
    };
    let have: HashSet<String> = walk(over).filter(|e| ends(e.path(), &["dll", "so", "exe"])).map(|e| stem(e.path())).collect();
    pieces(root).iter().any(|p| !have.contains(&stem(p)))
}

/// Is what it needs built there? `piece`: the file that says so (inside the game), when known.
pub(crate) fn finished(cfg: &Config, g: &Game, piece: Option<&Path>) -> bool {
    let (root, over) = (g.shelf_path(cfg), dir(cfg, g));
    if let Some(p) = piece {
        if crate::recomps::made_there(&over, p) {
            return true;
        }
        if !is_shared(&root, &p.to_string_lossy()) {
            return false;
        }
    }
    !missing(&root, &over)
}

/// The Windows version on the shelf.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Version {
    pub program: String,
    pub size: u64,
    pub files: usize,
    /// Its program's date (Unix seconds).
    pub built: i64,
    /// It plays right after it's copied to a PC. Otherwise its own setup comes first.
    pub ready: bool,
}

/// For a game's page.
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct State {
    /// None: only the Linux version is there.
    pub version: Option<Version>,
    /// The game itself is for Windows (or isn't one that has versions for systems): nothing to add.
    pub not_needed: bool,
    pub free: Option<u64>,
    /// Why it can't be asked for now ("": it was).
    pub why: String,
}

pub fn on_shelf(cfg: &Config, g: &Game) -> Result<State> {
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let mut st = State { free: transfer::free_space(&cfg.shelf()), not_needed: !g.kind.is_program() || g.platform != Platform::Linux, ..Default::default() };
    if let Some(program) = program(cfg, g) {
        let d = dir(cfg, g);
        let all: Vec<_> = walkdir::WalkDir::new(&d).into_iter().flatten().filter(|e| e.file_type().is_file() && !ours(e.path())).collect();
        st.version = Some(Version {
            size: all.iter().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum(),
            files: all.len(),
            built: transfer::date(&d.join(&program)).unwrap_or(0),
            ready: crate::recomps::on_shelf_windows(cfg, g).map_or_else(|| finished(cfg, g, None), |s| s.finished),
            program,
        });
    }
    Ok(st)
}

fn ours(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(".steam-fan"))
}

/// Put what arrived in `from` with the game, as its Windows version. One that's there already is
/// replaced, but what was built for it stays.
pub fn put(cfg: &Config, g: &Game, from: &Path, mut sums: Manifest) -> Result<String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    needed(g)?;
    let game = g.shelf_path(cfg);
    let program = pick(from, &game, g).with_context(|| no_program(g))?;
    if crate::recomps::knows_more(&game, from, &program) {
        fs::remove_file(from.join(crate::recomps::CARD))?;
        sums.remove(crate::recomps::CARD);
    }
    let to = dir(cfg, g);
    let aside = to.with_file_name(format!("{}.steam-fan-old", to.file_name().context("no name")?.to_string_lossy()));
    if aside.is_dir() {
        // one that was stopped half way: the old one is whole
        if to.exists() {
            fs::remove_dir_all(&to)?;
        }
        fs::rename(&aside, &to)?;
    }
    let old = notes(&to).unwrap_or_default();
    let old_program = self::program(cfg, g).unwrap_or_default();
    let replaced = to.exists();
    if replaced {
        fs::rename(&to, &aside).context("cannot move the old one aside")?;
    }
    let done = crate::library::move_path(from, &to).and_then(|_| {
        if replaced {
            let built = crate::recomps::windows_folder(&aside, &game);
            crate::recomp_update::keep_in(&aside, &to, &old_program, &mut sums, Some(&old.sums), built).context("what was built couldn't be put into the new one")?;
        }
        write_notes(&to, &Notes { program: program.clone(), sums })
    });
    if let Err(e) = done {
        let _ = fs::remove_dir_all(&to);
        if replaced {
            let _ = fs::rename(&aside, &to);
        }
        return Err(e);
    }
    let _ = fs::remove_dir_all(&aside);
    Ok(format!("{} has a Windows version on the shelf ({program}){}", g.full_name(), if finished_now(cfg, g) { "" } else { ". It isn't set up yet: each Windows PC does that at its first start, until one puts the finished game on the shelf" }))
}

fn finished_now(cfg: &Config, g: &Game) -> bool {
    on_shelf(cfg, g).ok().and_then(|s| s.version).is_some_and(|v| v.ready)
}

/// What a Windows PC built for it is in its folder now.
pub(crate) fn built(dir: &Path, new: &Manifest) -> Result<()> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut n = notes(dir).unwrap_or_default();
    n.sums.extend(new.iter().map(|(k, v)| (k.clone(), v.clone())));
    write_notes(dir, &n)
}

fn no_program(g: &Game) -> String {
    format!("there's no Windows program in there: take {}'s download for Windows", g.name)
}

fn needed(g: &Game) -> Result<()> {
    if !g.kind.is_program() {
        bail!("only for games with a program of their own");
    }
    if g.platform != Platform::Linux {
        bail!("{} is a Windows game already: every PC can play it", g.full_name());
    }
    Ok(())
}

/// Take it away, into the shelf's trash. The game itself stays.
pub fn take(cfg: &Config, g: &Game) -> Result<String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let d = there(cfg, g).with_context(|| format!("{} has no Windows version on the shelf", g.full_name()))?;
    crate::trash::put_windows(cfg, g, &d)?;
    crate::kept::tidy(&cfg.shelf().join(FOLDER), &d);
    Ok(format!("{}'s Windows version is in the shelf's trash for {} days (Settings > Trash puts it back)", g.full_name(), crate::trash::KEEP_DAYS))
}

/// Out of the trash again, to the game (which may have been moved since) or where it was.
pub(crate) fn give_back(cfg: &Config, g: Option<&Game>, was: &str, item: &Path) -> Result<()> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let to = g.map_or_else(|| cfg.shelf().join(was), |g| dir(cfg, g));
    if to.exists() {
        bail!("it has a Windows version again: remove that one first");
    }
    crate::library::move_path(item, &to)
}

/// The game was moved or renamed.
pub(crate) fn carry(cfg: &Config, old: &Game, new: &Game) -> Result<()> {
    if old.kind.is_program() && new.kind.is_program() {
        crate::kept::along(&cfg.shelf().join(FOLDER), &dir(cfg, old), &dir(cfg, new))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- a PC's part

/// For a game's page. None: it's no game that could need one.
pub fn look(cfg: &Config, g: &Game) -> Option<State> {
    if !g.kind.is_program() || (g.platform != Platform::Linux && !here(cfg)) {
        return None;
    }
    let st = if cfg.server_mode() { crate::remote::windows(cfg, g) } else { on_shelf(cfg, g) };
    match st {
        Ok(s) => (!s.not_needed).then_some(s),
        // (a game for Windows on a Windows PC: most likely just that)
        Err(e) => (g.platform == Platform::Linux).then(|| State { why: format!("{e:#}"), ..Default::default() }),
    }
}

/// Add a game's Windows version, or replace it: the project's download for Windows (an archive, a
/// folder, or the program alone), or a whole folder where it was set up. Files the game has already
/// aren't sent, nor saves and settings.
#[allow(clippy::too_many_arguments)]
pub fn add(cfg: &Config, db: &mut Db, g: &Game, source: &Path, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let st = if cfg.server_mode() { crate::remote::windows(cfg, g)? } else { on_shelf(cfg, g)? };
    if st.not_needed {
        needed(&Game { platform: Platform::Windows, ..g.clone() })?;
    }
    if !source.exists() {
        bail!("{} isn't there", source.display());
    }
    let unpacked = if crate::import::is_archive(source) {
        status("unpacking on this PC");
        Some(crate::import::unpack_with(source, cancel, cb)?)
    } else {
        None
    };
    let root = unpacked.as_ref().map_or_else(|| source.to_path_buf(), |u| u.root.clone());
    let files = if root.is_file() {
        let name = root.file_name().context("no name")?.to_string_lossy().into_owned();
        if !shelf::is_windows_program(&name) {
            bail!(no_program(g));
        }
        crate::folder_stream::Sender::one(&root, &name)?
    } else {
        if shelf::pick_windows_program(&root, &g.name).is_none() {
            bail!(no_program(g));
        }
        status("looking what the game has already");
        let has: HashMap<String, (u64, i64, Option<String>)> = if cfg.server_mode() {
            crate::remote::own_files(cfg, g)?.into_iter().map(|f| (f.path, (f.size, f.mtime, f.sha256))).collect()
        } else {
            let sums = crate::integrity::read(&crate::integrity::manifest_path(cfg, g)).unwrap_or_default();
            crate::recomp_update::list(&g.shelf_path(cfg))?.into_iter().map(|f| (f.path.clone(), (f.size, f.mtime, sums.get(&f.path).map(|s| s.1.clone())))).collect()
        };
        let same = |rel: &Path| {
            let Some((size, at, sum)) = has.get(&rel.to_string_lossy().replace('\\', "/")) else { return false };
            let p = root.join(rel);
            fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() == *size)
                && (transfer::date(&p) == Some(*at) || sum.as_ref().is_some_and(|s| crate::integrity::hash_file(&p, cancel, &mut |_| {}).is_ok_and(|h| h.eq_ignore_ascii_case(s))))
        };
        let (stays, player) = (crate::recomps::stays_here(&root), crate::recomps::players(&root));
        let skip = |rel: &Path| stays(rel) || player(rel) || crate::integrity::ours(&rel.to_string_lossy().replace('\\', "/")) || same(rel);
        crate::folder_stream::Sender::part(&root, "", &skip)?
    };
    if cancel.is_cancelled() {
        bail!("stopped");
    }
    let size = files.file_bytes();
    if let Some(free) = st.free.filter(|f| *f < size) {
        bail!("not enough space on the shelf: it needs {}, {} free", human(size), human(free));
    }
    let msg = if cfg.server_mode() {
        status("sending it to the server");
        crate::remote::windows_send(cfg, g, files, cancel, cb)?
    } else {
        status("putting it on the shelf");
        let there = crate::mods::Arriving::new(cfg)?;
        let mut files = files;
        let sums = crate::folder_stream::receive(&mut files, there.dir(), cancel, cb)?;
        put(cfg, g, there.dir(), sums)?
    };
    db.log(&g.id, &msg);
    changed(cfg, db);
    Ok(msg)
}

pub fn remove(cfg: &Config, db: &mut Db, g: &Game) -> Result<String> {
    let msg = if cfg.server_mode() { crate::remote::windows_remove(cfg, g)? } else { take(cfg, g)? };
    db.log(&g.id, &msg);
    changed(cfg, db);
    Ok(msg)
}

/// On a Windows PC the game can be played now, or can't any more.
fn changed(cfg: &Config, db: &mut Db) {
    if here(cfg) {
        let _ = crate::remote::refresh(cfg, db);
    }
}

#[cfg(test)]
mod tests;
