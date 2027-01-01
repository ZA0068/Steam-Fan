//! A game's Extras: files kept with it that it doesn't use as it is now. The console game a
//! recomp was built from, updates newer than the recomp can take, DLC, patches, manuals.
//!
//! They're on the shelf only, in `extras/<kind>/<the game's folder>/<Updates, DLC, …>/`: beside
//! the games and not in them, so they never come to a PC with the game, and a new version of the
//! game never touches them. A PC gets one when it's asked for. Like saves they go along when the
//! game is moved or renamed, and stay when it's taken off the shelf.
//!
//! (The updates and DLC an emulator uses are something else: `extras`.)

use crate::config::Config;
use crate::db::Db;
use crate::shelf::{self, Game, Kind};
use crate::switch_updates::{about, base, is_update};
use crate::transfer::{self, human, Cancel, Progress};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

/// What a server that keeps them says it knows.
pub const FEATURE: &str = "kept-files";
/// Their folder on the shelf.
pub const FOLDER: &str = "extras";
/// How a PC asks the server for one of their files: `kept:<the game's id>`.
pub const REMOTE: &str = "kept:";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// The game as it was sold.
    Game,
    Update,
    Dlc,
    Patch,
    Other,
}

impl Place {
    pub const ALL: [Place; 5] = [Place::Game, Place::Update, Place::Dlc, Place::Patch, Place::Other];
    /// Its folder, which is also what it's called on the game's page.
    pub fn folder(self) -> &'static str {
        match self {
            Place::Game => "Game files",
            Place::Update => "Updates",
            Place::Dlc => "DLC",
            Place::Patch => "Patches",
            Place::Other => "Other",
        }
    }
    /// `updates`, `Update`, `game files`, … "": None, it's worked out from the file.
    pub fn parse(s: &str) -> Result<Option<Place>> {
        let s = s.trim().to_lowercase();
        if s.is_empty() {
            return Ok(None);
        }
        let hit = Place::ALL.into_iter().find(|p| {
            let f = p.folder().to_lowercase();
            s == f || s == format!("{p:?}").to_lowercase()
        });
        hit.map(Some).with_context(|| format!("{s:?} isn't one of: {}", Place::ALL.map(Place::folder).join(", ")))
    }
}

/// One file, or one folder with all that's in it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Item {
    /// `Updates/<name>`
    pub key: String,
    pub place: Place,
    pub name: String,
    pub size: u64,
    pub files: usize,
    pub folder: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct State {
    pub items: Vec<Item>,
    /// Room left on the shelf.
    pub free: Option<u64>,
    /// Their folder, for opening it when this PC reaches the shelf ("": it isn't there).
    pub at: String,
    /// Why they can't be asked for now ("": they were).
    pub why: String,
}

/// A file of one, by its path below the game's extras.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Part {
    pub path: String,
    pub size: u64,
    pub mtime: i64,
}

/// Where a game's are on the shelf.
pub fn dir(cfg: &Config, g: &Game) -> PathBuf {
    let d = cfg.shelf().join(FOLDER).join(g.kind.folder());
    match g.kind {
        Kind::Rom => d.join(&g.system).join(&g.rel),
        _ => d.join(&g.rel),
    }
}

fn can(g: &Game) -> Result<()> {
    if g.kind == Kind::Steam {
        bail!("Steam games are kept by Steam: they have no extras here");
    }
    Ok(())
}

// ---------------------------------------------------------------- what kind of file it is

const GAMES: [&str; 28] = [
    "nsp", "nsz", "xci", "xcz", "nup", "wua", "wud", "wux", "wbfs", "rvz", "iso", "gcm", "ciso", "chd", "cue", "cso", "3ds", "cia", "cci", "nds", "gba", "gb", "gbc", "z64", "n64", "v64", "sfc", "pkg",
];
const PATCHES: [&str; 9] = ["ips", "bps", "ups", "xdelta", "xdelta3", "vcdiff", "ppf", "pchtxt", "patch"];

/// By a Switch file's id (in its name, or on its list of contents), or its name.
fn guess_file(p: &Path) -> (Place, bool) {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let ext = Path::new(&name).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    if matches!(ext.as_str(), "nsp" | "nsz" | "xci" | "xcz") {
        if let Some(id) = about(p).id {
            let place = if is_update(id) {
                Place::Update
            } else if id == base(id) {
                Place::Game
            } else {
                Place::Dlc
            };
            return (place, true);
        }
    }
    let place = by_words(&name).unwrap_or(if PATCHES.contains(&ext.as_str()) {
        Place::Patch
    } else if GAMES.contains(&ext.as_str()) {
        Place::Game
    } else {
        Place::Other
    });
    (place, false)
}

fn by_words(name: &str) -> Option<Place> {
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    let has = |w: &[&str]| words.iter().any(|x| w.contains(x));
    if has(&["update", "updates", "upd"]) {
        Some(Place::Update)
    } else if has(&["dlc", "dlcs", "addon", "addons"]) || name.contains("add-on") || name.contains("expansion pass") || name.contains("season pass") {
        Some(Place::Dlc)
    } else if has(&["patch", "patches", "hotfix"]) {
        Some(Place::Patch)
    } else {
        None
    }
}

/// Where a file or a folder goes when nobody said.
pub fn guess(p: &Path) -> Place {
    if !p.is_dir() {
        return guess_file(p).0;
    }
    let mut files: Vec<(u64, PathBuf)> = walkdir::WalkDir::new(p).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| (e.metadata().map_or(0, |m| m.len()), e.into_path())).collect();
    files.sort_by(|a, b| b.cmp(a));
    // sure of all its console files, and they're the same thing: that's what the folder is
    let sure: Vec<Place> = files.iter().map(|(_, f)| guess_file(f)).filter(|(_, sure)| *sure).map(|(k, _)| k).collect();
    if let Some(first) = sure.first() {
        if sure.iter().all(|k| k == first) {
            return *first;
        }
    }
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    by_words(&name).unwrap_or_else(|| files.first().map_or(Place::Other, |(_, f)| guess_file(f).0))
}

// ---------------------------------------------------------------- the shelf's part

/// One change at a time.
static CHANGING: Mutex<()> = Mutex::new(());

/// What isn't anybody's file: what file browsers leave behind.
fn litter(name: &str) -> bool {
    crate::trash::LITTER.contains(&name)
}

/// The files of an item: its own, or all that's in its folder.
fn files_of(root: &Path, key: &str) -> Vec<Part> {
    walkdir::WalkDir::new(root.join(key))
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| !litter(&e.file_name().to_string_lossy()))
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some(Part { path: e.path().strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/"), size: m.len(), mtime: transfer::secs(&m) })
        })
        .collect()
}

/// `Updates/<name>`, and nothing that leads anywhere else.
fn split_key(key: &str) -> Result<(Place, &str)> {
    let bad = || format!("{key:?} isn't one of its extras");
    let (folder, name) = key.split_once('/').with_context(bad)?;
    let place = Place::ALL.into_iter().find(|p| p.folder() == folder).with_context(bad)?;
    if name.contains(['/', '\\']) || name.starts_with('.') || !matches!(Path::new(name).components().collect::<Vec<_>>()[..], [Component::Normal(_)]) {
        bail!(bad());
    }
    Ok((place, name))
}

fn there(cfg: &Config, g: &Game, key: &str) -> Result<PathBuf> {
    split_key(key)?;
    let p = dir(cfg, g).join(key);
    if !p.exists() {
        bail!("{key} isn't in {}'s extras any more", g.full_name());
    }
    Ok(p)
}

/// A game's extras on the shelf.
pub fn on_shelf(cfg: &Config, g: &Game) -> Result<State> {
    can(g)?;
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let root = dir(cfg, g);
    let mut items = vec![];
    for place in Place::ALL {
        let Ok(list) = fs::read_dir(root.join(place.folder())) else { continue };
        for e in list.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || litter(&name) {
                continue;
            }
            let key = format!("{}/{name}", place.folder());
            let files = files_of(&root, &key);
            items.push(Item { place, name, size: files.iter().map(|f| f.size).sum(), files: files.len(), folder: e.path().is_dir(), key });
        }
    }
    items.sort_by(|a, b| a.place.cmp(&b.place).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(State { items, free: transfer::free_space(&cfg.shelf()), at: String::new(), why: String::new() })
}

/// The game was moved or renamed: they go along. What a game of the new name left there stays,
/// beside them.
pub(crate) fn carry(cfg: &Config, old: &Game, new: &Game) -> Result<()> {
    along(&cfg.shelf().join(FOLDER), &dir(cfg, old), &dir(cfg, new))
}

/// What's kept beside the games in `top` follows its game: `a` becomes `b`.
pub(crate) fn along(top: &Path, a: &Path, b: &Path) -> Result<()> {
    if !a.exists() || a == b {
        return Ok(());
    }
    if b.exists() {
        crate::trash::merge(a, b);
    } else {
        crate::library::move_path(a, b)?;
    }
    tidy(top, a);
    Ok(())
}

/// No empty folders left behind where `a` was, up to `top`.
pub(crate) fn tidy(top: &Path, a: &Path) {
    let empty: Vec<PathBuf> = walkdir::WalkDir::new(a).contents_first(true).into_iter().flatten().filter(|e| e.file_type().is_dir()).map(|e| e.into_path()).collect();
    for d in empty {
        let _ = fs::remove_dir(d);
    }
    let mut up = a.parent();
    while let Some(d) = up.filter(|d| d.starts_with(top) && *d != top) {
        if fs::remove_dir(d).is_err() {
            break;
        }
        up = d.parent();
    }
}

/// The files of one, for a PC that wants it.
pub fn parts(cfg: &Config, g: &Game, key: &str) -> Result<Vec<Part>> {
    there(cfg, g, key)?;
    Ok(files_of(&dir(cfg, g), key))
}

/// The name it gets on the shelf.
fn shelf_name(p: &Path) -> Result<String> {
    let name = p.file_name().map(|n| shelf::safe_name(&n.to_string_lossy()).replace('/', "-")).unwrap_or_default();
    if name.is_empty() || name.starts_with('.') || litter(&name) {
        bail!("{} can't be kept under that name", p.display());
    }
    Ok(name)
}

/// Is there one of this name already? A second one never takes its place by itself.
fn not_twice(st: &State, g: &Game, name: &str) -> Result<()> {
    match st.items.iter().find(|i| i.name.to_lowercase() == name.to_lowercase()) {
        Some(i) => bail!("{} is in {}'s extras already ({}, {}). Remove that one first, or give this one another name", i.name, g.full_name(), i.place.folder(), human(i.size)),
        None => Ok(()),
    }
}

/// Put what arrived in `from` (one file, or one folder) with the game.
pub fn put(cfg: &Config, g: &Game, from: &Path, place: Place) -> Result<String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = fs::read_dir(from)?.flatten();
    let (Some(one), None) = (all.next(), all.next()) else { bail!("one file or one folder at a time") };
    let name = shelf_name(&one.path())?;
    not_twice(&on_shelf(cfg, g)?, g, &name)?;
    let to = dir(cfg, g).join(place.folder()).join(&name);
    crate::library::move_path(&one.path(), &to)?;
    Ok(format!("{name} is in {}'s extras, under {}", g.full_name(), place.folder()))
}

/// Take one out, into the shelf's trash.
pub fn take(cfg: &Config, g: &Game, key: &str) -> Result<String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let at = there(cfg, g, key)?;
    let (_, name) = split_key(key)?;
    crate::trash::put_kept(cfg, g, name, &at)?;
    Ok(format!("{name} is in the shelf's trash for {} days (Settings > Trash puts it back)", crate::trash::KEEP_DAYS))
}

/// Out of the trash again. The game may have been moved since; when it's gone, the file goes
/// back to where it was.
pub(crate) fn give_back(cfg: &Config, g: Option<&Game>, was: &str, item: &Path) -> Result<()> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut last = was.rsplitn(3, '/');
    let (Some(name), Some(folder)) = (last.next(), last.next()) else { bail!("its place in the trash's notes isn't on the shelf") };
    let key = format!("{folder}/{name}");
    split_key(&key)?;
    let to = match g {
        Some(g) => dir(cfg, g).join(&key),
        None => cfg.shelf().join(was),
    };
    if to.exists() {
        bail!("there's one called {name} again: remove or rename that one first");
    }
    crate::library::move_path(item, &to)
}

/// It's something else than it was sorted under.
pub fn sort(cfg: &Config, g: &Game, key: &str, place: Place) -> Result<String> {
    can(g)?;
    if cfg.server_mode() {
        return crate::remote::kept_sort(cfg, g, key, place);
    }
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let at = there(cfg, g, key)?;
    let (_, name) = split_key(key)?;
    let to = dir(cfg, g).join(place.folder()).join(name);
    if to != at {
        if to.exists() {
            bail!("there's one called {name} under {} already", place.folder());
        }
        crate::library::move_path(&at, &to)?;
        let _ = fs::remove_dir(at.parent().unwrap());
    }
    Ok(format!("{name} is under {} now", place.folder()))
}

/// Another name for one (its kind stays: `sort` changes that).
pub fn rename(cfg: &Config, db: &Db, g: &Game, key: &str, name: &str) -> Result<String> {
    can(g)?;
    let said = if cfg.server_mode() { crate::remote::kept_rename(cfg, g, key, name)? } else { rename_here(cfg, g, key, name)? };
    db.log(&g.id, &said);
    Ok(said)
}

/// The shelf's part of `rename`.
pub fn rename_here(cfg: &Config, g: &Game, key: &str, name: &str) -> Result<String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let at = there(cfg, g, key)?;
    let (place, old) = split_key(key)?;
    if name.contains(['/', '\\']) {
        bail!("only a name, without a folder");
    }
    let mut new = shelf_name(Path::new(name.trim()))?;
    // (an ending that was left out stays: `update 1.2` for `game.nsp` is `update 1.2.nsp`)
    if at.is_file() {
        let end = |n: &str| Path::new(n).extension().map(|e| e.to_string_lossy().to_lowercase());
        if let Some(e) = Path::new(old).extension().filter(|_| end(&new) != end(old)) {
            new = format!("{new}.{}", e.to_string_lossy());
        }
    }
    if new == old {
        return Ok(format!("{old} has that name already"));
    }
    if !new.eq_ignore_ascii_case(old) {
        not_twice(&on_shelf(cfg, g)?, g, &new)?;
    }
    crate::library::move_path(&at, &dir(cfg, g).join(place.folder()).join(&new))?;
    Ok(format!("{old} is called {new} now"))
}

// ---------------------------------------------------------------- a PC's part

fn state(cfg: &Config, g: &Game) -> Result<State> {
    can(g)?;
    if cfg.server_mode() {
        return crate::remote::kept(cfg, g);
    }
    on_shelf(cfg, g)
}

/// For the game's page. None: this kind of game has none.
pub fn look(cfg: &Config, g: &Game) -> Option<State> {
    can(g).ok()?;
    let mut s = match state(cfg, g) {
        Ok(s) => s,
        // (a server from before guests could see them)
        Err(_) if cfg.guest() => return None,
        Err(e) => State { why: format!("{e:#}"), ..Default::default() },
    };
    let at = dir(cfg, g);
    if !s.items.is_empty() && at.is_dir() {
        s.at = at.to_string_lossy().into_owned();
    }
    Some(s)
}

/// Keep a file or a folder with a game. It's copied: the one given stays where it is.
/// `place`: None, it's worked out.
pub fn add(cfg: &Config, db: &Db, g: &Game, source: &Path, place: Option<Place>, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    if !source.exists() {
        bail!("{} isn't there", source.display());
    }
    let name = shelf_name(source)?;
    let st = state(cfg, g)?;
    not_twice(&st, g, &name)?;
    let files = crate::folder_stream::Sender::one(source, &name)?;
    if files.files() == 0 {
        bail!("{name} is empty");
    }
    let size = files.file_bytes();
    if let Some(free) = st.free.filter(|f| *f < size) {
        bail!("not enough space on the shelf: {name} needs {}, {} free", human(size), human(free));
    }
    let place = place.unwrap_or_else(|| guess(source));
    let msg = if cfg.server_mode() {
        status("sending it to the server");
        crate::remote::kept_send(cfg, g, files, place, cancel, cb)?
    } else {
        status("putting it on the shelf");
        let there = crate::mods::Arriving::new(cfg)?;
        let to = if source.is_dir() { there.dir().join(&name) } else { there.dir().to_path_buf() };
        transfer::copy_tree(source, &to, &|_| false, cancel, cb)?;
        put(cfg, g, there.dir(), place)?
    };
    db.log(&g.id, &msg);
    Ok(msg)
}

pub fn remove(cfg: &Config, db: &Db, g: &Game, key: &str) -> Result<String> {
    can(g)?;
    let msg = if cfg.server_mode() { crate::remote::kept_remove(cfg, g, key)? } else { take(cfg, g, key)? };
    db.log(&g.id, &msg);
    Ok(msg)
}

/// Where one goes on this PC when nobody said.
pub fn downloads() -> PathBuf {
    dirs::download_dir().unwrap_or_else(|| crate::config::home().join("Downloads"))
}

/// Copy one to this PC, into the folder `to`. Returns where it is.
pub fn get(cfg: &Config, g: &Game, key: &str, to: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    can(g)?;
    let (_, name) = split_key(key)?;
    let dst = to.join(name);
    if dst.exists() {
        bail!("{} is there already", dst.display());
    }
    let files = if cfg.server_mode() { crate::remote::kept_parts(cfg, g, key)? } else { parts(cfg, g, key)? };
    let size: u64 = files.iter().map(|f| f.size).sum();
    if let Some(free) = transfer::free_space(to).filter(|f| *f < size) {
        bail!("not enough space: {name} needs {}, {} free", human(size), human(free));
    }
    fs::create_dir_all(to)?;
    if cfg.server_mode() {
        crate::remote::kept_get(cfg, g, key, &files, &dst, cancel, cb)?;
    } else {
        let from = there(cfg, g, key)?;
        transfer::copy_tree(&from, if from.is_dir() { &dst } else { to }, &|_| false, cancel, cb)?;
    }
    Ok(dst)
}

#[cfg(test)]
mod tests;
