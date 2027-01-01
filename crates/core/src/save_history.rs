//! Earlier saves of a game, to go back to: a save can be broken by the game itself, or be the
//! wrong one (played over, another PC's). Only the newest used to be kept.
//!
//! Before a save on the shelf is replaced, the ones there are kept as they were, in
//! `save-history/…/<when>/`: a hard link to each file, which costs nothing as long as nothing
//! changes, since a new save always takes the place of the old file and never writes into it.
//! The last `KEEP` of each game stay. The server does this by itself as saves arrive, so it
//! doesn't matter how old the Steam-Fan on a PC is.
//!
//! An emulator keeps the saves of all its games in one place: there every save folder has a
//! history of its own, and a game's page shows the folders that are its own.
//!
//! Only saves count: no shaders, logs or caches, and no settings when there's anything else.

use crate::config::Config;
use crate::db::Db;
use crate::emulators::{self, not_data};
use crate::shelf::{Game, Kind};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What a server that keeps them says it knows.
pub const FEATURE: &str = "save-history";
/// Their folder on the shelf.
pub const FOLDER: &str = "save-history";
/// This many are kept of each game (of each save folder, with an emulator).
pub const KEEP: usize = 10;
/// Bigger than any save (as in `remote`).
const BIG: u64 = 64 << 20;
/// In each kept save: when it was saved.
const NOTE: &str = ".steam-fan-save.json";
/// Beside them: which one the game's save is now, after going back.
const BACK: &str = ".back.json";

/// One earlier save.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Entry {
    /// Names it when going back. "": the save the shelf has now.
    pub key: String,
    /// When it was saved (seconds since 1970).
    pub at: i64,
    pub files: usize,
    pub size: u64,
    /// The one gone back to, and not played on since.
    pub now: bool,
    /// Which of the game's save folders, when an emulator keeps several for it.
    pub part: String,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct State {
    /// The save on the shelf now.
    pub now: Option<Entry>,
    /// Earlier ones, the newest first.
    pub items: Vec<Entry>,
    /// How many are kept.
    pub keep: usize,
    /// Why there are none to show ("": there just are none yet).
    pub why: String,
}

/// What going back changed in the save area (paths in there).
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Changed {
    pub put: Vec<String>,
    /// Files that came after that save: they aren't in the area any more.
    pub gone: Vec<String>,
    pub at: i64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Default)]
struct Note {
    at: i64,
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct Back {
    key: String,
    /// The date its files got then: they had to be newer than what every PC has.
    date: i64,
    at: i64,
}

/// Saves that belong together, and where their history is.
struct Unit {
    /// The save area (`Game::save_path`, an emulator's data).
    area: PathBuf,
    /// Only what's below this in there: a folder, or one file ("": all of it).
    under: String,
    store: PathBuf,
    whose: Whose,
    /// Files in the area that are no saves: mods a guest added to its copy of the game.
    not: HashSet<String>,
}

enum Whose {
    /// A fan game, a non-Steam game or a recomp, by itself in its area.
    Program(Kind),
    /// What's beside an emulator game: `games/<its folder>/`, and by name in the emulator's own.
    Rom { folder: String, stem: String },
    /// A save folder of an emulator.
    Emulator,
}

#[derive(Clone, PartialEq, Debug)]
struct File {
    rel: String,
    size: u64,
    date: i64,
}

// ---------------------------------------------------------------- what is a save

fn parts(rel: &str) -> Vec<&str> {
    rel.split('/').filter(|c| !c.is_empty()).collect()
}

/// Never a save, whatever the game: caches, logs, half a file, mods, Windows' own things. Nor what
/// a recomp makes of itself: copies of its saves (Tears of the Kingdom), the last buttons pressed
/// (Bayonetta 3).
fn never(kind: Kind, rel: &str) -> bool {
    let inside = rel.split_once('/').map_or(rel, |(_, r)| r);
    let p = parts(inside);
    not_data(Path::new(inside))
        || (kind == Kind::Recomp && (crate::recomps::never_saves(Path::new(inside)) || inside.ends_with(".rec") || p.iter().any(|c| c.to_lowercase().starts_with("pipeline") || ["spirv", "save-backup"].contains(c))))
        || p.first().is_some_and(|f| f.eq_ignore_ascii_case("mods"))
        || p.iter().any(|c| ["temp", "microsoft", "__pycache__", "dxvk"].contains(&c.to_lowercase().as_str()))
}

/// Settings: they change every time a game is played, and going back to an earlier save isn't
/// meant to undo them. (Some small games save in an .ini: those have nothing else, see `files`.)
fn settings(kind: Kind, rel: &str) -> bool {
    const NAMES: [&str; 12] = ["config", "settings", "setting", "options", "preferences", "prefs", "launcher", "controls", "keybinds", "input", "imgui", "window"];
    let name = parts(rel).pop().unwrap_or_default().to_lowercase();
    let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
    let ini = ["ini", "cfg", "conf", "toml"].contains(&ext);
    // (`Saved/Config/WindowsNoEditor/Engine.ini`)
    let among = ini && parts(rel).iter().any(|c| c.eq_ignore_ascii_case("config"));
    (ini && kind == Kind::Recomp) || among || ext == "txt" || NAMES.iter().any(|n| stem == *n || (stem.contains(n) && (ini || ["json", "xml", "yml", "yaml"].contains(&ext))))
}

/// The save folder a file in an emulator's data belongs to (a memory card is one by itself).
/// None: it's no save.
fn emulator_unit(emu: &str, rel: &str) -> Option<String> {
    let p = parts(rel);
    if p.iter().any(|c| c.ends_with(".steam-fan-part")) {
        return None;
    }
    // up to and with `more` parts after this row of folders
    let after = |row: &[&str], more: usize| -> Option<String> {
        let i = p.windows(row.len()).position(|w| w.iter().zip(row).all(|(a, b)| a.eq_ignore_ascii_case(b)))?;
        let end = i + row.len() + more;
        (p.len() > end).then(|| p[..end].join("/"))
    };
    let file = |row: &[&str]| after(row, 0).map(|_| p.join("/"));
    match emu {
        "ryujinx" => after(&["bis", "user", "save"], 1),
        "cemu" => after(&["usr", "save"], 2).filter(|u| !u.contains("/save/system/")),
        "dolphin" => after(&["Wii", "title"], 2).or_else(|| file(&["GC"])).filter(|_| !p.contains(&"content")),
        "azahar" => after(&["title"], 2),
        "ppsspp" => after(&["PSP", "SAVEDATA"], 1),
        "rpcs3" => after(&["savedata"], 1),
        "duckstation" | "pcsx2" => file(&["memcards"]),
        "mgba" | "melonds" => {
            let e = p.last()?.rsplit_once('.')?.1.to_lowercase();
            ["sav", "srm", "dsv"].contains(&e.as_str()).then(|| p.join("/"))
        }
        _ => None,
    }
}

/// Is this file of an emulator's data (its path in there) a save?
pub(crate) fn emulator_save(emu: &str, rel: &Path) -> bool {
    emulator_unit(emu, &rel.to_string_lossy().replace('\\', "/")).is_some()
}

/// Every save folder (or memory card) in an emulator's data. Only looks where they can be: the
/// rest is thousands of files (installed updates, texture packs, shaders).
fn emulator_units(emu: &str, area: &Path) -> BTreeSet<String> {
    let elsewhere: &[&str] = match emu {
        "cemu" => &["title", "sys", "graphicPacks", "gameProfiles", "resources", "memorySearcher"],
        "ryujinx" => &["system", "games", "sdcard", "mods", "profiles"],
        "dolphin" => &["content", "Load", "Maps", "ResourcePacks", "ScreenShots", "Dump", "StateSaves", "Styles", "Themes"],
        _ => &[],
    };
    let mut found = BTreeSet::new();
    let mut left = vec![area.to_path_buf()];
    while let Some(dir) = left.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let (p, name) = (e.path(), e.file_name());
            let Ok(rel) = p.strip_prefix(area).map(|r| r.to_string_lossy().replace('\\', "/")) else { continue };
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_file() {
                found.extend(emulator_unit(emu, &rel));
            } else if kind.is_dir() {
                // (Dolphin's `Wii/title` is where its saves are)
                let skip = elsewhere.iter().any(|s| name.eq_ignore_ascii_case(s)) || not_data(Path::new(&name));
                match emulator_unit(emu, &format!("{rel}/x")).filter(|u| *u == rel) {
                    Some(u) => _ = found.insert(u),
                    None if !skip => left.push(p),
                    None => {}
                }
            }
        }
    }
    found
}

impl Unit {
    /// The saves in the area now. Settings only when there's nothing else.
    fn files(&self) -> Result<Vec<File>> {
        let top = self.area.join(&self.under);
        if !top.exists() {
            return Ok(vec![]);
        }
        let rel = |p: &Path| p.strip_prefix(&self.area).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        let (mut saves, mut others) = (vec![], vec![]);
        // (whole folders of prepared shaders aren't even looked into: thousands of files)
        let look = |e: &walkdir::DirEntry| !e.file_type().is_dir() || e.depth() == 0 || self.may_hold(&rel(e.path()));
        for e in walkdir::WalkDir::new(&top).follow_links(false).into_iter().filter_entry(look) {
            let e = e?;
            if !e.file_type().is_file() {
                continue;
            }
            let rel = rel(e.path());
            let m = e.metadata()?;
            if m.len() > BIG || !self.takes(&rel) {
                continue;
            }
            let f = File { size: m.len(), date: crate::transfer::date(e.path()).unwrap_or(0), rel };
            if matches!(self.whose, Whose::Program(k) if settings(k, &f.rel)) { &mut others } else { &mut saves }.push(f);
        }
        let mut l = if saves.is_empty() { others } else { saves };
        l.sort_by(|a, b| a.rel.cmp(&b.rel));
        Ok(l)
    }

    /// Can there be saves in this folder?
    fn may_hold(&self, rel: &str) -> bool {
        match &self.whose {
            Whose::Program(k) => !rel.contains('/') || !never(*k, rel),
            Whose::Rom { folder, .. } => {
                let first = parts(rel).first().copied().unwrap_or_default().to_string();
                first.parse::<u32>().is_ok() || folder.starts_with(rel) || rel.starts_with(folder.as_str())
            }
            Whose::Emulator => true,
        }
    }

    /// Is this file one of its saves (or settings)?
    fn takes(&self, rel: &str) -> bool {
        if rel.ends_with(".steam-fan-part") || self.not.contains(rel) {
            return false;
        }
        match &self.whose {
            Whose::Program(k) => !never(*k, rel),
            Whose::Rom { folder, stem } => {
                let name = parts(rel).pop().unwrap_or_default().to_string();
                let beside = rel.strip_prefix(folder.as_str()).is_some_and(|r| r.starts_with('/')) && crate::saves::named_like_a_save(Path::new(rel));
                let own = parts(rel).first().is_some_and(|f| f.parse::<u32>().is_ok()) && name.strip_prefix(stem.as_str()).is_some_and(|r| r.starts_with(['.', '_']));
                beside || own
            }
            Whose::Emulator => true,
        }
    }

    /// A file's name in the ones kept: without the game's folder, which may get another name.
    fn stored(&self, rel: &str) -> String {
        match &self.whose {
            Whose::Rom { folder, .. } => rel.strip_prefix(folder.as_str()).filter(|r| r.starts_with('/')).map_or(rel.to_string(), |r| format!("beside{r}")),
            _ => rel.to_string(),
        }
    }

    /// The files of one that's kept, by where they go in the area.
    fn listed(&self, dir: &Path) -> Result<Vec<File>> {
        let mut l = vec![];
        for e in walkdir::WalkDir::new(dir) {
            let e = e?;
            let name = e.path().strip_prefix(dir)?.to_string_lossy().replace('\\', "/");
            if e.file_type().is_file() && name != NOTE {
                let rel = match (&self.whose, name.strip_prefix("beside/")) {
                    (Whose::Rom { folder, .. }, Some(r)) => format!("{folder}/{r}"),
                    _ => name,
                };
                l.push(File { size: e.metadata()?.len(), date: crate::transfer::date(e.path()).unwrap_or(0), rel });
            }
        }
        l.sort_by(|a, b| a.rel.cmp(&b.rel));
        Ok(l)
    }

    /// The ones kept, the oldest first: (folder, when it was saved).
    fn kept(&self) -> Vec<(PathBuf, i64)> {
        let mut l: Vec<PathBuf> = fs::read_dir(&self.store).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join(NOTE).is_file()).collect();
        l.sort();
        l.into_iter().map(|p| (read::<Note>(&p.join(NOTE)).map_or(0, |n| n.at), p)).map(|(at, p)| (p, at)).collect()
    }

    fn back(&self) -> Option<Back> {
        read(&self.store.join(BACK))
    }

    /// Is what's in the area now an earlier save, gone back to and not played on since?
    fn went_back(&self, files: &[File]) -> Option<Back> {
        let b = self.back()?;
        (newest(files) == b.date && self.store.join(&b.key).is_dir()).then_some(b)
    }

    /// Keep the saves in the area as they are now. False: they already are, or there are none.
    /// `spare`: this one isn't cleared away.
    fn keep(&self, spare: Option<&str>) -> Result<bool> {
        let files = self.files()?;
        if files.is_empty() || self.went_back(&files).is_some() {
            return Ok(false);
        }
        let kept = self.kept();
        if kept.last().is_some_and(|(dir, _)| self.listed(dir).is_ok_and(|l| l == files)) {
            return Ok(false);
        }
        fs::create_dir_all(&self.store)?;
        // by when it was kept, so clocks that differ between PCs can't mix up the order
        let last: u128 = kept.last().and_then(|(p, _)| p.file_name()?.to_str()?.parse().ok()).unwrap_or(0);
        let n = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis()).max(last + 1);
        let new = self.store.join(format!(".{n}.new"));
        let r = (|| {
            for f in &files {
                let (from, to) = (self.area.join(&f.rel), new.join(self.stored(&f.rel)));
                fs::create_dir_all(to.parent().unwrap())?;
                // (a network share may not take hard links)
                if fs::hard_link(&from, &to).is_err() {
                    crate::transfer::copy_one(&from, &to)?;
                }
            }
            fs::write(new.join(NOTE), serde_json::to_vec(&Note { at: newest(&files) })?)?;
            fs::rename(&new, self.store.join(n.to_string()))?;
            anyhow::Ok(())
        })();
        if r.is_err() {
            let _ = fs::remove_dir_all(&new);
        }
        r.with_context(|| format!("the earlier save in {} couldn't be kept", self.area.display()))?;
        let kept = self.kept();
        for (dir, _) in kept.iter().take(kept.len().saturating_sub(KEEP)) {
            if spare.is_none_or(|s| dir.file_name().is_some_and(|f| f != s)) {
                let _ = fs::remove_dir_all(dir);
            }
        }
        Ok(true)
    }

    /// Put an earlier save in the area's place. What's there now is kept first, so this can be
    /// undone the same way. `shipped`: the game's own copy of a file it came with. One of those that
    /// only changed after that save goes back to how it came.
    fn go_back(&self, key: &str, shipped: &dyn Fn(&str) -> Result<Option<PathBuf>>) -> Result<Changed> {
        let (dir, at) = self.kept().into_iter().find(|(p, _)| p.file_name().is_some_and(|f| f == key)).context("that save isn't kept any more")?;
        let want = self.listed(&dir)?;
        self.keep(Some(key))?;
        let now = self.files()?;
        // newer than what every PC has, or a PC would bring its own back
        let date = newest(&now).max(newest(&want)) + 1;
        let set = fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(date.max(0) as u64));
        let mut put: Vec<(String, PathBuf)> = want.iter().map(|f| (f.rel.clone(), dir.join(self.stored(&f.rel)))).collect();
        let mut gone = vec![];
        for f in now.iter().filter(|f| !want.iter().any(|w| w.rel == f.rel)) {
            match shipped(&f.rel).context("nothing was changed")? {
                Some(own) => put.push((f.rel.clone(), own)),
                None => gone.push(f.rel.clone()),
            }
        }
        // all of them beside their places first: a full disk changes nothing then
        let tmp = |rel: &str| {
            let p = self.area.join(rel);
            p.with_file_name(format!(".{}.steam-fan-part", p.file_name().unwrap_or_default().to_string_lossy()))
        };
        let ready = put.iter().try_for_each(|(rel, from)| {
            let t = tmp(rel);
            fs::create_dir_all(t.parent().unwrap())?;
            crate::transfer::copy_one(from, &t)?;
            fs::File::options().write(true).open(&t)?.set_times(set)?;
            anyhow::Ok(())
        });
        if let Err(e) = ready {
            for (rel, _) in &put {
                let _ = fs::remove_file(tmp(rel));
            }
            return Err(e.context("nothing was changed"));
        }
        for (rel, _) in &put {
            fs::rename(tmp(rel), self.area.join(rel))?;
        }
        for rel in &gone {
            fs::remove_file(self.area.join(rel))?;
        }
        fs::write(self.store.join(BACK), serde_json::to_vec(&Back { key: key.to_string(), date, at })?)?;
        Ok(Changed { put: put.into_iter().map(|p| p.0).collect(), gone, at })
    }

    fn state(&self) -> (Option<Entry>, Vec<Entry>) {
        let name = parts(&self.under).pop().unwrap_or_default();
        let files = self.files().unwrap_or_default();
        let back = self.went_back(&files);
        let entry = |key: String, at: i64, l: &[File]| Entry { key, at, files: l.len(), size: l.iter().map(|f| f.size).sum(), now: false, part: name.to_string() };
        let now = (!files.is_empty()).then(|| entry(String::new(), back.as_ref().map_or(newest(&files), |b| b.at), &files));
        let mut items = vec![];
        for (dir, at) in self.kept().into_iter().rev() {
            let Ok(l) = self.listed(&dir) else { continue };
            let id = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let is_now = back.as_ref().is_some_and(|b| b.key == id);
            // (what the shelf has now, kept already: nothing to go back to)
            if l == files {
                continue;
            }
            items.push(Entry { now: is_now, ..entry(if self.under.is_empty() { id } else { format!("{}/{id}", self.under) }, at, &l) });
        }
        (now, items)
    }
}

fn read<T: serde::de::DeserializeOwned>(p: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

fn newest(l: &[File]) -> i64 {
    l.iter().map(|f| f.date).max().unwrap_or(0)
}

// ---------------------------------------------------------------- whose saves they are

/// Where a game's own are, laid out like its extras.
fn dir(cfg: &Config, g: &Game) -> PathBuf {
    let d = cfg.shelf().join(FOLDER).join(g.kind.folder());
    if g.kind == Kind::Rom { d.join(&g.system).join(&g.rel) } else { d.join(&g.rel) }
}

/// The save area on the shelf (with a server only the server gets to this).
fn area(cfg: &Config, g: &Game) -> PathBuf {
    let here = Config { servers: vec![], ..cfg.clone() };
    g.save_path(&here)
}

fn own_unit(cfg: &Config, g: &Game) -> Unit {
    let whose = match g.kind {
        Kind::Rom => Whose::Rom {
            folder: format!("games/{}", g.rel),
            stem: Path::new(if g.program.is_empty() { &g.rel } else { &g.program }).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        },
        k => Whose::Program(k),
    };
    let not = if cfg.own { crate::mods::files_added(cfg, g) } else { HashSet::new() };
    Unit { area: area(cfg, g), under: String::new(), store: dir(cfg, g), whose, not }
}

fn emu_unit(cfg: &Config, emu: &str, os: &str, unit: &str) -> Unit {
    Unit {
        area: emulators::shelf_data(cfg, emu, os),
        under: unit.to_string(),
        store: cfg.shelf().join(FOLDER).join("emulators").join(emu).join(os).join(unit),
        whose: Whose::Emulator,
        not: HashSet::new(),
    }
}

/// A console game's id as its emulator writes it: what its save folder is called.
fn console_id(cfg: &Config, g: &Game, emu: &str) -> Option<String> {
    // (the games themselves aren't on a guest's own small shelf: its copies are on its PC)
    let at = if cfg.own { g.local_path(cfg) } else { g.shelf_path(cfg) };
    let rom = if at.is_file() { at } else { at.join(&g.program) };
    match emu {
        "cemu" => crate::extras::wiiu::game_id(&rom).map(|i| format!("{i:016x}")),
        "ryujinx" => crate::switch_updates::about(&rom).id.map(|i| format!("{:016x}", crate::switch_updates::base(i))),
        "dolphin" => disc_id(&rom),
        _ => None,
    }
}

/// The four letters of a GameCube or Wii disc (`RMGP`).
fn disc_id(rom: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let at = match rom.extension()?.to_string_lossy().to_lowercase().as_str() {
        "iso" | "gcm" => 0,
        "wbfs" => 0x200,
        "rvz" | "wia" => 0x58,
        "ciso" => 0x8000,
        _ => return None,
    };
    let mut f = fs::File::open(rom).ok()?;
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = [0u8; 4];
    f.read_exact(&mut b).ok()?;
    b.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()).then(|| String::from_utf8_lossy(&b).into_owned())
}

/// Does this save folder of an emulator belong to the game with this id?
fn belongs(emu: &str, area: &Path, unit: &str, id: &str) -> bool {
    let p = parts(unit);
    match emu {
        "cemu" => p.len() >= 2 && format!("{}{}", p[p.len() - 2], p[p.len() - 1]).eq_ignore_ascii_case(id),
        "ryujinx" => ["ExtraData0", "ExtraData1"].iter().any(|n| {
            let whose = fs::read(area.join(unit).join(n)).ok().and_then(|b| Some(u64::from_le_bytes(b.get(..8)?.try_into().ok()?)));
            whose.is_some_and(|w| format!("{w:016x}") == id)
        }),
        "dolphin" => {
            let hex: String = id.bytes().map(|b| format!("{b:02x}")).collect();
            let last = p.last().copied().unwrap_or_default();
            // (a save on a memory card kept as files: `01-GALE-SuperSmashBros0110290334.gci`)
            last.eq_ignore_ascii_case(&hex) || (last.to_lowercase().ends_with(".gci") && last.contains(&format!("-{id}-")))
        }
        _ => false,
    }
}

/// A game's own, and with an emulator the save folders that are this game's.
fn units(cfg: &Config, g: &Game, os: &str) -> Result<Vec<Unit>> {
    if g.kind == Kind::Steam {
        bail!("Steam keeps the saves of its games itself");
    }
    if !["linux", "windows", "macos"].contains(&os) {
        bail!("no PC has the system {os:?}");
    }
    let Some(d) = (g.kind == Kind::Rom).then(|| crate::launch::rom_emulator(cfg, g)).flatten() else {
        return Ok(vec![own_unit(cfg, g)]);
    };
    let mut l = vec![own_unit(cfg, g)];
    let Some(id) = console_id(cfg, g, d.id) else {
        return Ok(l);
    };
    let area = emulators::shelf_data(cfg, d.id, os);
    let found = emulator_units(d.id, &area);
    l.extend(found.iter().filter(|u| belongs(d.id, &area, u, &id)).map(|u| emu_unit(cfg, d.id, os, u)));
    Ok(l)
}

// ---------------------------------------------------------------- keeping

/// One at a time: files of one save may arrive side by side, and none may take its place before
/// the ones there are kept.
static CHANGING: Mutex<()> = Mutex::new(());

/// Files that arrive together are one save: only what was there before the first is kept.
fn first_of(store: &Path, batch: &str) -> bool {
    static LAST: Mutex<Option<HashMap<PathBuf, (String, Instant)>>> = Mutex::new(None);
    let mut l = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let l = l.get_or_insert_with(HashMap::new);
    l.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(3600));
    let same = l.get(store).is_some_and(|(b, t)| b == batch && (!batch.is_empty() || t.elapsed() < Duration::from_secs(60)));
    l.insert(store.to_path_buf(), (batch.to_string(), Instant::now()));
    !same
}

/// Before the file `rel` of a save area is replaced (`id`: a game's, or an emulator's data).
/// `batch`: the same for all files a PC sends at one go ("": an older Steam-Fan, by the clock).
/// Never stops a save from being kept: what goes wrong is only told.
pub fn before(cfg: &Config, id: &str, game: impl FnOnce() -> Result<Game>, rel: &str, batch: &str) {
    let r = (|| {
        let unit = match emulators::parse_remote_id(id) {
            Some((emu, os)) => match emulator_unit(emu, rel) {
                Some(u) => emu_unit(cfg, emu, os, &u),
                None => return Ok(false),
            },
            None => own_unit(cfg, &game()?),
        };
        if !unit.takes(rel) {
            return Ok(false);
        }
        let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        if !first_of(&unit.store, batch) {
            return Ok(false);
        }
        unit.keep(None)
    })();
    if let Err(e) = r {
        eprintln!("{id}: {e:#}");
    }
}

/// The same without a server: this PC is about to write to the shelf's save area itself.
pub fn before_backup(cfg: &Config, g: &Game) {
    if let Err(e) = own_unit(cfg, g).keep(None) {
        eprintln!("{}: {e:#}", g.id);
    }
}

/// And before it copies what's newer in an emulator's data (`from`) to the shelf (`name` in there).
pub fn before_emulator(cfg: &Config, emu: &str, os: &str, from: &Path, name: &str) {
    let to = emulators::shelf_data(cfg, emu, os).join(name);
    let mut units = BTreeSet::new();
    for e in walkdir::WalkDir::new(from).into_iter().flatten().filter(|e| e.file_type().is_file()) {
        let Ok(rel) = e.path().strip_prefix(from) else { continue };
        if crate::transfer::date(e.path()) > crate::transfer::date(&to.join(rel)) {
            units.extend(emulator_unit(emu, &Path::new(name).join(rel).to_string_lossy().replace('\\', "/")));
        }
    }
    for u in units {
        if let Err(e) = emu_unit(cfg, emu, os, &u).keep(None) {
            eprintln!("{emu}: {e:#}");
        }
    }
}

/// They go along when a game is moved or renamed.
pub(crate) fn carry(cfg: &Config, g: &Game, to: &Game) -> Result<()> {
    let (a, b) = (dir(cfg, g), dir(cfg, to));
    if a.exists() && a != b && b.exists() && !b.starts_with(&a) {
        crate::trash::merge(&a, &b);
        return Ok(());
    }
    crate::library::move_path(&a, &b)
}

// ---------------------------------------------------------------- on the shelf

/// `os`: the system of the PC that asks (an emulator's data is kept for each).
pub fn on_shelf(cfg: &Config, g: &Game, os: &str) -> Result<State> {
    let mut s = State { keep: KEEP, ..Default::default() };
    for u in units(cfg, g, os)? {
        let (now, items) = u.state();
        if now.as_ref().map(|n| n.at) > s.now.as_ref().map(|n| n.at) {
            s.now = now;
        }
        s.items.extend(items);
    }
    s.items.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.key.cmp(&a.key)));
    // which folder it is only matters when there are more
    if s.now.iter().chain(&s.items).map(|i| &i.part).collect::<BTreeSet<_>>().len() < 2 {
        s.now.iter_mut().chain(s.items.iter_mut()).for_each(|i| i.part.clear());
    }
    let emu = (g.kind == Kind::Rom).then(|| crate::launch::rom_emulator(cfg, g)).flatten();
    let known = |d: &emulators::Def| ["mgba", "melonds"].contains(&d.id) || console_id(cfg, g, d.id).is_some();
    if let Some(d) = emu.filter(|d| s.now.is_none() && s.items.is_empty() && !known(d)) {
        s.why = format!("{} keeps the saves of its games together, and they can't be told apart yet", d.name);
    }
    Ok(s)
}

/// Go back, on the shelf.
pub fn back_on_shelf(cfg: &Config, g: &Game, os: &str, key: &str) -> Result<Changed> {
    let original = g.shelf_path(cfg);
    back(cfg, g, os, key, &|r| Ok(Some(if original.is_file() { original.clone() } else { original.join(r) }).filter(|p| p.is_file() && p.ends_with(r))))
}

/// Go back, on a guest's PC. The game as it came is on the server only.
fn back_on_this_pc(cfg: &Config, g: &Game, key: &str) -> Result<Changed> {
    let tmp = crate::config::data_dir().join("tmp").join(format!("as-it-came-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let files = std::cell::OnceCell::new();
    let r = back(&cfg.mine(), g, emulators::this_os(), key, &|r| {
        if files.get().is_none() {
            let _ = files.set(crate::remote::manifest(cfg, g)?.files);
        }
        let Some(f) = files.get().into_iter().flatten().find(|f| f.path == r) else { return Ok(None) };
        let to = tmp.join(r);
        fs::create_dir_all(to.parent().context("no folder")?)?;
        crate::remote::one_file(cfg, g, f, &to)?;
        Ok(Some(to))
    });
    let _ = fs::remove_dir_all(&tmp);
    r
}

/// `came`: a file of the game as it came, by its place in there (None: it isn't one of its own).
fn back(cfg: &Config, g: &Game, os: &str, key: &str, came: &dyn Fn(&str) -> Result<Option<PathBuf>>) -> Result<Changed> {
    let (under, id) = key.rsplit_once('/').unwrap_or(("", key));
    let unit = units(cfg, g, os)?.into_iter().find(|u| u.under == under).context("that save isn't kept any more")?;
    let shipped = |rel: &str| match rel.strip_prefix("game/").filter(|_| g.kind != Kind::Rom) {
        Some(r) => came(r),
        None => Ok(None),
    };
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    unit.go_back(id, &shipped)
}

// ---------------------------------------------------------------- on a PC

fn ready(cfg: &Config, g: &Game) -> Result<()> {
    if g.kind == Kind::Steam {
        bail!("Steam keeps the saves of its games itself");
    }
    // (a guest's are on its own PC)
    if !cfg.shelf_online() && !cfg.guest() {
        bail!("the shelf isn't reachable");
    }
    Ok(())
}

/// For the game's page. None: this kind of game has none.
pub fn look(cfg: &Config, g: &Game) -> Option<State> {
    if g.kind == Kind::Steam {
        return None;
    }
    let r = ready(cfg, g).and_then(|_| if cfg.guest() { on_shelf(&cfg.mine(), g, emulators::this_os()) } else if cfg.server_mode() { crate::remote::save_history(cfg, g) } else { on_shelf(cfg, g, emulators::this_os()) });
    Some(r.unwrap_or_else(|e| State { why: format!("{e:#}"), keep: KEEP, ..Default::default() }))
}

/// Go back to an earlier save: on the shelf, and in this PC's copy of the game. The save it has
/// now is kept first. Returns when the one it went back to was saved.
pub fn go_back(cfg: &Config, db: &Db, g: &Game, key: &str) -> Result<i64> {
    ready(cfg, g)?;
    let local = g.local_path(cfg);
    let here = local.exists();
    let emu = (g.kind == Kind::Rom).then(|| crate::launch::rom_emulator(cfg, g)).flatten();
    let busy = |d: &Path| d.exists() && crate::launch::game_running(d);
    if busy(&local) || emu.is_some_and(|d| busy(&emulators::local_dir(cfg, d.id))) {
        bail!("{} seems to be running; close it first", emu.map_or(g.name.as_str(), |d| d.name));
    }
    // what this PC has and the shelf doesn't is the save it has now: it has to be kept too
    let data = emu.and_then(|d| Some((d, emulators::here(cfg, d)?)));
    if let Some((d, ready)) = &data {
        emulators::push_data(cfg, d, ready).context("nothing was changed: the save on this PC couldn't be sent to the shelf first")?;
    }
    if here {
        crate::saves::backup(cfg, g).context("nothing was changed: the save on this PC couldn't be sent to the shelf first")?;
    }
    let c = if cfg.guest() {
        back_on_this_pc(cfg, g, key)?
    } else if cfg.server_mode() {
        let c = crate::remote::save_back(cfg, g, key)?;
        crate::remote::pull_saves(cfg, g)?;
        c
    } else {
        back_on_shelf(cfg, g, emulators::this_os(), key)?
    };
    // a key with a name in front is one of the emulator's save folders
    if key.contains('/') {
        if let Some((d, ready)) = &data {
            emulators::pull_data(cfg, d, ready)?;
            for rel in &c.gone {
                emulators::forget(cfg, d, ready, rel);
            }
        }
    } else {
        crate::saves::put_back(cfg, g, &c.put, &c.gone)?;
    }
    db.log(&g.id, "went back to an earlier save");
    Ok(c.at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::Platform;

    fn game(kind: Kind, system: &str, rel: &str, program: &str) -> Game {
        Game {
            id: Game::make_id(kind, system, rel),
            kind,
            rel: rel.into(),
            system: system.into(),
            name: rel.into(),
            version: String::new(),
            group: String::new(),
            program: program.into(),
            platform: Platform::Linux,
            appid: 0,
            buildid: String::new(),
            installdir: String::new(),
            size: 0,
            built: 0, packed: false,
        }
    }

    fn config(t: &Path) -> Config {
        let text = |d: &str| t.join(d).to_string_lossy().into_owned();
        fs::create_dir_all(t.join("shelf/fangames")).unwrap();
        Config { shelf: text("shelf"), fan_local: text("fan"), nonsteam_local: text("other"), recomp_local: text("recomps"), rom_local: text("roms"), steam_root: text("steam"), ..Default::default() }
    }

    fn put(p: &Path, text: &str, at: i64) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        // like every save that arrives: a new file in the place of the old one
        let tmp = p.with_extension("tmp");
        fs::write(&tmp, text).unwrap();
        fs::File::options().write(true).open(&tmp).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(at as u64)).unwrap();
        fs::rename(tmp, p).unwrap();
    }

    fn text(p: &Path) -> String {
        fs::read_to_string(p).unwrap_or_else(|_| "-".into())
    }

    fn dates(s: &State) -> Vec<i64> {
        s.items.iter().map(|i| i.at).collect()
    }

    /// Play, break the save, go back, undo that, play on: with the shelf in reach of this PC.
    #[test]
    fn back_to_an_earlier_save() {
        let t = tempfile::tempdir().unwrap();
        let cfg = config(t.path());
        let db = Db::open(&t.path().join("db")).unwrap();
        let g = game(Kind::Recomp, "", "Mario/U", "run");
        let (own, pc) = (g.shelf_path(&cfg), g.local_path(&cfg));
        for d in [&own, &pc] {
            put(&d.join("run"), "program", 1_000);
            put(&d.join("start.sav"), "as it came", 1_000);
        }
        let play = |save: &str, at: i64| {
            put(&pc.join("save/file1"), save, at);
            put(&pc.join("settings.ini"), &format!("volume={at}"), at);
            put(&pc.join("cache/a.bin"), save, at);
            crate::saves::backup(&cfg, &g).unwrap();
        };
        play("world 1", 5_000);
        let s = on_shelf(&cfg, &g, "linux").unwrap();
        assert_eq!((s.now.as_ref().unwrap().at, s.items.len()), (5_000, 0), "the first save has none before it");
        play("world 2", 6_000);
        put(&pc.join("save/file2"), "a second file", 7_000);
        put(&pc.join("start.sav"), "changed", 7_000);
        play("broken", 7_000);
        let s = on_shelf(&cfg, &g, "linux").unwrap();
        assert_eq!((s.now.as_ref().unwrap().at, dates(&s)), (7_000, vec![6_000, 5_000]));
        assert_eq!((s.items[0].files, s.items[0].size), (1, 7), "no settings, no cache");

        // a session that only changed settings keeps nothing new
        put(&pc.join("settings.ini"), "volume=max", 7_500);
        for _ in 0..3 {
            crate::saves::backup(&cfg, &g).unwrap();
        }
        assert_eq!(dates(&on_shelf(&cfg, &g, "linux").unwrap()), [6_000, 5_000]);

        assert_eq!(go_back(&cfg, &db, &g, &s.items[0].key).unwrap(), 6_000);
        for d in [pc.clone(), g.save_path(&cfg).join("game")] {
            assert_eq!(text(&d.join("save/file1")), "world 2");
            assert!(!d.join("save/file2").exists(), "it came later");
            assert_eq!(text(&d.join("start.sav")), "as it came");
            assert_eq!(text(&d.join("settings.ini")), "volume=max", "settings stay");
        }
        assert_eq!(text(&pc.join("cache/a.bin")), "broken");
        let s = on_shelf(&cfg, &g, "linux").unwrap();
        assert_eq!((s.now.as_ref().unwrap().at, dates(&s)), (6_000, vec![7_000, 6_000, 5_000]), "the broken one is kept too");
        assert_eq!(s.items.iter().map(|i| i.now).collect::<Vec<_>>(), [false, true, false]);

        // nothing changed since: the next backup changes nothing either
        crate::saves::backup(&cfg, &g).unwrap();
        assert_eq!(text(&pc.join("save/file1")), "world 2");
        assert_eq!(on_shelf(&cfg, &g, "linux").unwrap().items.len(), 3);

        // and it can be undone
        go_back(&cfg, &db, &g, &s.items[0].key).unwrap();
        assert_eq!((text(&pc.join("save/file1")), text(&pc.join("save/file2")), text(&pc.join("start.sav"))), ("broken".into(), "a second file".into(), "changed".into()));
        go_back(&cfg, &db, &g, &s.items[1].key).unwrap();
        play("world 3", 9_000);
        let s = on_shelf(&cfg, &g, "linux").unwrap();
        assert_eq!((s.now.unwrap().at, dates(&s_items(&s.items)), text(&pc.join("save/file1"))), (9_000, vec![7_000, 6_000, 5_000], "world 3".into()));
        assert!(go_back(&cfg, &db, &g, "../../x").is_err());
    }

    fn s_items(l: &[Entry]) -> State {
        State { items: l.to_vec(), ..Default::default() }
    }

    #[test]
    fn the_last_ten_stay_and_go_along() {
        let t = tempfile::tempdir().unwrap();
        let cfg = config(t.path());
        let (g, to) = (game(Kind::Fan, "", "Sonic", "s.exe"), game(Kind::Fan, "", "Fast/Sonic 1", "s.exe"));
        let save = area(&cfg, &g).join("prefix/AppData/Roaming/Sonic/save.dat");
        for n in 1..=15 {
            put(&save, &format!("{n}"), n * 1_000);
            before(&cfg, &g.id, || Ok(g.clone()), "prefix/AppData/Roaming/Sonic/save.dat", &n.to_string());
        }
        put(&save, "16", 16_000);
        let s = on_shelf(&cfg, &g, "linux").unwrap();
        assert_eq!(dates(&s), (6..=15).rev().map(|n| n * 1_000).collect::<Vec<_>>());
        // the oldest of them isn't cleared away by going back to it
        let c = back_on_shelf(&cfg, &g, "linux", &s.items[9].key).unwrap();
        assert_eq!((c.at, text(&save)), (6_000, "6".into()));
        crate::library::move_path(&area(&cfg, &g), &area(&cfg, &to)).unwrap();
        carry(&cfg, &g, &to).unwrap();
        assert!(on_shelf(&cfg, &g, "linux").unwrap().items.is_empty());
        let s = on_shelf(&cfg, &to, "linux").unwrap();
        assert_eq!((s.now.unwrap().at, s.items[0].at), (6_000, 16_000));
    }

    /// Files sent at one go are one save, also from a Steam-Fan that doesn't say so.
    #[test]
    fn files_that_arrive_together_are_one_save() {
        let t = tempfile::tempdir().unwrap();
        let cfg = config(t.path());
        for (n, batch) in ["77", ""].iter().enumerate() {
            let g = game(Kind::NonSteam, "", &format!("Game {n}"), "g.exe");
            let at = area(&cfg, &g).join("game");
            put(&at.join("a.sav"), "old a", 1_000);
            put(&at.join("b.sav"), "old b", 1_000);
            for f in ["a.sav", "b.sav"] {
                before(&cfg, &g.id, || Ok(g.clone()), &format!("game/{f}"), batch);
                put(&at.join(f), "new", 2_000);
            }
            let s = on_shelf(&cfg, &g, "linux").unwrap();
            assert_eq!((s.items.len(), s.items[0].files), (1, 2));
            back_on_shelf(&cfg, &g, "linux", &s.items[0].key).unwrap();
            assert_eq!((text(&at.join("a.sav")), text(&at.join("b.sav"))), ("old a".into(), "old b".into()));
        }
    }

    #[test]
    fn what_counts_as_a_save() {
        for (kind, rel, not, setting) in [
            (Kind::Recomp, "data/save/Main.sav", false, false),
            (Kind::Recomp, "data/config.toml", false, true),
            (Kind::Recomp, "data/shader_cache/x.bin", true, false),
            (Kind::Recomp, "data/pipelines/x.bin", true, false),
            (Kind::Recomp, "game/profile/save-backup/20261227/slot_00/progress.sav", true, false),
            (Kind::Recomp, "game/build/run/input_last.rec", true, false),
            (Kind::Fan, "prefix/AppData/Local/dxvk/a.dxvk.bin", true, false),
            (Kind::Fan, "prefix/AppData/Local/Adv/Saved/Config/WindowsNoEditor/Engine.ini", false, true),
            (Kind::Fan, "game/save.ini", false, false),
            (Kind::Fan, "game/Settings.ini", false, true),
            (Kind::Fan, "game/mods/a/b.lua", true, false),
            (Kind::Fan, "prefix/AppData/Local/Microsoft/x.dat", true, false),
            (Kind::Fan, "prefix/AppData/Local/Game/save01.dat", false, false),
            (Kind::Fan, "prefix/AppData/Local/Game/output_log.txt", false, true),
        ] {
            assert_eq!(never(kind, rel), not, "{rel}");
            if !not {
                assert_eq!(settings(kind, rel), setting, "{rel}");
            }
        }
        for (emu, rel, unit) in [
            ("ryujinx", "Ryujinx/bis/user/save/0000000000000003/0/save.dat", Some("Ryujinx/bis/user/save/0000000000000003")),
            ("ryujinx", "Ryujinx/bis/system/Contents/registered/x.nca", None),
            ("ryujinx", "Ryujinx/bis/user/save/stray", None),
            ("cemu", ".local/share/Cemu/mlc01/usr/save/00050000/101c9500/user/80000001/a.sav", Some(".local/share/Cemu/mlc01/usr/save/00050000/101c9500")),
            ("cemu", ".local/share/Cemu/mlc01/usr/save/system/act/80000001/account.dat", None),
            ("dolphin", "Wii/title/00010000/524d4750/data/save.bin", Some("Wii/title/00010000/524d4750")),
            ("dolphin", "GC/USA/Card A/01-GALE-Smash.gci", Some("GC/USA/Card A/01-GALE-Smash.gci")),
            ("ppsspp", "PSP/SAVEDATA/ULUS10041S0/DATA.BIN", Some("PSP/SAVEDATA/ULUS10041S0")),
            ("rpcs3", "dev_hdd0/home/00000001/savedata/BLUS1/PARAM.SFO", Some("dev_hdd0/home/00000001/savedata/BLUS1")),
            ("duckstation", "memcards/shared_card_1.mcd", Some("memcards/shared_card_1.mcd")),
        ] {
            assert_eq!(emulator_unit(emu, rel).as_deref(), unit, "{emu} {rel}");
        }
    }

    /// Two games of one emulator: going back in one leaves the other alone.
    #[test]
    fn each_game_of_an_emulator_has_its_own() {
        let t = tempfile::tempdir().unwrap();
        let mut cfg = config(t.path());
        cfg.emulators.retain(|e| e.system != "SWITCH");
        cfg.emulators.push(crate::config::Emulator { system: "SWITCH".into(), uses: "ryujinx".into(), ..Default::default() });
        let id = "emu:ryujinx:linux";
        let data = emulators::shelf_data(&cfg, "ryujinx", "linux");
        let g = game(Kind::Rom, "SWITCH", "Deluxe [0100EA80032EA000]", "Deluxe [0100EA80032EA000].nsp");
        put(&g.shelf_path(&cfg).join(&g.program), "PFS0", 1_000);
        for (n, title) in [(1, 0x0100_ea80_032e_a000u64), (2, 0x0100_0000_0001_0000)] {
            let f = data.join(format!("Ryujinx/bis/user/save/000000000000000{n}"));
            fs::create_dir_all(&f).unwrap();
            fs::write(f.join("ExtraData0"), title.to_le_bytes()).unwrap();
            fs::File::open(f.join("ExtraData0")).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(500)).unwrap();
            for (at, save) in [(1_000, "first"), (2_000, "second")] {
                let rel = format!("Ryujinx/bis/user/save/000000000000000{n}/0/save.dat");
                before(&cfg, id, || bail!("no game"), &rel, &at.to_string());
                put(&data.join(&rel), save, at);
            }
        }
        let s = on_shelf(&cfg, &g, "linux").unwrap();
        // (each arrived while there was one before it: the note about whose it is, then the first)
        assert_eq!((s.now.as_ref().unwrap().at, dates(&s)), (2_000, vec![1_000, 500]), "{s:?}");
        assert!(s.items.iter().all(|i| i.part.is_empty()), "only one folder is this game's");
        let c = back_on_shelf(&cfg, &g, "linux", &s.items[0].key).unwrap();
        assert!(c.put.contains(&"Ryujinx/bis/user/save/0000000000000001/0/save.dat".to_string()));
        let save = |n: u8| text(&data.join(format!("Ryujinx/bis/user/save/000000000000000{n}/0/save.dat")));
        assert_eq!((save(1), save(2)), ("first".into(), "second".into()));
        assert!(on_shelf(&cfg, &g, "linux/../..").is_err());
    }

    /// A save beside the game's file, and the game gets another name.
    #[test]
    fn a_save_beside_the_game_follows_its_name() {
        let t = tempfile::tempdir().unwrap();
        let cfg = config(t.path());
        let (g, to) = (game(Kind::Rom, "GBA", "Zelda", "zelda.gba"), game(Kind::Rom, "GBA", "Old/Zelda 1", "zelda.gba"));
        let sav = |g: &Game| crate::saves::kept(&cfg, g).join("zelda.sav");
        for (at, text) in [(1_000, "one"), (2_000, "two")] {
            before(&cfg, &g.id, || Ok(g.clone()), "games/Zelda/zelda.sav", text);
            put(&sav(&g), text, at);
        }
        put(&crate::saves::kept(&cfg, &game(Kind::Rom, "GBA", "Zelda 2", "z2.gba")).join("z2.sav"), "another game's", 3_000);
        crate::library::move_path(&crate::saves::kept(&cfg, &g), &crate::saves::kept(&cfg, &to)).unwrap();
        carry(&cfg, &g, &to).unwrap();
        let s = on_shelf(&cfg, &to, "linux").unwrap();
        assert_eq!((s.now.unwrap().at, dates(&s_items(&s.items))), (2_000, vec![1_000]));
        let c = back_on_shelf(&cfg, &to, "linux", &s.items[0].key).unwrap();
        assert_eq!((c.put, c.gone, text(&sav(&to))), (vec!["games/Old/Zelda 1/zelda.sav".to_string()], vec![], "one".into()));
        assert!(!sav(&g).exists());
    }

    /// And with that emulator on this PC: only that game's save changes in there.
    #[cfg(target_os = "linux")]
    #[test]
    fn back_in_an_emulator_on_this_pc() {
        let t = tempfile::tempdir().unwrap();
        let mut cfg = config(t.path());
        cfg.emulators.retain(|e| e.system != "SWITCH");
        cfg.emulators.push(crate::config::Emulator { system: "SWITCH".into(), uses: "ryujinx".into(), ..Default::default() });
        let db = Db::open(&t.path().join("db")).unwrap();
        let g = game(Kind::Rom, "SWITCH", "Deluxe [0100EA80032EA000]", "Deluxe [0100EA80032EA000].nsp");
        for d in [g.shelf_path(&cfg), g.local_path(&cfg)] {
            put(&d.join(&g.program), "PFS0", 1_000);
        }
        let d = emulators::def("ryujinx").unwrap();
        let here = emulators::local_dir(&cfg, "ryujinx");
        put(&here.join("Ryujinx"), "program", 1_000);
        let ready = emulators::here(&cfg, d).unwrap();
        let saves = ready.data[0].0.join("bis/user/save");
        for (n, title) in [(1, 0x0100_ea80_032e_a000u64), (2, 0x0100_0000_0001_0000)] {
            let f = saves.join(format!("{n:016}/ExtraData0"));
            put(&f, "", 500);
            fs::write(&f, title.to_le_bytes()).unwrap();
        }
        for (at, text) in [(5_000_000_000, "first"), (5_000_001_000, "second")] {
            for n in [1, 2] {
                put(&saves.join(format!("{n:016}/0/save.dat")), text, at);
            }
            if text == "second" {
                put(&saves.join(format!("{:016}/0/later.dat", 1)), "came later", at);
            }
            emulators::push_data(&cfg, d, &ready).unwrap();
        }
        let s = look(&cfg, &g).unwrap();
        assert_eq!((s.now.as_ref().unwrap().at, dates(&s), s.why.as_str()), (5_000_001_000, vec![5_000_000_000], ""), "{s:?}");
        assert_eq!(go_back(&cfg, &db, &g, &s.items[0].key).unwrap(), 5_000_000_000);
        let read = |f: &str| text(&saves.join(f));
        assert_eq!((read("0000000000000001/0/save.dat"), read("0000000000000001/0/later.dat"), read("0000000000000002/0/save.dat")), ("first".into(), "-".into(), "second".into()));
        // what's sent the next time changes nothing, and it can be undone
        emulators::push_data(&cfg, d, &ready).unwrap();
        let s = look(&cfg, &g).unwrap();
        assert_eq!((s.now.as_ref().unwrap().at, dates(&s)), (5_000_000_000, vec![5_000_001_000, 5_000_000_000]));
        go_back(&cfg, &db, &g, &s.items[0].key).unwrap();
        assert_eq!((read("0000000000000001/0/save.dat"), read("0000000000000001/0/later.dat")), ("second".into(), "came later".into()));
    }

    /// Which saves of an emulator are found for real games (only looks): `STEAM_FAN_SHELF`, and
    /// `STEAM_FAN_GAMES`, a file with the games of a snapshot.
    #[test]
    #[ignore]
    fn real_emulator_saves() {
        let cfg = Config { shelf: std::env::var("STEAM_FAN_SHELF").unwrap(), ..Default::default() };
        let games: Vec<Game> = serde_json::from_slice(&fs::read(std::env::var("STEAM_FAN_GAMES").unwrap()).unwrap()).unwrap();
        for g in games.iter().filter(|g| g.kind == Kind::Rom) {
            let Some(d) = crate::launch::rom_emulator(&cfg, g) else {
                println!("{}: no emulator", g.id);
                continue;
            };
            let t = Instant::now();
            let id = console_id(&cfg, g, d.id);
            let s = on_shelf(&cfg, g, "linux").unwrap();
            println!("{} ({}): id {id:?}, now {:?}, {} ms {}", g.id, d.id, s.now.map(|n| (n.files, n.size, n.part)), t.elapsed().as_millis(), s.why);
        }
    }

    /// What counts in real save areas (only looks): `STEAM_FAN_SAVES=<…/server-saves>`.
    #[test]
    #[ignore]
    fn real_saves() {
        let top = PathBuf::from(std::env::var("STEAM_FAN_SAVES").unwrap());
        let mut areas = vec![];
        for (kind, name) in [(Kind::Recomp, "recomps"), (Kind::Fan, "fangames"), (Kind::NonSteam, "nonsteam")] {
            for e in walkdir::WalkDir::new(top.join(name)).max_depth(5).into_iter().filter_entry(|e| !e.path().parent().is_some_and(|p| p.join("game").is_dir() || p.join("data").is_dir())).flatten() {
                if e.file_type().is_dir() && ["game", "data", "prefix"].iter().any(|d| e.path().join(d).is_dir()) {
                    areas.push((kind, e.into_path()));
                }
            }
        }
        for (kind, area) in areas {
            let t = Instant::now();
            let l = Unit { area: area.clone(), under: String::new(), store: "/nowhere".into(), whose: Whose::Program(kind), not: HashSet::new() }.files().unwrap();
            println!("{} — {} files, {}, {} ms", area.strip_prefix(&top).unwrap().display(), l.len(), crate::transfer::human(l.iter().map(|f| f.size).sum()), t.elapsed().as_millis());
            let mut big: Vec<&File> = l.iter().collect();
            big.sort_by_key(|f| std::cmp::Reverse(f.size));
            for f in big.iter().take(6) {
                println!("      {:>9}  {}", crate::transfer::human(f.size), f.rel);
            }
        }
    }
}
