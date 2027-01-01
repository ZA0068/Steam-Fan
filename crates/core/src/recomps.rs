//! Recompiled console games ("recomps"): Linux and Windows programs made from a console game.
//! They start like any other game, but build what they need from the player's own copy of the
//! game first, and that's gigabytes of things that aren't saves:
//!
//! * One that comes with a `recomplauncher.json` says there what it builds and where, where its
//!   saves are, and how it's started once it's built. Until then its own launcher is, where the
//!   game's files are chosen.
//! * One that keeps its things outside its own folder is on a list here (`OUTSIDE`).
//!
//! What a PC built can go to the shelf too (`send`), into the game's `data` folder: another PC, or
//! this one later, then gets the finished game, and needs neither the console game nor its keys.

use crate::integrity::Manifest;
use crate::programs::System;
use crate::shelf::Game;
use crate::transfer::{Cancel, Progress};
use crate::{Config, Db};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub(crate) const CARD: &str = "recomplauncher.json";

/// What a recomp's `recomplauncher.json` says. Paths are inside its folder.
#[derive(Debug, Default, PartialEq)]
pub struct Card {
    /// What to start, the likeliest first (its AppImage, or the program itself).
    programs: Vec<String>,
    args: Vec<String>,
    env: Vec<(String, String)>,
    /// The file that's there once it's built. None: nothing has to be built.
    built: Option<PathBuf>,
    /// Saves and settings.
    keep: Vec<PathBuf>,
    /// Only the saves.
    saves: Vec<PathBuf>,
    mods: Vec<PathBuf>,
    /// Its setup, when that's a program with a name of its own (`"steam_fan": {"setup": …}`, for a
    /// card written by hand: many a project's own says nothing about it).
    setup: Option<PathBuf>,
}

/// What tells such programs where their things are. That's so before it's built, too: the setup
/// then finds the game's files that came with it, and builds next to them.
const ROOTS: [&str; 5] = [NX_ROOT, "LARECOMP_DATA_ROOT", "SAVAGEWIND_DATA_ROOT", "ODYSSEY_DATA_ROOT", "RECOMPLAUNCHER_DATA"];

/// `{install}/data/user/save` → `data/user/save`. None: it's somewhere else.
fn inside(s: &str) -> Option<PathBuf> {
    let p = Path::new(s.strip_prefix("{install}")?.trim_start_matches('/'));
    (p.components().next().is_some() && p.components().all(|c| matches!(c, Component::Normal(_)))).then(|| p.to_path_buf())
}

/// What some cards leave out: the recomp's repository, the file that's there once it's built (in the
/// build folder its settings name), and where its mods are.
const LEFT_OUT: &[(&str, &str, &str)] = &[("Coaltergeist/Brothership-Recomp", "build/libnxgame.so", "{config}/brothership-recomp/mods")];

/// What the player has of a recomp that keeps it in its own folder, though its card names a folder
/// of the user's: its repository, and where. Inhale (Kirby and the Forgotten Land) started without
/// `--profile` has its saves, settings and mods in `profile`, beside the program.
const PROFILES: &[(&str, &str)] = &[("mario-ttide/Inhale", "profile")];

/// Cards are written for RecompLauncher, which has the settings itself: they skip the recomp's own
/// menu. These have more in theirs (online co-op, mods, the game's files), and open with it where
/// there's no card, as their Linux versions do. So they do with one, on Windows: the recomp's
/// repository, what skips its menu, and what's said instead. (Wonder's `wonder.exe` never opens its
/// menu by itself. `wonder-launcher.exe` does, but ends when the game starts, and then Steam-Fan
/// would take the game for closed.)
const OWN_MENU: &[(&str, &str, Option<&str>)] = &[
    ("gminustwo/reluxe", "--play", None),
    ("vfjoo888/SuperWonders", "--play", Some("--config")),
    ("Simon3Sarkis/super-odyssey-pc-recomp", "--play", None),
    ("Revivedx/SavageWindRecomp", "--game", None),
];

/// `{config}/x/save` of an AppImage that has a `<file>.config` folder beside it: that's its settings
/// folder then (AppImages do that themselves), so what's in there is in the game's own folder.
fn in_config(dir: &Path, programs: &[String], s: &str) -> Option<PathBuf> {
    let rest = s.strip_prefix("{config}/")?;
    let own = programs.iter().map(|p| format!("{p}.config")).find(|c| inside(&format!("{{install}}/{c}")).is_some_and(|c| dir.join(c).is_dir()))?;
    inside(&format!("{{install}}/{own}/{rest}"))
}

/// `{data}/userdata/save`: in the folder its own launcher gives it. Started without that launcher, it
/// has them in the game's folder: right in there, or where its program is (Witch Time:
/// `config/graphics.ini`, `build/userdata/save`). Only what's there counts: when nothing is, nobody
/// knows where its saves are.
fn in_data(dir: &Path, programs: &[String], s: &str) -> Vec<PathBuf> {
    let Some(rest) = s.strip_prefix("{data}/") else { return vec![] };
    let beside = programs.iter().filter_map(|p| Path::new(p).parent()).map(|p| p.to_string_lossy().into_owned()).filter(|p| !p.is_empty());
    let mut found: Vec<PathBuf> = std::iter::once(String::new()).chain(beside).filter_map(|at| inside(&format!("{{install}}/{at}/{rest}"))).filter(|p| dir.join(p).exists()).collect();
    found.dedup();
    found
}

/// Is what a card names as built there? One card can be for both systems: its library ends in
/// `.dll` on Windows, and its program in `.exe`.
pub(crate) fn made_there(dir: &Path, built: &Path) -> bool {
    dir.join(built).exists() || elsewhere(built).iter().any(|d| dir.join(d).is_file())
}

/// What a built piece is called on other systems: on Windows `libx.so` is `libx.dll` or `x.dll` and a
/// program `x` is `x.exe`, on a Mac it's `libx.dylib`.
fn elsewhere(built: &Path) -> Vec<PathBuf> {
    match (built.extension().and_then(|x| x.to_str()), built.file_name().and_then(|n| n.to_str())) {
        (Some("so"), Some(name)) => {
            let dll = built.with_extension("dll");
            let plain = name.strip_prefix("lib").map(|n| built.with_file_name(n).with_extension("dll"));
            std::iter::once(dll).chain(plain).chain([built.with_extension("dylib")]).collect()
        }
        (None, Some(name)) => vec![built.with_file_name(format!("{name}.exe"))],
        _ => vec![],
    }
}

/// Does the game's own description fit another system's program of it (`program`) better than
/// the one that came with that? One on the shelf may have been completed by hand: a download's can
/// leave out what's built, or where its saves are.
pub(crate) fn knows_more(game: &Path, over: &Path, program: &str) -> bool {
    let (Some(g), Some(o)) = (card(game), card(over)) else { return false };
    g.programs.iter().any(|p| p == program) && ((g.built.is_some() && o.built.is_none()) || (!g.keep.is_empty() && o.keep.is_empty()))
}

pub fn card(dir: &Path) -> Option<Card> {
    let f = dir.join(CARD);
    if fs::metadata(&f).ok()?.len() > 4 << 20 {
        return None;
    }
    let v: Value = serde_json::from_slice(&fs::read(f).ok()?).ok()?;
    let strings = |v: &Value| -> Vec<String> {
        match v {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
            _ => vec![],
        }
    };
    let start = &v["start"];
    let programs = strings(&start["program"]);
    let paths = |v: &Value| -> Vec<PathBuf> {
        let here = |s: &str| inside(s).map_or_else(|| in_data(dir, &programs, s), |p| vec![p]);
        v.as_array().into_iter().flatten().filter_map(|p| p["path"].as_str()).flat_map(here).collect()
    };
    let here = |s: &str| inside(s).or_else(|| in_config(dir, &programs, s)).map_or_else(|| in_data(dir, &programs, s), |p| vec![p]);
    // (settings alone say nothing about where its saves are)
    let mut keep: Vec<PathBuf> = strings(&v["saves"]).iter().flat_map(|s| here(s)).collect();
    // (some name their mods and settings there, too)
    let other = |p: &PathBuf| p.ends_with("mods") || p.extension().is_some_and(|x| ["ini", "cfg", "toml", "json"].iter().any(|s| x == *s));
    let saves = keep.iter().filter(|p| !other(p)).cloned().collect();
    if !keep.is_empty() || strings(&v["saves"]).is_empty() {
        keep.extend(v["config"].as_array().into_iter().flatten().flat_map(|c| paths(&c["file"])));
    }
    let own = PROFILES.iter().find(|p| v["repo"].as_str() == Some(p.0)).map(|p| PathBuf::from(p.1));
    keep.extend(own.filter(|p| dir.join(p).is_dir()));
    let left_out = LEFT_OUT.iter().find(|l| v["repo"].as_str() == Some(l.0));
    let mut mods = paths(&v["folders"]["mods"]);
    mods.extend(left_out.into_iter().flat_map(|l| here(l.2)));
    if mods.is_empty() {
        // (it doesn't say: no recomp builds something called that)
        mods.push("mods".into());
    }
    let mut args = strings(&start["args"]);
    if let Some((_, skips, instead)) = OWN_MENU.iter().find(|m| v["repo"].as_str() == Some(m.0)) {
        args = args.into_iter().filter_map(|a| if a == *skips { instead.map(str::to_string) } else { Some(a) }).collect();
    }
    let built = strings(&v["prepare"]["done"]).iter().find_map(|s| inside(s)).or_else(|| left_out.map(|l| l.1.into()));
    Some(Card {
        args,
        env: start["env"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect(),
        built,
        keep,
        saves,
        mods,
        programs,
        setup: v["steam_fan"]["setup"].as_str().and_then(|s| inside(&format!("{{install}}/{s}"))),
    })
}

impl Card {
    /// The program in this copy of it.
    pub fn program(&self, dir: &Path) -> Option<String> {
        self.program_if(dir, |_| true)
    }

    /// The first one that's in there and is right.
    pub fn program_if(&self, dir: &Path, right: impl Fn(&String) -> bool) -> Option<String> {
        self.programs.iter().find(|p| inside(&format!("{{install}}/{p}")).is_some_and(|p| dir.join(p).is_file()) && right(p)).cloned()
    }

    /// What it says it builds is there.
    pub fn is_built(&self, dir: &Path) -> bool {
        self.built.as_ref().is_some_and(|b| made_there(dir, b))
    }

    /// Not built yet, so it can't be played: its own launcher (`Super3D` comes with a
    /// `Super3D-launcher`), where that's done.
    pub fn setup(&self, dir: &Path) -> Option<PathBuf> {
        if !self.built.as_ref().is_some_and(|b| !made_there(dir, b)) {
            return None;
        }
        if let Some(p) = self.setup.as_ref().map(|p| dir.join(p)).filter(|p| p.is_file()) {
            return Some(p);
        }
        let program = dir.join(self.program(dir)?);
        let (stem, exe) = match program.extension() {
            Some(x) if x.eq_ignore_ascii_case("exe") => (program.file_stem()?, ".exe"),
            _ => (program.file_name()?, ""),
        };
        let p = program.with_file_name(format!("{}-launcher{exe}", stem.to_string_lossy()));
        p.is_file().then_some(p)
    }

    /// What its program is started with: until it's built, only where its things are.
    pub fn start(&self, dir: &Path) -> (Vec<String>, Vec<(String, String)>) {
        let here = |s: &String| s.replace("{install}", &dir.to_string_lossy());
        if self.built.as_ref().is_some_and(|b| !made_there(dir, b)) {
            let root = |(k, v): &&(String, String)| ROOTS.contains(&k.as_str()) && (v == "{install}" || inside(v).is_some());
            return (vec![], self.env.iter().filter(root).map(|(k, v)| (k.clone(), here(v))).collect());
        }
        // `{input:…}`, `{setting:…}`: only its own launcher can fill those in. Without them, and the
        // `--game` before it, it goes by its settings.
        let known = |s: &String| !s.contains('{');
        let mut args: Vec<String> = vec![];
        for a in self.args.iter().map(here) {
            if known(&a) {
                args.push(a);
            } else if !a.starts_with('-') && args.last().is_some_and(|f| f.starts_with('-')) {
                args.pop();
            }
        }
        (args, self.env.iter().map(|(k, v)| (k.clone(), here(v))).filter(|(_, v)| known(v)).collect())
    }

    /// Is this file, new in this PC's copy, something it built or an update it got itself (not a
    /// save, a setting or a mod)? Only when it says where its saves are.
    fn made(&self, rel: &Path) -> bool {
        !self.keep.is_empty() && !self.keep.iter().chain(&self.mods).any(|k| rel.starts_with(k))
    }
}

/// For a backup of this PC's copy of a game: the files that are new in it and aren't saves.
pub fn not_saves(dir: &Path) -> impl Fn(&Path) -> bool {
    let card = card(dir);
    let known = known(dir).is_some();
    let theirs = SETUPS.iter().find(|(made, _)| dir.join(made).is_file()).map(|s| s.1);
    move |rel: &Path| {
        // (what Python keeps for itself beside its programs)
        rel.components().any(|c| c.as_os_str() == "__pycache__")
            || card.as_ref().is_some_and(|c| c.made(rel))
            || theirs.is_some_and(|keep| !keep.iter().any(|k| rel.starts_with(k)))
            // (its saves in there are backed up like those outside: `outside`)
            || (known && rel.starts_with(DATA))
    }
}

/// Recomps whose own setup makes the whole folder: the file it leaves there, and what in there is
/// the player's (saves, mods, settings). The rest it makes again: Tears of the Kingdom prepares
/// gigabytes for the graphics card, and builds its program again for mods and updates; Savage Wind
/// (Breath of the Wild) keeps the game's files, what it built and its shaders there. The file has
/// to be that setup's alone: other recomps have an `extracted/exefs/main` too (Super Mario Odyssey).
const SETUPS: &[(&str, &[&str])] = &[
    ("totk-install.json", &["profile", "mods", "totk.ini"]),
    (
        "extracted/swgame.so",
        &["save", "save-profiles", "save_profile.txt", "save-backups", "savagewind.ini", "launch-flags.txt", "mods", "splash.png", "splash.jpg", "splash.jpeg"],
    ),
];

/// The folder in a game's own folder where what's built for it is kept, on the shelf too.
const DATA: &str = "data";

/// A recomp that keeps its things outside its own folder.
struct Outside {
    program: &'static str,
    /// Names another folder for them.
    env: &'static str,
    /// Its folder among the programs' data (`~/.local/share`).
    dir: &'static str,
    /// The saves, settings and mods in there. The rest it builds again, or it's only right on one PC.
    keep: &'static [&'static str],
    /// What it downloads again itself, in there.
    again: &'static [&'static str],
    /// What the code it builds from the game is called: once that's there, it can be played.
    done: &'static str,
    /// Its settings file (`name=path` lines) that can name things in there by their full path.
    paths: &'static str,
}

const OUTSIDE: &[Outside] = &[Outside {
    program: "smm2recomp",
    env: "LARECOMP_DATA_ROOT",
    dir: "smm2recomp",
    // (`server`: its own course server, with the runs of Maker 1's 100 Mario Challenge and the
    // account they belong to; which of Maker 1's costumes were won; which courses are edits)
    keep: &["save", "mods", "smm2.ini", "smm2mods.ini", "server", "costumes-owned.txt", "smm2edit.txt"],
    again: &["server/cache", "coursepack"],
    done: "smm2game.so",
    paths: "launcher.ini",
}];

impl Outside {
    fn keeps(&self, rel: &Path) -> bool {
        self.keep.iter().any(|k| rel.starts_with(k)) && !self.gets_again(rel)
    }
    fn gets_again(&self, rel: &Path) -> bool {
        self.again.iter().any(|k| rel.starts_with(k))
    }
}

/// The one on the list that's in this folder.
fn known(dir: &Path) -> Option<&'static Outside> {
    OUTSIDE.iter().find(|o| crate::platform::LINUX && dir.join(o.program).is_file())
}

/// Where a game's saves are when it's not in its own folder, and which of the files there.
pub fn outside(cfg: &Config, g: &Game) -> Option<(PathBuf, impl Fn(&Path) -> bool)> {
    let o = listed(g)?;
    let (dir, _) = home(cfg, g, o)?;
    let skip = |rel: &Path| !o.keeps(rel) || rel.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
    Some((dir, skip))
}

fn listed(g: &Game) -> Option<&'static Outside> {
    let name = g.program.rsplit('/').next()?;
    OUTSIDE.iter().find(|o| crate::platform::LINUX && name.eq_ignore_ascii_case(o.program))
}

/// Where one that keeps its things outside its folder has them on this PC, and whether it has to
/// be told (`Outside::env`). In the game's own `data` folder, where the finished game from the shelf
/// is too. Set up by hand before: where the program puts them itself, until `move_in` has moved them.
fn home(cfg: &Config, g: &Game, o: &Outside) -> Option<(PathBuf, bool)> {
    if let Some(d) = std::env::var_os(o.env).filter(|v| !v.is_empty()) {
        return Some((d.into(), false));
    }
    let own = g.local_path(cfg).join(DATA);
    let usual = dirs::data_dir()?.join(o.dir);
    Some(if own.is_dir() || !usual.is_dir() { (own, true) } else { (usual, false) })
}

/// Before such a game starts: things the program put in its usual place, when it was set up without
/// Steam-Fan, move into the game's own folder. Then all of a game is in one place. They stay where
/// they are when another copy of the program uses them too, or when that's a link its owner made.
/// Gives where they were.
pub fn move_in(cfg: &Config, db: &Db, g: &Game) -> Result<Option<PathBuf>> {
    let Some(o) = listed(g) else { return Ok(None) };
    let Some((usual, false)) = home(cfg, g, o) else { return Ok(None) };
    let own = g.local_path(cfg).join(DATA);
    let set_by_hand = std::env::var_os(o.env).is_some_and(|v| !v.is_empty());
    if set_by_hand || usual.is_symlink() || own.is_symlink() || own.exists() || !crate::library::is_installed(cfg, g) {
        return Ok(None);
    }
    let same = |x: &Game| x.id != g.id && listed(x).is_some_and(|l| l.program == o.program);
    if db.games()?.iter().any(|x| same(x) && crate::library::is_installed(cfg, x)) {
        return Ok(None);
    }
    // (the program works in that folder)
    if crate::platform::running_in(&usual) {
        bail!("another copy of it is running");
    }
    // on another disk: gigabytes to copy aren't for the moment a game starts
    fs::rename(&usual, &own).with_context(|| format!("cannot move {} into the game's folder", usual.display()))?;
    let list = own.join(o.paths);
    if let Ok(text) = fs::read_to_string(&list) {
        let now = moved_paths(&text, &usual, &own);
        if now != text {
            fs::write(&list, now).with_context(|| format!("cannot write {}", list.display()))?;
        }
    }
    Ok(Some(usual))
}

/// `name=path` lines whose path is in `from`: now in `to`.
fn moved_paths(text: &str, from: &Path, to: &Path) -> String {
    text.split_inclusive('\n')
        .map(|line| {
            let bare = line.trim_end_matches(['\r', '\n']);
            match bare.split_once('=').and_then(|(k, v)| Some((k, Path::new(v).strip_prefix(from).ok()?))) {
                Some((k, rest)) => format!("{k}={}{}", to.join(rest).to_string_lossy().trim_end_matches('/'), &line[bare.len()..]),
                None => line.to_string(),
            }
        })
        .collect()
}

/// What such a program has to be told before it starts: where its things are.
pub fn start_env(cfg: &Config, g: &Game) -> Option<(&'static str, PathBuf)> {
    let o = listed(g)?;
    let (dir, tell) = home(cfg, g, o)?;
    (tell && fs::create_dir_all(&dir).is_ok()).then_some((o.env, dir))
}

/// Wonder (and 3D World, which comes with a card that says so): where its things are is what this
/// names, or else a note it keeps for itself outside its folder. That note is wrong once the game
/// moved to the shelf and back: it then says its game files aren't set up.
const NX_ROOT: &str = "NX_DATA_ROOT";

/// The folder of such a game that has what's built for it (`game/libwonder_game.so`): its own one,
/// or `data` in there.
pub fn nx_root(dir: &Path) -> Option<(&'static str, PathBuf)> {
    let built = |d: &Path| {
        fs::read_dir(d.join("game")).into_iter().flatten().flatten().any(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("lib") && n.ends_with("_game.so") || n.ends_with("_game.dll")
        })
    };
    [dir.to_path_buf(), dir.join(DATA)].into_iter().find(|d| built(d)).map(|d| (NX_ROOT, d))
}

// ---------------------------------------------------------------- the finished game

/// What a recomp builds before it can be played: in which folder of the game's own, and what's
/// there once it's finished.
struct Builds {
    folder: String,
    done: Done,
    /// Nothing says where its saves are: only what's right beside the built file counts as built.
    beside: bool,
}

enum Done {
    /// This file (inside the folder).
    File(PathBuf),
    /// A file called this, somewhere in it.
    Named(&'static str),
}

/// None: this folder (a game's, on the shelf or a PC) holds nothing that has to be built.
fn builds(dir: &Path) -> Option<Builds> {
    if let Some(built) = card(dir).and_then(|c| c.built) {
        return a_piece(&built);
    }
    known(dir).map(|o| Builds { folder: DATA.into(), done: Done::Named(o.done), beside: false })
}

/// `extracted/smg1/novagame.so` is what's built.
fn a_piece(built: &Path) -> Option<Builds> {
    let mut parts = built.components();
    let folder = parts.next()?.as_os_str().to_string_lossy().into_owned();
    let file = parts.as_path().to_path_buf();
    (!file.as_os_str().is_empty()).then_some(Builds { folder, done: Done::File(file), beside: false })
}

/// The same for a game on this PC. Some have no description of their own: on a Windows PC the shelf
/// says what the Linux version has built (`piece`), and this one needs something like it.
fn builds_here(cfg: &Config, g: &Game, shelf: Option<&Shelf>) -> Option<Builds> {
    builds(&g.local_path(cfg)).or_else(|| {
        if !crate::programs::here(cfg) {
            return None;
        }
        let asked = if shelf.is_none() { crate::remote::recomp(cfg, g).ok() } else { None };
        shelf.or(asked.as_ref()).filter(|s| !s.piece.is_empty()).and_then(|s| a_piece(Path::new(&s.piece))).map(|b| Builds { beside: true, ..b })
    })
}

/// The folder in there where what's built is kept, for a recomp that has one.
pub(crate) fn built_folder(dir: &Path) -> Option<String> {
    builds(dir).map(|b| b.folder)
}

/// Is it built in there?
pub(crate) fn finished_in(dir: &Path) -> bool {
    builds(dir).is_some_and(|b| b.finished(&dir.join(&b.folder)))
}

impl Builds {
    fn is_done_file(&self, rel: &Path) -> bool {
        match &self.done {
            Done::File(f) => rel == f || elsewhere(f).iter().any(|d| rel == d),
            Done::Named(n) => rel.file_name().is_some_and(|x| x == *n),
        }
    }
    /// Is it finished in this folder?
    fn finished(&self, data: &Path) -> bool {
        match &self.done {
            Done::File(f) => made_there(data, f),
            Done::Named(n) => walkdir::WalkDir::new(data).max_depth(3).into_iter().flatten().any(|e| e.file_type().is_file() && e.file_name() == *n),
        }
    }
}

/// In what's built: only for this PC. What's `prepared` here, where the player's own files are, and
/// logins. Only right in the folder: a game's own files further in can be called anything.
fn only_here(rel: &Path) -> bool {
    prepared(rel) || ["launcher.ini", "ocw-config.json"].iter().any(|n| rel == Path::new(n))
}

/// In a folder where a recomp keeps its things: logs, what's prepared for one graphics card and its
/// driver, leftovers of building. It makes them again itself, and they change every time it runs.
fn prepared(rel: &Path) -> bool {
    let mut parts = rel.components().map(|c| c.as_os_str().to_string_lossy());
    let first = parts.next().unwrap_or_default().to_lowercase();
    let name = rel.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    let top = parts.next().is_none()
        && (first.ends_with(".log")
            || first.contains(".log.")
            || first.ends_with("_trace.txt")
            || first.starts_with("pipeline")
            || first.starts_with("shader_prepare"));
    top || first == "cache"
        || first == "logs"
        || name.starts_with(".steam-fan")
        // (Inhale's: it's running)
        || name.starts_with(".inhale")
        || name.ends_with(".steam-fan-part")
        || rel.components().any(|c| c.as_os_str() == "__pycache__" || c.as_os_str() == ".gamebuild")
}

/// In the folder of any recomp: no saves, settings or mods. Most don't say what is what, and some
/// write hundreds of megabytes for the graphics card each time they're played. Sent as saves after
/// the game closed, Steam showed it as running for most of a minute.
pub fn never_saves(rel: &Path) -> bool {
    let mut parts = rel.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
    let (first, second) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let rest = !second.is_empty();
    prepared(rel)
        // (one that builds itself in `build` and prepares its shaders in there: a gigabyte in
        // thousands of files, Bayonetta 3)
        || (first == "build" && second == "cache" && rel.components().count() > 2)
        // (an update it got itself; its shaders, translated)
        || (rest && ["update", "spirv"].contains(&first.as_str()))
        || first == "shader_programs.bin"
        // (deeper in: only what can't be anything else)
        || rel.components().any(|c| c.as_os_str() == "GLCache")
        || (rel.parent().and_then(Path::file_name).is_some_and(|d| d == "logs") && rel.extension().is_some_and(|e| e == "log"))
}

/// For a folder with a recomp that's added to the shelf: what stays here.
pub fn stays_here(dir: &Path) -> impl Fn(&Path) -> bool {
    let folder = builds(dir).map(|b| b.folder);
    move |rel: &Path| folder.as_ref().and_then(|f| rel.strip_prefix(f).ok()).is_some_and(|r| !r.as_os_str().is_empty() && only_here(r))
}

/// For a folder somebody played in: the player's saves and settings, when it says where they are.
pub(crate) fn players(dir: &Path) -> impl Fn(&Path) -> bool {
    let keep = card(dir).map(|c| c.keep).unwrap_or_default();
    move |rel: &Path| keep.iter().any(|k| rel.starts_with(k))
}

/// In a recomp's folder on the shelf: what its owner left there by playing it. The saves, the
/// profiles and online name, logins, and logs. Another player starts without them, as after a fresh
/// setup; the settings stay, since some need them to find the game's files. `dirs`: its folder, and
/// its Windows version's, whose cards may say where the saves are. (Not needed: every recomp on the
/// shelf calls them `save` or `saves`.)
pub(crate) fn owners(dirs: &[&Path]) -> impl Fn(&str) -> bool {
    let known: Vec<PathBuf> = dirs.iter().filter_map(|d| card(d)).flat_map(|c| c.saves).collect();
    move |rel: &str| known.iter().any(|k| Path::new(rel).starts_with(k)) || called_a_players(rel)
}

fn called_a_players(rel: &str) -> bool {
    const SAVES: &[&str] = &["save", "saves", "save-profiles", "save-backups", "save_backups"];
    const USER: &[&str] = &["user", "userdata"];
    // the game's own files, tools and mods can have anything in them
    const NOT_IN: &[&str] = &["romfs", "exefs", "extract", "extracted", "toolchain", "lib", "deps", "mods"];
    const FILES: &[&str] = &["save_profile.txt", "retroachievements.txt", "online_name.txt", "ocw-config.json"];
    let low = rel.to_lowercase();
    let mut dirs: Vec<&str> = low.split('/').collect();
    let name = dirs.pop().unwrap_or_default();
    if dirs.iter().any(|d| NOT_IN.contains(d)) {
        return false;
    }
    let after = |i: usize| i.checked_sub(1).map_or("", |i| dirs[i]);
    dirs.iter().enumerate().any(|(i, d)| {
        // (a console's own, that came with its firmware: `nand/system/save`)
        (SAVES.contains(d) && after(i) != "system")
            || (*d == "profiles" && USER.contains(&after(i)))
            || (*d == "nand" && dirs.get(i + 1).is_some_and(|n| *n != "system"))
    }) || FILES.contains(&name)
        || (name == "profiles.txt" && dirs.last().is_some_and(|d| USER.contains(d)))
        || (name.starts_with("achievements-") && name.ends_with(".txt"))
        || name.ends_with(".log")
}

/// Do these files (of a download) look like a recomp?
pub fn looks_like(names: &[String]) -> bool {
    names.iter().any(|n| {
        let n = n.rsplit('/').next().unwrap_or(n);
        n == CARD || OUTSIDE.iter().any(|o| n == o.program) || (n.to_lowercase().contains("recomp") && (crate::shelf::is_program(n) || !n.contains('.')))
    })
}

/// A recomp's shelf copy.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    /// It has to be built from the player's game before it can be played.
    pub builds: bool,
    /// The shelf has it built.
    pub finished: bool,
    /// How big what's built is.
    pub size: u64,
    /// For a Windows version: the file the Linux one has built.
    #[serde(default)]
    pub piece: String,
}

pub fn on_shelf(cfg: &Config, g: &Game) -> Result<Shelf> {
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let root = g.shelf_path(cfg);
    let Some(b) = builds(&root) else { return Ok(Shelf::default()) };
    let data = root.join(&b.folder);
    let finished = b.finished(&data);
    Ok(Shelf { builds: true, finished, size: if finished { crate::transfer::dir_size(&data) } else { 0 }, ..Default::default() })
}

/// What's built for another system (`programs`): with that program, or in the game, where it's a file
/// both use. None: nothing has to be built.
pub fn on_shelf_for(cfg: &Config, g: &Game, sys: System) -> Option<Shelf> {
    let b = builds_for(cfg, g, sys)?;
    let piece = match &b.done {
        Done::File(f) => Some(Path::new(&b.folder).join(f)),
        Done::Named(_) => None,
    };
    let finished = crate::programs::finished(cfg, g, sys, piece.as_deref());
    let size = if finished { crate::transfer::dir_size(&crate::programs::dir(cfg, g, sys).join(&b.folder)) } else { 0 };
    Some(Shelf { builds: true, finished, size, piece: piece.map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default() })
}

fn builds_for(cfg: &Config, g: &Game, sys: System) -> Option<Builds> {
    for_other(&crate::programs::dir(cfg, g, sys), &g.shelf_path(cfg))
}

/// Its own card says, or the game's, or else what the Linux version has built.
fn for_other(over: &Path, game: &Path) -> Option<Builds> {
    builds(over).or_else(|| builds(game)).or_else(|| crate::programs::pieces(game).first().and_then(|p| a_piece(p)))
}

pub(crate) fn other_folder(over: &Path, game: &Path) -> Option<String> {
    for_other(over, game).map(|b| b.folder)
}

/// For a game's page.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Look {
    pub on_pc: bool,
    /// Finished on this PC.
    pub finished: bool,
    pub shelf: Shelf,
    /// What this PC has that the shelf doesn't.
    pub files: usize,
    pub size: u64,
    /// Why the shelf can't be asked, or can't take it.
    pub why: String,
}

/// None: not a game that has to be built.
pub fn look(cfg: &Config, g: &Game) -> Option<Look> {
    if !g.kind.is_program() {
        return None;
    }
    let on_pc = crate::library::is_installed(cfg, g);
    let mine = if on_pc { builds(&g.local_path(cfg)) } else { None };
    if mine.is_none() && g.kind != crate::shelf::Kind::Recomp && listed(g).is_none() {
        return None;
    }
    let mut l = Look { on_pc, ..Default::default() };
    match if cfg.server_mode() { crate::remote::recomp(cfg, g) } else { on_shelf(cfg, g) } {
        Ok(s) => l.shelf = s,
        Err(e) => l.why = format!("{e:#}"),
    }
    let mine = mine.or_else(|| if on_pc { builds_here(cfg, g, Some(&l.shelf)) } else { None });
    l.finished = mine.as_ref().is_some_and(|b| is_finished(cfg, g, b));
    if mine.is_none() && !l.shelf.builds && l.why.is_empty() {
        return None;
    }
    if l.finished && l.why.is_empty() {
        match to_send(cfg, g) {
            Ok(s) => (l.files, l.size) = (s.files(), s.file_bytes()),
            Err(e) => l.why = format!("{e:#}"),
        }
    }
    Some(l)
}

/// Where what's built is on this PC.
fn data_here(cfg: &Config, g: &Game, b: &Builds) -> PathBuf {
    match b.done {
        Done::Named(_) => listed(g).and_then(|o| home(cfg, g, o)).map(|(d, _)| d),
        Done::File(_) => None,
    }
    .unwrap_or_else(|| g.local_path(cfg).join(&b.folder))
}

fn is_finished(cfg: &Config, g: &Game, b: &Builds) -> bool {
    b.finished(&data_here(cfg, g, b))
}

/// Does this game have to be built, and isn't it yet on this PC?
pub fn unfinished(cfg: &Config, g: &Game) -> bool {
    builds(&g.local_path(cfg)).is_some_and(|b| !is_finished(cfg, g, &b))
}

/// What's built on this PC and not on the shelf (or different there), ready to be sent.
fn to_send(cfg: &Config, g: &Game) -> Result<crate::folder_stream::Sender> {
    let local = g.local_path(cfg);
    let b = builds_here(cfg, g, None).context("this game has nothing that's built on a PC")?;
    let data = data_here(cfg, g, &b);
    if !b.finished(&data) {
        bail!("{} isn't set up on this PC yet: start it once and choose your game files", g.name);
    }
    let there: std::collections::HashMap<String, (u64, i64)> = if cfg.server_mode() {
        crate::remote::manifest(cfg, g)?.files.into_iter().map(|f| (f.path, (f.size, f.mtime))).collect()
    } else {
        Default::default()
    };
    let shelf = (!cfg.server_mode()).then(|| g.shelf_path(cfg));
    // saves and settings go with the saves; so do the mods of one that keeps them outside
    let (card, list) = (card(&local), listed(g));
    let saved = |rel: &Path| match &card {
        Some(c) => c.keep.iter().any(|k| Path::new(&b.folder).join(rel).starts_with(k)),
        None => list.is_some_and(|o| o.keeps(rel) || o.gets_again(rel)),
    };
    let secs = |m: &fs::Metadata| m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    let skip = |rel: &Path| {
        if only_here(rel) || saved(rel) {
            return true;
        }
        let Ok(m) = fs::metadata(data.join(rel)) else { return true };
        if !m.is_file() {
            return false;
        }
        if b.beside && !matches!(&b.done, Done::File(f) if f.parent() == rel.parent()) {
            return true;
        }
        let path = format!("{}/{}", b.folder, rel.to_string_lossy().replace('\\', "/"));
        let same = match &shelf {
            Some(s) => fs::metadata(s.join(&path)).ok().map(|x| (x.len(), secs(&x))),
            None => there.get(&path).copied(),
        };
        same == Some((m.len(), secs(&m)))
    };
    crate::folder_stream::Sender::part(&data, &b.folder, &skip)
}

/// Put what this PC built on the shelf, with the game: it can then be played right after it's
/// downloaded.
pub fn send(cfg: &Config, db: &Db, g: &Game, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    if cfg.server_mode() {
        crate::remote::recomps_ready(cfg)?;
    }
    if crate::launch::game_running(&g.local_path(cfg)) {
        bail!("{} is running: close it first", g.name);
    }
    status("looking what's new");
    let mut files = to_send(cfg, g)?;
    let (n, size) = (files.files(), files.file_bytes());
    if n == 0 {
        return Ok("the shelf has the finished game already".into());
    }
    if cfg.server_mode() {
        send_parts(cfg, g, files, cancel, status, cb)?;
    } else {
        status("copying the finished game to the shelf");
        let there = crate::mods::Arriving::new(cfg)?;
        let sums = crate::folder_stream::receive(&mut files, there.dir(), cancel, &mut |p| cb(&Progress { total_bytes: size, total_files: n as u64, ..p.clone() }))?;
        put(cfg, g, there.dir(), &sums, None)?;
    }
    let said = format!("the finished game is on the shelf ({n} files, {})", crate::transfer::human(size));
    db.log(&g.id, &said);
    Ok(said)
}

/// How much goes to the server at once. What's there stays there when the connection breaks off or
/// it's stopped: the next try goes on after it.
const PART: u64 = 200 << 20;

fn send_parts(cfg: &Config, g: &Game, files: crate::folder_stream::Sender, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    let b = builds_here(cfg, g, None).context("this game has nothing that's built on a PC")?;
    let (n, size) = (files.files() as u64, files.file_bytes());
    let mut files = Ok(files);
    let (mut done, mut tries) = (0, 0);
    loop {
        status("sending the finished game to the server");
        let sent = files.and_then(|f: crate::folder_stream::Sender| {
            // the file that says it's finished goes last: until then it isn't
            for part in f.split(PART, &|rel| b.is_done_file(Path::new(rel))) {
                let len = part.file_bytes();
                crate::remote::recomp_send(cfg, g, part, cancel, &mut |p| {
                    cb(&Progress { done_bytes: (done + p.done_bytes.min(len)).min(size), total_bytes: size, total_files: n, ..p.clone() })
                })?;
                done += len;
                tries = 0;
            }
            Ok(())
        });
        let Err(e) = sent else { return Ok(()) };
        if cancel.is_cancelled() {
            bail!("stopped. What's on the shelf already stays there: sending it again goes on from here");
        }
        tries += 1;
        if tries > 5 || !crate::remote::lost(&e) {
            return Err(e.context("what's on the shelf already stays there, sending it again goes on from here"));
        }
        status("the connection broke off: going on in a moment");
        for _ in 0..tries * 6 {
            if cancel.is_cancelled() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        files = to_send(cfg, g);
        if let Ok(f) = &files {
            done = size.saturating_sub(f.file_bytes());
        }
    }
}

/// On the shelf: what a PC built (`arrived`, laid out as in the game) goes into the game.
/// `other`: built by a PC with that system, for its own program of it.
pub fn put(cfg: &Config, g: &Game, arrived: &Path, sums: &Manifest, other: Option<System>) -> Result<()> {
    let root = other.map_or_else(|| g.shelf_path(cfg), |s| crate::programs::dir(cfg, g, s));
    let b = match other {
        Some(s) => builds_for(cfg, g, s),
        None => builds(&root),
    }.with_context(|| format!("{} has nothing that's built on a PC", g.name))?;
    let inside = |rel: &str| Path::new(rel).strip_prefix(&b.folder).ok().map(Path::to_path_buf);
    if let Some(no) = sums.keys().find(|r| inside(r).is_none()) {
        bail!("{no} isn't something this game builds");
    }
    // the file that says it's finished goes last
    let mut order: Vec<&String> = sums.keys().collect();
    order.sort_by_key(|r| inside(r).is_some_and(|i| b.is_done_file(&i)));
    for rel in order {
        let (from, to) = (arrived.join(rel), root.join(rel));
        fs::create_dir_all(to.parent().context("no folder")?)?;
        if fs::rename(&from, &to).is_err() {
            crate::library::move_path(&from, &to)?;
        }
    }
    if other.is_some() {
        return crate::programs::built(&root, sums);
    }
    let p = crate::integrity::manifest_path(cfg, g);
    if let Some(mut m) = crate::integrity::read(&p) {
        m.extend(sums.iter().map(|(k, v)| (k.clone(), v.clone())));
        crate::integrity::write(&p, &m)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_players_own_things_are_known() {
        let t = tempfile::tempdir().unwrap();
        let (game, over) = (t.path().join("game"), t.path().join("windows"));
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(&over).unwrap();
        let by_name = owners(&[]);
        for rel in [
            "user/reluxe/save/save_0/rp_savedata.dat", "save/save_0/0/game_data.sav", "data/saves/account/kept/user/SHK_Profile.SAVE", "build/userdata/save/GameData.dat",
            "B.AppImage.config/brothership-recomp/save/01006d0017f7a000/1/VM_SYSTEM_DATA", "profile/save/slot_00/progress.sav", "data/save_backups/a.dat", "save_profile.txt",
            "data/user/profiles/8407/save/buffer_save.dat", "data/user/profiles.txt", "UserData/NAND/title/00010000/data/banner.bin", "config/online_name.txt",
            "user/achievements-smg1.txt", "user/retroachievements.txt", "data/ocw-config.json", "user/logs/reluxe_2026-12-26.log", "nx.log", "Jogar no PC/save/a",
        ] {
            assert!(by_name(rel), "{rel}");
        }
        for rel in [
            "reluxe.exe", "recomplauncher.json", "user/reluxe.ini", "launcher.ini", "data/files.cfg", "extracted/romfs/save/a.byml", "romfs/Save/icon.bntx", "mods/HD/save/a",
            "game-build/toolchain/lib/clang/21/include/profile/x.h", "data/data/kartrecomp/system/nand/system/save/8000000000000050/0", "data/data/kartrecomp/system/nand/system/Contents/registered/00e7.nca",
            "data/data/kartrecomp/keys/prod.keys", "profile/settings/settings.ini", "online_server.txt", "extract/romfs/Layout/SaveIcon.blarc", "save", "saved/a", "player/nand",
        ] {
            assert!(!by_name(rel), "{rel}");
        }
        // what only its cards say; the mods and settings they name there too stay
        assert!(!by_name("miis/a.bin") && !by_name("data/user/party.bin"));
        fs::write(game.join(CARD), r#"{"saves": ["{install}/data/user"], "config": [{"file": [{"path": "{install}/data/pc-settings.ini"}]}]}"#).unwrap();
        fs::write(over.join(CARD), r#"{"saves": ["{install}/miis", "{install}/mods", "{install}/totk.ini", "{local}/elsewhere"]}"#).unwrap();
        let own = owners(&[&game, &over]);
        assert!(own("miis/a.bin") && own("data/user/party.bin"));
        assert!(!own("mods/a/b.txt") && !own("totk.ini") && !own("data/pc-settings.ini") && !own("elsewhere/a"));
    }

    const SUPER3D: &str = r#"{"name": "Super3D",
        "prepare": {"program": ["S.AppImage", "game-build/recomp-setup"], "done": "{install}/data/game/libsuper3d_game.so"},
        "start": {"program": ["Super3D-Linux.AppImage", "Super3D"], "args": ["--play"], "env": {"NX_DATA_ROOT": "{install}/data"}},
        "saves": ["{install}/data/user/save"],
        "config": [{"id": "main", "file": [{"path": "{install}/data/pc-settings.ini"}]}],
        "folders": {"logs": [{"path": "{install}/data"}], "mods": [{"path": "{install}/data/mods"}]}}"#;

    #[test]
    fn of_one_its_setup_made_only_the_players_things_are_saves() {
        let t = tempfile::tempdir().unwrap();
        let skip = |rel: &str| not_saves(t.path())(Path::new(rel));
        assert!(!skip("shader-cache/x.bin"), "any other game's folder");
        fs::write(t.path().join("totk-install.json"), "{}").unwrap();
        for rel in ["shader-cache/x.bin", ".setup-temp/gen/a.c", "romfs-patches-pc/a", "build-cache/rebuild.txt", "totk", "logs/totk.log", "mesa-cache/a", "profile2/a"] {
            assert!(skip(rel), "{rel}");
        }
        for rel in ["profile/save/slot_00/progress.sav", "mods/My mod/romfs/a", "totk.ini"] {
            assert!(!skip(rel), "{rel}");
        }

        // Savage Wind, with the game's files beside it
        let t = tempfile::tempdir().unwrap();
        let skip = |rel: &str| not_saves(t.path())(Path::new(rel));
        fs::create_dir_all(t.path().join("extracted/exefs")).unwrap();
        fs::write(t.path().join("extracted/exefs/main"), "x").unwrap();
        assert!(!skip("user/save/0/a.sav") && !skip("saves/a.sav"), "another recomp with the same folders");
        fs::write(t.path().join("extracted/swgame.so"), "x").unwrap();
        for rel in ["extracted/swgame.so", "extracted/romfs/Actor/a", "cache/vk_precompiled.bin", "savagewind.log", "libnvidia-ngx-dlss.so.310.9.16", "Savage_Wind.AppImage"] {
            assert!(skip(rel), "{rel}");
        }
        for rel in ["save/save_0/0/game_data.sav", "save-profiles/2/a.sav", "save_profile.txt", "savagewind.ini", "launch-flags.txt", "mods/HD/romfs/a"] {
            assert!(!skip(rel), "{rel}");
        }
    }

    #[test]
    fn a_recomp_says_how_it_starts_and_what_its_saves_are() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        assert!(card(d).is_none());
        fs::write(d.join(CARD), SUPER3D).unwrap();
        fs::write(d.join("Super3D"), "x").unwrap();
        let c = card(d).unwrap();
        assert_eq!(c.program(d).as_deref(), Some("Super3D"));
        let root = vec![("NX_DATA_ROOT".to_string(), format!("{}/data", d.display()))];
        assert_eq!((c.start(d), c.setup(d), c.is_built(d)), ((vec![], root), None, false), "not built yet: only where its things are");
        fs::write(d.join("Super3D-launcher"), "x").unwrap();
        assert_eq!(c.setup(d), Some(d.join("Super3D-launcher")));
        fs::create_dir_all(d.join("data/game")).unwrap();
        fs::write(d.join("data/game/libsuper3d_game.so"), "x").unwrap();
        assert_eq!(c.start(d), (vec!["--play".to_string()], vec![("NX_DATA_ROOT".to_string(), format!("{}/data", d.display()))]));
        assert_eq!(c.setup(d), None);
        let skip = not_saves(d);
        for (rel, no) in [
            ("data/game/libsuper3d_game.so", true),
            ("data/nx.log", true),
            ("data/user/save/0001/main.bin", false),
            ("data/pc-settings.ini", false),
            ("data/mods/a/romfs/x", false),
            ("update/Super3D-v0.9.0.tar.gz", true),
            ("game-build/tools/__pycache__/a.pyc", true),
        ] {
            assert_eq!(skip(Path::new(rel)), no, "{rel}");
        }
        // a setup with a name of its own, until the game is built; nothing but its folders is told before
        let other = tempfile::tempdir().unwrap();
        let d2 = other.path();
        fs::write(
            d2.join(CARD),
            r#"{"start": {"program": ["Game.exe", "Setup.exe"], "args": ["--play"], "env": {"NX_DATA_ROOT": "{install}", "LARECOMP_DATA_ROOT": "/etc", "NO_CHECK": "1"}},
                "prepare": {"done": ["{install}/game/libgame.so"]}, "steam_fan": {"setup": "Setup.exe"}}"#,
        )
        .unwrap();
        fs::write(d2.join("Setup.exe"), "x").unwrap();
        let c = card(d2).unwrap();
        assert_eq!((c.program(d2).unwrap().as_str(), c.setup(d2)), ("Setup.exe", Some(d2.join("Setup.exe"))));
        assert_eq!(c.start(d2), (vec![], vec![("NX_DATA_ROOT".to_string(), d2.display().to_string())]));
        fs::create_dir_all(d2.join("game")).unwrap();
        fs::write(d2.join("game/game.dll"), "x").unwrap();
        fs::write(d2.join("Game.exe"), "x").unwrap();
        assert_eq!((c.program(d2).unwrap().as_str(), c.setup(d2), c.is_built(d2)), ("Game.exe", None, true));
        assert_eq!((c.start(d2).0.len(), c.start(d2).1.len()), (1, 3));
        // one that points outside its folder, or can't be read
        fs::write(d.join(CARD), r#"{"start": {"program": "../../bin/sh"}, "prepare": {"done": "/etc/x"}, "saves": ["{install}/../.."]}"#).unwrap();
        let c = card(d).unwrap();
        assert_eq!((c.program(d), &c.built, c.keep.len()), (None, &None, 0));
        fs::write(d.join(CARD), "{").unwrap();
        assert!(card(d).is_none());
        // args only its own launcher knows
        fs::write(d.join(CARD), r#"{"start": {"program": "Super3D", "args": ["--game", "{input:game}"]}}"#).unwrap();
        assert_eq!(card(d).unwrap().start(d).0.len(), 0);
        // what's there once it's built, as a list (Captain Toad)
        fs::write(d.join(CARD), r#"{"prepare": {"done": ["{install}/data/game/libtoad_game.so"]}, "start": {"program": "Super3D", "args": ["--play"]}}"#).unwrap();
        assert_eq!(card(d).unwrap().start(d).0.len(), 0, "not built yet");
        assert_eq!(built_folder(d).as_deref(), Some("data"));
    }

    /// The Windows versions of these came with a card that skips their menu; the Linux ones have none.
    #[test]
    fn one_with_a_menu_of_its_own_opens_it() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let starts = |json: &str| {
            fs::write(d.join(CARD), json).unwrap();
            card(d).unwrap().start(d).0
        };
        // New Super Mario Bros. U Deluxe
        assert!(starts(r#"{"repo": "gminustwo/reluxe", "prepare": {"done": ["{data}/reluxe.prepared"]}, "start": {"program": ["reluxe.exe", "Reluxe.AppImage"], "args": ["--play", "--done={data}/reluxe.prepared"]}}"#).is_empty());
        assert!(starts(r#"{"repo": "Simon3Sarkis/super-odyssey-pc-recomp", "start": {"program": ["SuperOdysseyRecomp.exe"], "args": ["--play"]}}"#).is_empty());
        assert!(starts(r#"{"repo": "Revivedx/SavageWindRecomp", "start": {"program": ["savagewind.exe"], "args": ["--game"]}}"#).is_empty());
        // Wonder has to be told
        let wonder = r#"{"repo": "vfjoo888/SuperWonders", "prepare": {"done": ["{install}/game/wonder_game.dll"]}, "start": {"program": ["wonder.exe"], "args": ["--play"], "env": {"NX_DATA_ROOT": "{install}"}}}"#;
        assert!(starts(wonder).is_empty(), "not built yet: its setup opens");
        fs::create_dir_all(d.join("game")).unwrap();
        fs::write(d.join("game/wonder_game.dll"), "x").unwrap();
        assert_eq!(starts(wonder), ["--config"]);
        // the others go straight into the game, as before
        assert_eq!(starts(r#"{"repo": "vfjoo888/Super3D", "start": {"program": ["Super3D.exe"], "args": ["--play"]}}"#), ["--play"]);
    }

    /// Brothership keeps its things in the user's settings folder. Beside an AppImage, a folder
    /// `<file>.config` is that one: then it's all in the game's own folder.
    #[test]
    fn one_whose_settings_folder_is_beside_its_appimage() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let json = r#"{"repo": "Coaltergeist/Brothership-Recomp", "prepare": {"program": ["B.exe", "B.AppImage"]},
            "start": {"program": ["B.exe", "B.AppImage"], "args": ["--play", "--game", "{input:game}"], "env": {"RT_SETTINGS": "{install}/settings.ini"}},
            "config": [{"id": "main", "file": [{"path": "{install}/settings.ini"}]}],
            "saves": ["{local}/brothership-recomp/save", "{config}/brothership-recomp/save"]}"#;
        fs::write(d.join(CARD), json).unwrap();
        fs::write(d.join("B.AppImage"), "x").unwrap();
        assert_eq!(card(d).unwrap().start(d), (vec![], vec![]), "not built yet: its start screen");
        assert!(!not_saves(d)(Path::new("somewhere/save/a")), "nobody knows where its saves are: all that's new is kept");
        fs::create_dir_all(d.join("B.AppImage.config")).unwrap();
        fs::create_dir_all(d.join("build")).unwrap();
        fs::write(d.join("build/libnxgame.so"), "x").unwrap();
        let env = vec![("RT_SETTINGS".to_string(), format!("{}/settings.ini", d.display()))];
        assert_eq!(card(d).unwrap().start(d), (vec!["--play".to_string()], env));
        assert!(finished_in(d));
        let skip = not_saves(d);
        for (rel, no) in [
            ("B.AppImage.config/brothership-recomp/save/0/a.sav", false),
            ("B.AppImage.config/brothership-recomp/mods/HD/romfs/a", false),
            ("settings.ini", false),
            ("B.AppImage.config/brothership-recomp/cache/0100.nvn.vkpc", true),
            ("B.AppImage.config/brothership-recomp/nxrt.log", true),
            ("build/game/romfs/a", true),
            ("build/obj/a.o", true),
        ] {
            assert_eq!(skip(Path::new(rel)), no, "{rel}");
        }
    }

    /// Witch Time (Bayonetta 3) names a folder only its own launcher knows. After one start, 3,300
    /// files it prepared for the graphics card went to the shelf as saves.
    #[test]
    fn one_whose_saves_are_where_its_program_is() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let json = r#"{"repo": "Zexyen/Witch-Time", "start": {"program": ["witch-time.exe", "WitchTime-x86_64.AppImage", "build/witch-time"], "args": ["--play"]},
            "prepare": {"done": ["{install}/targets/exefs/main.elf"]}, "saves": ["{data}/userdata/save"],
            "config": [{"file": [{"path": "{data}/config/graphics.ini"}]}]}"#;
        fs::write(d.join(CARD), json).unwrap();
        for f in ["build/witch-time", "targets/exefs/main.elf", "config/graphics.ini"] {
            fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            fs::write(d.join(f), "x").unwrap();
        }
        assert!(!not_saves(d)(Path::new("somewhere/save/a")), "no save yet, so nobody knows where they are: all that's new is kept");
        fs::create_dir_all(d.join("build/userdata/save")).unwrap();
        assert_eq!(card(d).unwrap().keep, ["build/userdata/save", "config/graphics.ini"].map(PathBuf::from));
        let skip = not_saves(d);
        for (rel, no) in [
            ("build/userdata/save/GameData.dat", false),
            ("config/graphics.ini", false),
            ("mods/new/romfs/a", false),
            ("build/cache/vk/spv/b6346b11465158cd.spv", true),
            ("build/run/witch-time-game.log", true),
            ("build/witch-_stalls.txt", true),
        ] {
            assert_eq!(skip(Path::new(rel)), no, "{rel}");
        }
        // one that points out of its folder
        fs::write(d.join(CARD), json.replace("{data}/userdata/save", "{data}/../../save")).unwrap();
        assert!(card(d).unwrap().keep.is_empty());
    }

    /// Inhale (Kirby): its card, as it comes, names the user's settings folder. In a folder of its own
    /// it's all in `profile`, and no save may be left out.
    #[test]
    fn one_with_a_profile_beside_its_program() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let json = r#"{"repo": "mario-ttide/Inhale", "start": {"program": ["Inhale.exe", "Inhale"], "args": ["--profile", "{config}/Inhale"]},
            "prepare": {"done": ["{install}/builds/default/inhale_build.json"]},
            "config": [{"file": [{"path": "{config}/Inhale/settings/launcher.ini"}]}],
            "saves": ["{config}/Inhale/saves/save", "{install}/Inhale/user/save", "{local}/inhale/save"]}"#;
        fs::write(d.join(CARD), json).unwrap();
        fs::write(d.join("Inhale"), "x").unwrap();
        for f in ["builds/default/inhale_build.json", "profile/profile.json"] {
            fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            fs::write(d.join(f), "x").unwrap();
        }
        let c = card(d).unwrap();
        assert_eq!((c.program(d).as_deref(), c.start(d), finished_in(d)), (Some("Inhale"), (vec![], vec![]), true), "without its launcher's folder: the one beside it");
        let skip = not_saves(d);
        for (rel, no) in [
            ("profile/saves/save/5a3c9e1f0b7d24680000000000000001/a.bin", false),
            ("profile/settings/settings.toml", false),
            ("profile/mods/a/mod.json", false),
            ("builds/default/cache/prompts/a.cmp", true),
            ("builds/default/diagnostics/logs/inhale_log.txt", true),
        ] {
            assert_eq!(skip(Path::new(rel)), no, "{rel}");
        }
        assert!(never_saves(Path::new("profile/.inhale.pid")));
    }

    /// Odyssey, Wonder and U Deluxe come without a word on what's what: their saves, settings and
    /// mods go to the shelf, what they prepare for the graphics card stays (hundreds of megabytes
    /// after every game).
    #[test]
    fn what_a_recomp_prepares_for_the_graphics_card_is_no_save() {
        for (rel, no) in [
            ("cache/vk_pipelines.bin", true),
            ("cache/driver/GLCache/3d91/3742/steamapp_shader_cache0.bin", true),
            ("cache/spirv/6f75.spv", true),
            ("pipelines_gpl_10de_1f15.bin", true),
            ("pipeline_keys_gpl_10de_1f15.bin", true),
            ("shader_prepare_gpl_10de_1f15_9b15.done", true),
            ("shader_programs.bin", true),
            ("spirv/0a25.spv", true),
            ("nx.log", true),
            ("nx.log.prev", true),
            ("nvn_trace.txt", true),
            ("user/logs/reluxe_2026-12-27.log", true),
            ("update/response.json", true),
            ("build/cache/vk/stage/1_0895faed8da15c5e.st", true),
            ("build/cache/vk/pipelines.bin", true),
            ("build/cache", false),
            ("build/userdata/save/GameData.dat", false),
            ("save/save_0/SaveData0.bin", false),
            ("user/save/0001/main.bin", false),
            ("user/reluxe/save/save_0/rp_savedata.dat", false),
            ("user/reluxe.ini", false),
            ("settings.ini", false),
            ("pc-settings.ini", false),
            ("launcher.ini", false),
            ("update", false),
            ("mods/new/romfs/cache/a.bin", false),
            ("mods/new/logs/readme.txt", false),
        ] {
            assert_eq!(never_saves(Path::new(rel)), no, "{rel}");
        }
        let t = tempfile::tempdir().unwrap();
        let cfg = Config { shelf: t.path().join("shelf").to_string_lossy().into(), recomp_local: t.path().join("pc").to_string_lossy().into(), ..Default::default() };
        let there = PathBuf::from(&cfg.shelf).join("recomps/Mario/Odyssey");
        elf(&there.join("Odyssey.PC.Recomp"));
        fs::create_dir_all(there.join("cache")).unwrap();
        fs::write(there.join("cache/vk_pipelines.bin"), "old").unwrap();
        let db = Db::open(&t.path().join("library.db")).unwrap();
        let g = crate::shelf::read_program_group(Path::new(&cfg.shelf), crate::Kind::Recomp, "Mario").unwrap().games.remove(0);
        assert_eq!(g.id, "recomp:Mario/Odyssey");
        crate::library::install(&cfg, &db, &g, &crate::transfer::Cancel::default(), &mut |_| {}).unwrap();
        let here = g.local_path(&cfg);
        for (f, text) in [("cache/vk_pipelines.bin", "new and big"), ("save/save_0/SaveData0.bin", "stars"), ("settings.ini", "vsync=1")] {
            fs::create_dir_all(here.join(f).parent().unwrap()).unwrap();
            fs::write(here.join(f), text).unwrap();
        }
        crate::saves::backup(&cfg, &g).unwrap();
        let kept = g.save_path(&cfg).join("game");
        assert_eq!(fs::read_to_string(kept.join("save/save_0/SaveData0.bin")).unwrap(), "stars");
        assert!(kept.join("settings.ini").is_file() && !kept.join("cache").exists());
        // one an earlier Steam-Fan sent doesn't come back either
        fs::create_dir_all(kept.join("cache")).unwrap();
        fs::write(kept.join("cache/vk_pipelines.bin"), "sent before").unwrap();
        assert_eq!(crate::saves::restore_game_folder(&cfg, &g).unwrap(), 2);
        assert_eq!(fs::read_to_string(here.join("cache/vk_pipelines.bin")).unwrap(), "new and big");
    }

    #[test]
    fn a_recomp_without_a_card_is_told_where_its_files_are() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        assert_eq!(nx_root(d), None);
        fs::create_dir_all(d.join("data/game")).unwrap();
        fs::write(d.join("data/game/build-id.txt"), "x").unwrap();
        assert_eq!(nx_root(d), None);
        fs::write(d.join("data/game/libsuper3d_game.so"), "x").unwrap();
        assert_eq!(nx_root(d), Some(("NX_DATA_ROOT", d.join("data"))));
        fs::create_dir_all(d.join("game")).unwrap();
        fs::write(d.join("game/libwonder_game.so"), "x").unwrap();
        assert_eq!(nx_root(d), Some(("NX_DATA_ROOT", d.to_path_buf())));
    }

    fn elf(p: &Path) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, [&b"\x7fELF"[..], &[0; 60]].concat()).unwrap();
    }

    #[test]
    fn programs_without_an_ending_are_found() {
        use crate::shelf::{pick_program, Platform};
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("SMM2Recomp");
        elf(&d.join("smm2recomp"));
        elf(&d.join("smm2recompBenchmark"));
        elf(&d.join("lib/libshaderc.so.1"));
        elf(&d.join("zig/zig"));
        fs::create_dir_all(d.join("python/lib/distlib")).unwrap();
        fs::write(d.join("python/lib/distlib/w64.exe"), vec![0; 100_000]).unwrap();
        fs::write(d.join("LICENSE"), "text").unwrap();
        assert_eq!(pick_program(&d, "SMM2Recomp"), Some(("smm2recomp".into(), Platform::Linux)));
        let d2 = t.path().join("Super3D");
        elf(&d2.join("Super3D"));
        elf(&d2.join("Super3D-launcher"));
        assert_eq!(pick_program(&d2, "3D World recomp"), Some(("Super3D".into(), Platform::Linux)));
        // one game with Linux builds in folders of their own stays one game; a library isn't a program
        let d3 = t.path().join("Tails");
        elf(&d3.join("tails-v0.3.1-linux/tails"));
        elf(&d3.join("tails-v0.3.2-linux/tails"));
        elf(&d3.join("build/linuxTails.x86_64"));
        assert!(crate::shelf::is_game_folder(&d3, &crate::shelf::listing(&d3).unwrap()));
        assert_eq!(pick_program(&d3, "Tails"), Some(("build/linuxTails.x86_64".into(), Platform::Linux)));
        elf(&d3.join("libz.so.1"));
        assert_eq!(pick_program(&d3, "Tails"), Some(("build/linuxTails.x86_64".into(), Platform::Linux)));
        // in the one folder it has
        elf(&t.path().join("Sonic 2.5/sonic_25_linux/sonic_25"));
        assert_eq!(pick_program(&t.path().join("Sonic 2.5"), "Sonic 2.5"), Some(("sonic_25_linux/sonic_25".into(), Platform::Linux)));
        // a Windows game with a Linux file beside it stays the Windows game it was
        fs::write(d2.join("game.exe"), "MZ").unwrap();
        assert_eq!(pick_program(&d2, "Game"), Some(("game.exe".into(), Platform::Windows)));
    }

    /// From the shelf to the PC and back: it can be run, its links still lead somewhere, and only
    /// its saves come back, also the ones outside its folder.
    #[cfg(unix)]
    #[test]
    fn a_recomp_comes_ready_to_run_and_its_saves_go_back() {
        use crate::{library, saves, Kind, Platform};
        use std::os::unix::fs::PermissionsExt;
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("home"));
        let shelf = t.path().join("shelf");
        let cfg = Config { shelf: shelf.to_string_lossy().into(), fan_local: t.path().join("pc").to_string_lossy().into(), ..Default::default() };
        let there = shelf.join("fangames/Mario/SMM2Recomp");
        elf(&there.join("smm2recomp"));
        elf(&there.join("python/bin/python3.12"));
        fs::write(there.join("setup.sh"), "#!/bin/sh\n").unwrap();
        fs::write(there.join("readme.txt"), "hello").unwrap();
        std::os::unix::fs::symlink("python3.12", there.join("python/bin/python3")).unwrap();
        let mut g = crate::shelf::read_program_group(&shelf, Kind::Fan, "Mario").unwrap().games.remove(0);
        (g.program, g.platform) = ("smm2recomp".into(), Platform::Linux);
        let db = Db::open(&t.path().join("library.db")).unwrap();
        library::install(&cfg, &db, &g, &Default::default(), &mut |_| {}).unwrap();
        let here = g.local_path(&cfg);
        let mode = |p: &str| fs::metadata(here.join(p)).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode("smm2recomp"), mode("python/bin/python3"), mode("setup.sh")), (0o755, 0o755, 0o755));
        assert_eq!(mode("readme.txt") & 0o111, 0);
        // played: what it wrote
        let data = t.path().join("home/smm2recomp");
        for f in ["save/save_1/course.bin", "smm2.ini", "extracted/big.bin", "logs/x.log", "launcher.ini", "mods/.download/x", "mods/a/mod.ini"] {
            fs::create_dir_all(data.join(f).parent().unwrap()).unwrap();
            fs::write(data.join(f), f).unwrap();
        }
        fs::create_dir_all(here.join("tools/__pycache__")).unwrap();
        fs::write(here.join("tools/__pycache__/a.pyc"), "x").unwrap();
        fs::write(here.join("own.cfg"), "x").unwrap();
        saves::backup(&cfg, &g).unwrap();
        let s = shelf.join("saves/fangames/Mario/SMM2Recomp");
        let mut kept: Vec<String> = walkdir::WalkDir::new(&s).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.path().strip_prefix(&s).unwrap().to_string_lossy().into_owned()).collect();
        kept.sort();
        assert_eq!(kept, ["data/mods/a/mod.ini", "data/save/save_1/course.bin", "data/smm2.ini", "game/own.cfg"]);
        // another PC, before its first start
        fs::remove_dir_all(&data).unwrap();
        assert_eq!(saves::restore_outside(&cfg, &g).unwrap(), 3);
        // (never set up by hand there: its things are in the game's own folder)
        let own = here.join("data");
        assert_eq!(start_env(&cfg, &g), Some(("LARECOMP_DATA_ROOT", own.clone())));
        assert_eq!(fs::read_to_string(own.join("save/save_1/course.bin")).unwrap(), "save/save_1/course.bin");
        // sent to a server: the link goes as the file it leads to
        let sent = t.path().join("sent");
        let mut r = crate::folder_stream::Sender::new(&there).unwrap();
        let m = crate::folder_stream::receive(&mut r, &sent, &Default::default(), &mut |_| {}).unwrap();
        assert!(m.contains_key("python/bin/python3") && crate::shelf::is_native(&sent.join("python/bin/python3")));
        std::env::remove_var("XDG_DATA_HOME");
    }

    /// Set up without Steam-Fan first: its things move into the game's folder when it's started, and
    /// the program is told so. Not while another copy of it needs them.
    #[cfg(unix)]
    #[test]
    fn a_recomps_things_move_into_its_own_folder() {
        use crate::{library, saves, Kind, Platform};
        use std::os::unix::fs::PermissionsExt;
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("home"));
        std::env::set_var("XDG_CACHE_HOME", t.path().join("cache"));
        let shelf = t.path().join("shelf");
        let cfg = Config { shelf: shelf.to_string_lossy().into(), recomp_local: t.path().join("pc").to_string_lossy().into(), ..Default::default() };
        fs::create_dir_all(shelf.join("fangames")).unwrap();
        for v in ["Maker 2", "Maker 2 old"] {
            let p = shelf.join("recomps/Mario").join(v).join("smm2recomp");
            // writes down where it was told its things are
            put_file(p.clone(), "#!/bin/sh\nprintf %s \"$LARECOMP_DATA_ROOT\" > told.txt\nprintf new > \"$LARECOMP_DATA_ROOT/save/new.bin\"\n");
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut db = Db::open(&t.path().join("library.db")).unwrap();
        library::refresh(&cfg, &mut db, false, |_| {}).unwrap();
        for g in db.games().unwrap() {
            db.set_program(&g.id, "smm2recomp", Platform::Linux).unwrap();
        }
        let find = |n: &str| db.games().unwrap().into_iter().find(|g| g.name == n).unwrap();
        let (g, old) = (find("Maker 2"), find("Maker 2 old"));
        assert_eq!((g.kind, g.program.as_str()), (Kind::Recomp, "smm2recomp"));
        for g in [&g, &old] {
            library::install(&cfg, &db, g, &Default::default(), &mut |_| {}).unwrap();
        }
        let (usual, own) = (t.path().join("home/smm2recomp"), g.local_path(&cfg).join("data"));
        assert_eq!(move_in(&cfg, &db, &g).unwrap(), None, "nothing there");
        let u = usual.display().to_string();
        put_file(usual.join("extracted/smm2game.so"), "game");
        put_file(usual.join("save/course.bin"), "save");
        put_file(usual.join("launcher.ini"), &format!("# {u}\ngame=/elsewhere/a.xci\nkeys={u}2/k\nsmm1={u}/smm1\r\nupdate_check=1"));
        // the other copy on this PC uses them too
        assert_eq!(move_in(&cfg, &db, &g).unwrap(), None);
        fs::remove_dir_all(old.local_path(&cfg)).unwrap();
        // a copy started without Steam-Fan is running
        let mut other = std::process::Command::new("sleep").arg("60").current_dir(&usual).spawn().unwrap();
        let busy = move_in(&cfg, &db, &g);
        other.kill().unwrap();
        other.wait().unwrap();
        assert!(busy.is_err() && usual.is_dir() && !own.exists());
        // a link its owner made
        let real = t.path().join("big disk");
        fs::rename(&usual, &real).unwrap();
        std::os::unix::fs::symlink(&real, &usual).unwrap();
        assert_eq!(move_in(&cfg, &db, &g).unwrap(), None);
        fs::remove_file(&usual).unwrap();
        fs::rename(&real, &usual).unwrap();
        // started
        crate::launch::run_program(&cfg, &db, &g, &[g.local_path(&cfg).join("smm2recomp").to_string_lossy().into_owned()]).unwrap();
        let o = own.display().to_string();
        assert_eq!(fs::read_to_string(g.local_path(&cfg).join("told.txt")).unwrap(), o);
        assert!(!usual.exists());
        assert_eq!(all(&own), ["extracted/smm2game.so", "launcher.ini", "save/course.bin", "save/new.bin"]);
        assert_eq!(fs::read_to_string(own.join("launcher.ini")).unwrap(), format!("# {u}\ngame=/elsewhere/a.xci\nkeys={u}2/k\nsmm1={o}/smm1\r\nupdate_check=1"));
        assert!(!unfinished(&cfg, &g));
        let kept = all(&g.save_path(&cfg));
        assert!(kept.contains(&"data/save/course.bin".to_string()) && kept.contains(&"data/save/new.bin".to_string()), "{kept:?}");
        assert!(!kept.iter().any(|f| f.contains("smm2game") || f.contains("launcher.ini")), "{kept:?}");
        // the usual place comes back (the program started by hand): the game keeps its own
        put_file(usual.join("save/course.bin"), "other");
        assert_eq!(move_in(&cfg, &db, &g).unwrap(), None);
        assert_eq!(fs::read_to_string(own.join("save/course.bin")).unwrap(), "save");
        saves::backup(&cfg, &g).unwrap();
        std::env::remove_var("XDG_DATA_HOME");
        std::env::remove_var("XDG_CACHE_HOME");
    }

    fn put_file(p: PathBuf, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn all(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = walkdir::WalkDir::new(dir).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.path().strip_prefix(dir).unwrap().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    fn run(cfg: &Config, db: &Db, g: &Game) -> String {
        send(cfg, db, g, &Default::default(), &mut |_| {}, &mut |_| {}).unwrap()
    }

    /// Set up on one PC, its finished game goes to the shelf: another PC plays it right away. Saves
    /// go with the saves, and what's only good on the first PC stays there.
    #[cfg(unix)]
    #[test]
    fn a_finished_recomp_goes_to_the_shelf_and_plays_on_another_pc() {
        use crate::{library, saves, Kind, Platform};
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("home"));
        let shelf = t.path().join("shelf");
        let pc = |n: &str| Config { shelf: shelf.to_string_lossy().into(), recomp_local: t.path().join(n).to_string_lossy().into(), ..Default::default() };
        let (one, two) = (pc("pc1"), pc("pc2"));
        let there = shelf.join("recomps/Mario/3D World");
        put_file(there.join(CARD), SUPER3D);
        elf(&there.join("Super3D"));
        elf(&there.join("Super3D-launcher"));
        fs::create_dir_all(shelf.join("fangames")).unwrap();
        let mut db = Db::open(&t.path().join("library.db")).unwrap();
        library::refresh(&one, &mut db, false, |_| {}).unwrap();
        let mut g = db.games().unwrap().remove(0);
        assert_eq!((g.id.as_str(), g.kind), ("recomp:Mario/3D World", Kind::Recomp));
        (g.program, g.platform) = ("Super3D".into(), Platform::Linux);
        let sums = crate::integrity::hash_tree(&there, &Default::default(), &mut |_| {}).unwrap();
        crate::integrity::write(&crate::integrity::manifest_path(&one, &g), &sums).unwrap();
        library::install(&one, &db, &g, &Default::default(), &mut |_| {}).unwrap();
        let here = g.local_path(&one);
        assert!(here.starts_with(t.path().join("pc1")) && unfinished(&one, &g));
        let l = look(&one, &g).unwrap();
        assert_eq!((l.on_pc, l.finished, l.shelf.builds, l.shelf.finished), (true, false, true, false));
        assert!(send(&one, &db, &g, &Default::default(), &mut |_| {}, &mut |_| {}).is_err(), "nothing to send yet");
        // its setup ran, and it was played
        for f in ["game/libsuper3d_game.so", "extract/romfs/a.szs", "mods/00-wide/.layout", "user/save/GameData.bin", "pc-settings.ini", "nx.log", "nx.log.prev", "nvn_trace.txt", "pipelines_gpl_10de.bin", "shader_prepare_gpl_10de.done"] {
            put_file(here.join("data").join(f), f);
        }
        let l = look(&one, &g).unwrap();
        assert_eq!((l.finished, l.files), (true, 3));
        assert!(run(&one, &db, &g).contains("3 files"));
        assert_eq!(all(&there.join("data")), ["extract/romfs/a.szs", "game/libsuper3d_game.so", "mods/00-wide/.layout"]);
        let l = look(&one, &g).unwrap();
        assert_eq!((l.shelf.finished, l.files), (true, 0));
        assert!(run(&one, &db, &g).contains("already"));
        // the checksums know them too, and nothing of it is taken for a save
        assert!(crate::integrity::read(&crate::integrity::manifest_path(&one, &g)).unwrap().contains_key("data/extract/romfs/a.szs"));
        saves::backup(&one, &g).unwrap();
        assert_eq!(all(&shelf.join("saves/recomps/Mario/3D World")), ["game/data/pc-settings.ini", "game/data/user/save/GameData.bin"]);
        // another PC: finished, with the save
        library::install(&two, &db, &g, &Default::default(), &mut |_| {}).unwrap();
        let there2 = g.local_path(&two);
        assert!(!unfinished(&two, &g));
        assert_eq!(card(&there2).unwrap().start(&there2).0, ["--play"]);
        assert!(there2.join("data/user/save/GameData.bin").is_file() && !there2.join("data/nx.log").exists());
        // only what this game builds is taken
        let bad = t.path().join("bad");
        put_file(bad.join("Super3D"), "x");
        let m = crate::integrity::hash_tree(&bad, &Default::default(), &mut |_| {}).unwrap();
        assert!(put(&one, &g, &bad, &m, None).is_err());

        // one that keeps its things outside its folder: they go in the game's folder on the shelf
        let there = shelf.join("recomps/Mario/Maker 2");
        elf(&there.join("smm2recomp"));
        library::refresh(&one, &mut db, false, |_| {}).unwrap();
        let mut g = db.games().unwrap().into_iter().find(|g| g.name == "Maker 2").unwrap();
        (g.program, g.platform) = ("smm2recomp".into(), Platform::Linux);
        library::install(&one, &db, &g, &Default::default(), &mut |_| {}).unwrap();
        let set_up = t.path().join("home/smm2recomp");
        for f in ["extracted/exefs/main", "gamelib/smm2game.so", "fonts/a.bfttf", "launcher.ini", "ocw-config.json", "smm2recomp.log", "logs/a.txt", "extracted/.gamebuild/sdk/sdk_1.o", "extracted/romfs/cache/pipeline.log", "cache/vk_pipelines.bin", "save/course.bin", "smm2.ini", "smm1/base/meta/meta.xml", "server/accounts.json", "server/hundred_runs/1.json", "server/cache/a.z", "coursepack/pack.json", "costumes-owned.txt"] {
            put_file(set_up.join(f), f);
        }
        assert_eq!(start_env(&one, &g), None, "set up by hand: it stays where it is");
        assert!(look(&one, &g).unwrap().finished);
        run(&one, &db, &g);
        assert_eq!(all(&there.join("data")), ["extracted/exefs/main", "extracted/romfs/cache/pipeline.log", "fonts/a.bfttf", "gamelib/smm2game.so", "smm1/base/meta/meta.xml"]);
        saves::backup(&one, &g).unwrap();
        let saved = ["data/costumes-owned.txt", "data/save/course.bin", "data/server/accounts.json", "data/server/hundred_runs/1.json", "data/smm2.ini"];
        assert_eq!(all(&shelf.join("saves/recomps/Mario/Maker 2")), saved);
        fs::remove_dir_all(&set_up).unwrap();
        library::install(&two, &db, &g, &Default::default(), &mut |_| {}).unwrap();
        assert_eq!(saves::restore_outside(&two, &g).unwrap(), 5);
        let own = g.local_path(&two).join("data");
        assert_eq!(start_env(&two, &g), Some(("LARECOMP_DATA_ROOT", own.clone())));
        assert!(!unfinished(&two, &g) && own.join("save/course.bin").is_file());
        // played there: only the save comes back, not gigabytes of game
        put_file(own.join("save/course2.bin"), "new");
        put_file(own.join("cache/x"), "x");
        saves::backup(&two, &g).unwrap();
        let now = all(&shelf.join("saves/recomps/Mario/Maker 2"));
        assert!(now.len() == 6 && now.contains(&"data/save/course2.bin".to_string()), "{now:?}");
        std::env::remove_var("XDG_DATA_HOME");
    }

    /// The Recomps section: groups like fan games have, and one put there by hand without a group.
    /// A fan game moves in with its saves and this PC's copy.
    #[test]
    fn recomps_have_a_section_of_their_own() {
        use crate::{library, Kind};
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_CACHE_HOME", t.path().join("cache"));
        std::env::set_var("XDG_DATA_HOME", t.path().join("home"));
        let shelf = t.path().join("shelf");
        let at = |s: &str| t.path().join(s).to_string_lossy().into_owned();
        let cfg = Config { shelf: at("shelf"), fan_local: at("fan"), recomp_local: at("rec"), ..Default::default() };
        elf(&shelf.join("recomps/Zelda64Recompiled/Zelda64Recompiled"));
        put_file(shelf.join("recomps/Zelda64Recompiled/assets/a.bin"), "a");
        elf(&shelf.join("fangames/Mario/3D World (Recomp)/Super3D"));
        put_file(shelf.join("saves/fangames/Mario/3D World (Recomp)/game/data/user/save/a.bin"), "save");
        let mut db = Db::open(&t.path().join("library.db")).unwrap();
        library::refresh(&cfg, &mut db, false, |_| {}).unwrap();
        let ids = |db: &Db| { let mut v: Vec<String> = db.games().unwrap().into_iter().map(|g| g.id).collect(); v.sort(); v };
        assert_eq!(ids(&db), ["fan:Mario/3D World (Recomp)", "recomp:Zelda64Recompiled"]);
        let g = db.games().unwrap().into_iter().find(|g| g.kind == Kind::Fan).unwrap();
        put_file(g.local_path(&cfg).join("Super3D"), "x");
        let id = library::relocate(&cfg, &mut db, &g, Kind::Recomp, "Super Mario Bros", "3D World", "").unwrap();
        assert_eq!(id, "recomp:Super Mario Bros/3D World");
        assert_eq!(ids(&db), ["recomp:Super Mario Bros/3D World", "recomp:Zelda64Recompiled"]);
        assert!(t.path().join("rec/Super Mario Bros/3D World/Super3D").is_file());
        assert!(shelf.join("saves/recomps/Super Mario Bros/3D World/game/data/user/save/a.bin").is_file());
        let f: Vec<String> = crate::folders::list(&db).unwrap().into_iter().filter(|f| f.kind == Kind::Recomp).map(|f| f.path).collect();
        assert_eq!(f, ["Super Mario Bros"]);
        for (names, yes) in [(&["S/recomplauncher.json"][..], true), (&["S/smm2recomp"], true), (&["Z/Zelda64Recompiled"], true), (&["G/game.exe", "G/recompile.txt"], false)] {
            assert_eq!(looks_like(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>()), yes, "{names:?}");
        }
        std::env::remove_var("XDG_CACHE_HOME");
        std::env::remove_var("XDG_DATA_HOME");
    }

    #[test]
    fn a_download_with_only_such_a_program_is_a_game() {
        let e = |l: &[(&str, u64)]| -> Option<String> {
            let t = tempfile::tempdir().unwrap();
            let z = t.path().join("x.zip");
            let w = zip_of(&z, l);
            w.sync_all().ok();
            crate::import::inspect(&crate::Config::default(), &z).unwrap().found.first().cloned()
        };
        assert_eq!(e(&[("S/README", 900), ("S/smm2recomp", 900_000), ("S/smm2recompBenchmark", 950_000), ("S/py/distlib/w64.exe", 90_000)]).as_deref(), Some("S/smm2recomp"));
        assert_eq!(e(&[("S/game.exe", 900), ("S/server", 900_000)]).as_deref(), Some("S/game.exe"));
    }

    /// A stored .zip with files of these sizes (nothing in them).
    fn zip_of(p: &Path, files: &[(&str, u64)]) -> fs::File {
        use std::io::Write;
        let (mut out, mut dir) = (vec![], vec![]);
        for (name, size) in files {
            let data = vec![0u8; *size as usize];
            let crc = crc32fast::hash(&data);
            let at = out.len() as u32;
            let common = |b: &mut Vec<u8>| {
                b.extend([0u8; 8]); // flags, method, time, date
                b.extend(crc.to_le_bytes());
                b.extend((*size as u32).to_le_bytes());
                b.extend((*size as u32).to_le_bytes());
                b.extend((name.len() as u16).to_le_bytes());
                b.extend([0u8; 2]);
            };
            out.extend(b"PK\x03\x04\x14\x00");
            common(&mut out);
            out.extend(name.as_bytes());
            out.extend(&data);
            dir.extend(b"PK\x01\x02\x14\x00\x14\x00");
            common(&mut dir);
            dir.extend([0u8; 10]);
            dir.extend(at.to_le_bytes());
            dir.extend(name.as_bytes());
        }
        let at = out.len() as u32;
        out.extend(&dir);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((dir.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0u8; 2]);
        let mut f = fs::File::create(p).unwrap();
        f.write_all(&out).unwrap();
        f
    }
}
