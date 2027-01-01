//! Updates and DLC of emulator games. On these consoles neither changes the game's own files:
//! each is a thing of its own, and an emulator only uses the ones it knows about. Started with
//! nothing but the game, it plays the game as it was first sold.
//!
//! * On the shelf they're found by their ids, not their names: Wii U ones anywhere in the
//!   system's folder (`wiiu`), Switch ones in the game's own folder (`switch`).
//! * This PC gets them with the game, or before the next Play when they were added since. Switch
//!   ones are part of the game's folder; Wii U ones go in `<emulator games>/<system>/Updates and
//!   DLC/`, since what's in a game's folder and not on the shelf is taken for its saves.
//! * Before a game starts, its emulator is shown the newest ones (`use_them`).

use crate::config::{expand, Config};
use crate::db::Db;
use crate::emulators::{Def, Ready};
use crate::shelf::{Game, Kind};
use crate::transfer::{self, Cancel, Progress};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

pub mod switch;
pub mod wiiu;

/// What a server that finds them says it knows.
pub const FEATURE: &str = "extras";
/// How a PC asks the server for one that isn't part of a game: `extra:<system>/<folder>`.
const REMOTE: &str = "extra:";
/// Wii U ones on a PC, in the system's folder.
const KEPT: &str = "Updates and DLC";
/// How deep they're looked for in a system's folder on the shelf.
const DEEP: usize = 5;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Update,
    Dlc,
    /// In the game's own file: an update, DLC or both (Switch).
    Inside,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Extra {
    pub what: What,
    /// Its title id.
    pub id: String,
    pub name: String,
    /// Where it is: in the system's folder (Wii U), or in the game's (Switch).
    pub path: String,
    /// Its version as the console counts, and as it's shown.
    pub number: u64,
    pub version: String,
    pub size: u64,
    pub mtime: i64,
    /// Files that belong to it and aren't there: a download that never finished.
    #[serde(default)]
    pub missing: usize,
    /// How many titles are in its file.
    #[serde(default)]
    pub titles: usize,
}

/// What was found for a game, on the shelf or on this PC.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Found {
    /// The game's title id ("": it can't be read).
    pub id: String,
    pub extras: Vec<Extra>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum System {
    WiiU,
    Switch,
}

/// None: a game whose emulator has nothing of the kind.
fn system(cfg: &Config, g: &Game) -> Option<System> {
    if g.kind != Kind::Rom {
        return None;
    }
    let id = crate::launch::rom_emulator(cfg, g).or_else(|| crate::emulators::for_system(&g.system.to_lowercase()))?.id;
    match id {
        "cemu" => Some(System::WiiU),
        "ryujinx" => Some(System::Switch),
        _ => None,
    }
}

// ---------------------------------------------------------------- the shelf

fn system_dir(cfg: &Config, system: &str) -> PathBuf {
    cfg.shelf().join("roms").join(system)
}

/// The Wii U titles on the shelf. Looking through all of it takes a moment, so it's kept a while.
fn shelf_titles(dir: &Path) -> Vec<wiiu::Title> {
    static SEEN: Mutex<Option<(Instant, PathBuf, Vec<wiiu::Title>)>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, d, t)) = seen.as_ref() {
        if d == dir && at.elapsed().as_secs() < 60 {
            return t.clone();
        }
    }
    let t = wiiu::titles(dir, DEEP);
    *seen = Some((Instant::now(), dir.into(), t.clone()));
    t
}

fn extra(t: &wiiu::Title, what: What, root: &Path) -> Extra {
    Extra {
        what,
        id: format!("{:016x}", t.id),
        name: t.dir.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        path: t.dir.strip_prefix(root).unwrap_or(&t.dir).to_string_lossy().replace('\\', "/"),
        number: t.version as u64,
        version: format!("v{}", t.version),
        size: transfer::dir_size(&t.dir),
        mtime: 0,
        missing: t.missing,
        titles: 1,
    }
}

fn wiiu_found(id: Option<u64>, titles: &[wiiu::Title], root: &Path) -> Found {
    let Some(id) = id else { return Found::default() };
    let extras = titles.iter().filter(|t| t.low() == id as u32).filter_map(|t| Some(extra(t, t.what()?, root))).collect();
    Found { id: format!("{id:016x}"), extras }
}

/// The updates and DLC the shelf itself has for a game (the server's part, or a PC's that mounts
/// the shelf). None: this kind of game has none.
pub fn on_shelf(cfg: &Config, g: &Game) -> Option<Found> {
    let dir = g.shelf_path(cfg);
    Some(match system(cfg, g)? {
        System::WiiU => {
            let root = system_dir(cfg, &g.system);
            wiiu_found(wiiu::game_id(&dir.join(&g.program)), &shelf_titles(&root), &root)
        }
        System::Switch if dir.is_file() => switch::find(&dir, "", None),
        System::Switch => switch::find(&dir, &g.program, None),
    })
}

/// The folder behind an id a PC asked the server for (`extra:WIIU/GAMES/…`). None: not such an id.
pub fn remote_folder(cfg: &Config, id: &str) -> Option<Result<PathBuf>> {
    let (system, rel) = id.strip_prefix(REMOTE)?.split_once('/')?;
    if system.is_empty() || system.starts_with('.') || system.contains('\\') {
        return Some(Err(anyhow::anyhow!("no such system: {system}")));
    }
    Some(wiiu::checked(&system_dir(cfg, system), rel))
}

/// What the shelf has, from wherever this PC gets its games.
fn from_shelf(cfg: &Config, g: &Game) -> Result<Found> {
    if cfg.server_mode() {
        return crate::remote::extras(cfg, g);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    Ok(on_shelf(cfg, g).unwrap_or_default())
}

// ---------------------------------------------------------------- this PC

fn kept_dir(cfg: &Config, system: &str) -> PathBuf {
    expand(&cfg.rom_local).join(system).join(KEPT)
}

/// The Wii U ones on this PC (whole ones: a copy that was stopped has no marker yet).
fn kept(cfg: &Config, system: &str) -> Vec<wiiu::Title> {
    wiiu::titles(&kept_dir(cfg, system), 1).into_iter().filter(|t| t.dir.join(crate::saves::MARKER).is_file()).collect()
}

fn on_pc(cfg: &Config, g: &Game, sys: System) -> Found {
    let dir = g.local_path(cfg);
    match sys {
        System::WiiU => wiiu_found(wiiu::game_id(&dir.join(&g.program)), &kept(cfg, &g.system), &kept_dir(cfg, &g.system)),
        System::Switch if dir.exists() => switch::find(&dir, &g.program, crate::switch_updates::learned(&g.id)),
        System::Switch => Found::default(),
    }
}

/// Of all of a game's updates the newest, and of each DLC the newest (`by`: their versions, the
/// other's being newer).
fn best(all: &[Extra]) -> Vec<&Extra> {
    let mut out: Vec<&Extra> = vec![];
    for e in all.iter().filter(|e| e.what != What::Inside && e.missing == 0) {
        match out.iter_mut().find(|b| b.id == e.id) {
            Some(b) if newer(e, b) => *b = e,
            Some(_) => {}
            None => out.push(e),
        }
    }
    out
}

fn newer(a: &Extra, b: &Extra) -> bool {
    if a.number != 0 && b.number != 0 {
        return a.number > b.number;
    }
    let v = |e: &Extra| e.version.trim_start_matches('v').split('.').map(|n| n.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    (v(a), a.mtime) > (v(b), b.mtime)
}

/// The updates and DLC the shelf has for a game that this PC should have too, and doesn't.
pub fn missing(cfg: &Config, g: &Game) -> Result<Vec<Extra>> {
    let Some(sys) = system(cfg, g) else { return Ok(vec![]) };
    let shelf = from_shelf(cfg, g)?;
    let here = on_pc(cfg, g, sys);
    Ok(lacking(&shelf, &here).into_iter().cloned().collect())
}

fn lacking<'a>(shelf: &'a Found, here: &Found) -> Vec<&'a Extra> {
    let have = best(&here.extras);
    best(&shelf.extras).into_iter().filter(|e| !have.iter().any(|h| h.id == e.id && !newer(e, h))).collect()
}

/// "its update v64", for people.
pub fn label(e: &Extra) -> String {
    let what = if e.what == What::Dlc { "DLC" } else { "update" };
    if e.version.is_empty() { what.to_string() } else { format!("{what} {}", e.version) }
}

/// Bring these from the shelf to this PC.
pub fn get(cfg: &Config, db: &Db, g: &Game, want: &[Extra], cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    let Some(sys) = system(cfg, g) else { return Ok(()) };
    let need: u64 = want.iter().map(|e| e.size).sum();
    if let Some(free) = transfer::free_space(&expand(&cfg.rom_local)) {
        if need > free {
            bail!("not enough space for the updates and DLC of {}: {} needed, {} free", g.name, transfer::human(need), transfer::human(free));
        }
    }
    for e in want {
        status(&format!("getting its {}", label(e)));
        match sys {
            System::WiiU => {
                let to = kept_dir(cfg, &g.system).join(format!("{} {}", e.id, e.version));
                if cfg.server_mode() {
                    crate::remote::download_tree(cfg, &format!("{REMOTE}{}/{}", g.system, e.path), &to, cancel, cb)?;
                } else {
                    transfer::copy_tree(&wiiu::checked(&system_dir(cfg, &g.system), &e.path)?, &to, &|_| false, cancel, cb)?;
                }
                if wiiu::title(&to).is_none_or(|t| t.missing > 0) {
                    bail!("its {} didn't arrive whole", label(e));
                }
                fs::write(to.join(crate::saves::MARKER), crate::now_stamp())?;
                // the one it takes the place of
                for old in kept(cfg, &g.system).into_iter().filter(|t| format!("{:016x}", t.id) == e.id && t.dir != to) {
                    let _ = fs::remove_dir_all(old.dir);
                }
            }
            System::Switch => {
                let to = g.local_path(cfg).join(&e.path);
                if cfg.server_mode() {
                    crate::remote::game_file(cfg, g, &e.path, e.size, e.mtime, &to, cancel, cb)?;
                } else {
                    transfer::copy_tree(&g.shelf_path(cfg).join(&e.path), to.parent().context("no folder")?, &|_| false, cancel, cb)?;
                }
            }
        }
        db.log(&g.id, &format!("its {} is on this PC now", label(e)));
    }
    Ok(())
}

/// With a game that was just copied to this PC: its updates and DLC too. Never stands in the way
/// of the game itself.
pub fn with_game(cfg: &Config, db: &Db, g: &Game, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) {
    let r = missing(cfg, g).and_then(|want| if want.is_empty() { Ok(()) } else { get(cfg, db, g, &want, cancel, &mut |_| {}, cb) });
    if let Err(e) = r {
        db.log(&g.id, &format!("its updates and DLC aren't on this PC yet: {e:#}"));
    }
}

/// A game was taken off this PC: its updates and DLC go too, unless another copy of it is here.
/// `id`: from `title_id`, asked while the game was still here.
pub fn forget(cfg: &Config, g: &Game, id: Option<u64>) {
    let Some(id) = id else { return };
    let dir = expand(&cfg.rom_local).join(&g.system);
    let another = wiiu::titles(&dir, 2).iter().any(|t| t.id == id);
    for t in wiiu::titles(&kept_dir(cfg, &g.system), 1) {
        if t.low() == id as u32 && !another {
            let _ = fs::remove_dir_all(t.dir);
        }
    }
    let _ = fs::remove_dir(kept_dir(cfg, &g.system));
}

/// A Wii U game's id, from its copy on this PC.
pub fn title_id(cfg: &Config, g: &Game) -> Option<u64> {
    (system(cfg, g)? == System::WiiU).then(|| wiiu::game_id(&g.local_path(cfg).join(&g.program)))?
}

// ---------------------------------------------------------------- playing

/// Before a game starts (after the emulator's settings came from the shelf): show its emulator
/// the newest update and the DLC. What it did, for the game's history.
pub fn use_them(cfg: &Config, g: &Game, d: &Def, ready: &Ready) -> Vec<String> {
    let mut did = vec![];
    let mut say = |r: Result<Option<String>>, what: &str| match r {
        Ok(Some(s)) => did.push(s),
        Ok(None) => {}
        Err(e) => did.push(format!("{what}: {e:#}")),
    };
    let local = g.local_path(cfg);
    match (d.id, system(cfg, g)) {
        ("cemu", Some(System::WiiU)) => {
            let dir = kept_dir(cfg, &g.system);
            let here = kept(cfg, &g.system);
            let own = wiiu::game_id(&local.join(&g.program)).map(|i| i as u32);
            let r = wiiu::show_cemu(ready.data.first().map(|(p, _)| p.as_path()), &dir, &here).map(|new| {
                let mine: Vec<String> = best(&here.iter().filter(|t| Some(t.low()) == own).filter_map(|t| Some(extra(t, t.what()?, &dir))).collect::<Vec<_>>()).into_iter().map(label).collect();
                (new > 0 && !mine.is_empty()).then(|| format!("Cemu uses its {}", mine.join(" and its ")))
            });
            say(r, "Cemu couldn't be shown its updates and DLC");
        }
        ("ryujinx", Some(System::Switch)) => {
            let Some(data) = crate::emulators::data_folder(d, ready) else { return did };
            let rom = if local.is_dir() { local.join(&g.program) } else { local.clone() };
            let learned = crate::switch_updates::learned(&g.id);
            say(crate::switch_updates::choose(&data, &rom, learned), "the game's update couldn't be chosen in Ryujinx");
            let found = switch::find(&local, &g.program, learned);
            if found.id.is_empty() {
                return did;
            }
            say(switch::use_addons(&data, &local, &found).map(|n| (n > 0).then(|| format!("Ryujinx uses its DLC ({n} new on its list)"))), "the game's DLC couldn't be put on Ryujinx's list");
            if switch::packed_waiting(&data, &local, &found) {
                let folder = expand(&cfg.rom_local).join(&g.system);
                say(switch::list_folder(&data, &folder).map(|new| new.then(|| "Ryujinx lists the DLC in the game's own file the next time it's opened by itself".to_string())), "the games' folder couldn't be put on Ryujinx's list");
            }
        }
        _ => {}
    }
    did
}

// ---------------------------------------------------------------- the game's page

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Row {
    #[serde(flatten)]
    pub extra: Extra,
    pub on_shelf: bool,
    pub here: bool,
    /// `used` (from the next Play on), `older` (a newer one is used), `other` (another update was
    /// chosen in the emulator), `off` (turned off there), `broken` (files are missing), `opens`
    /// (the emulator has to be opened by itself once).
    pub state: &'static str,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Look {
    pub emulator: String,
    /// "": the game's id can't be read, so nothing can be matched to it.
    pub id: String,
    pub rows: Vec<Row>,
    pub on_pc: bool,
    /// Where new ones go on the shelf.
    pub place: String,
    /// `file` (beside the game) or `folder` (a folder of its own).
    pub form: String,
    /// Why the shelf couldn't be asked ("": it was).
    pub why: String,
}

/// A game's updates and DLC, for its page. None: this kind of game has none.
pub fn look(cfg: &Config, g: &Game) -> Option<Look> {
    let sys = system(cfg, g)?;
    let on_pc_too = crate::library::is_installed(cfg, g);
    let here = on_pc(cfg, g, sys);
    let (shelf, why) = match from_shelf(cfg, g) {
        Ok(f) => (f, String::new()),
        Err(e) => (Found::default(), format!("{e:#}")),
    };
    let d = crate::launch::rom_emulator(cfg, g);
    let id = if here.id.is_empty() { shelf.id.clone() } else { here.id.clone() };
    let set = d.filter(|d| d.id == "ryujinx" && !id.is_empty()).and_then(|d| crate::emulators::data_here(cfg, d)).map(|data| switch::Set::read(&data, &id).as_played(&g.local_path(cfg).join(&g.program), &id));
    let local = g.local_path(cfg);
    let game = g.shelf_path(cfg);
    Some(Look {
        emulator: d.map(|d| d.name.to_string()).unwrap_or_default(),
        rows: rows(&shelf, &here, set.as_ref(), &local),
        id,
        on_pc: on_pc_too,
        place: match sys {
            System::WiiU => game.parent().unwrap_or(&game).display().to_string(),
            System::Switch => game.display().to_string(),
        },
        form: if sys == System::WiiU { "folder" } else { "file" }.into(),
        why,
    })
}

fn rows(shelf: &Found, here: &Found, set: Option<&switch::Set>, local: &Path) -> Vec<Row> {
    let same = |a: &Extra, b: &Extra| a.id == b.id && a.number == b.number && a.version == b.version && a.what == b.what;
    let mut all: Vec<(Extra, bool, bool)> = shelf.extras.iter().map(|e| (e.clone(), true, here.extras.iter().any(|h| same(h, e)))).collect();
    all.extend(here.extras.iter().filter(|h| !shelf.extras.iter().any(|e| same(h, e))).map(|h| (h.clone(), false, true)));
    let list: Vec<Extra> = all.iter().map(|(e, _, _)| e.clone()).collect();
    let used = best(&list);
    // an update chosen in the emulator by the player ("": none)
    let chosen = set.and_then(|s| s.update.clone());
    // the update in the game's own file is used when there's no other
    let alone = !used.iter().any(|u| u.what == What::Update);
    let mut out: Vec<Row> = all
        .into_iter()
        .map(|(e, on_shelf, here)| {
            let file = local.join(&e.path);
            let newest = used.iter().any(|u| same(u, &e));
            let state = match e.what {
                _ if e.missing > 0 => "broken",
                What::Update | What::Inside if chosen.as_ref().is_some_and(|c| here && !c.is_empty() && Path::new(c) == file) => "used",
                What::Update if chosen.as_ref().is_some_and(|c| c.is_empty() || Path::new(c).is_file()) && here => "other",
                What::Inside if set.is_none_or(|s| s.addon(&file).is_none()) && (e.titles > 1 || e.name.to_lowercase().contains("dlc")) => "opens",
                What::Inside => if alone || e.titles > 1 { "used" } else { "older" },
                What::Dlc if set.is_some_and(|s| s.off(&e.id)) => "off",
                _ if newest => "used",
                _ => "older",
            };
            Row { extra: e, on_shelf, here, state }
        })
        .collect();
    out.sort_by(|a, b| (a.extra.what, a.state != "used").cmp(&(b.extra.what, b.state != "used")).then(b.extra.number.cmp(&a.extra.number)).then(a.extra.name.cmp(&b.extra.name)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::Platform;
    use wiiu::tests::unpacked;

    fn game(system: &str, rel: &str, program: &str) -> Game {
        Game {
            id: Game::make_id(Kind::Rom, system, rel),
            kind: Kind::Rom,
            rel: rel.into(),
            system: system.into(),
            name: rel.into(),
            version: String::new(),
            group: system.into(),
            program: program.into(),
            platform: Platform::Linux,
            appid: 0,
            buildid: String::new(),
            installdir: String::new(),
            size: 0,
            built: 0, packed: false,
        }
    }

    fn setup(t: &Path) -> Config {
        let _ = fs::create_dir_all(t.join("shelf/fangames"));
        Config { shelf: t.join("shelf").to_string_lossy().into(), rom_local: t.join("pc").to_string_lossy().into(), ..Default::default() }
    }

    /// Two updates and DLC on the shelf: a PC gets the newest update and the DLC, once; a newer
    /// one takes the old one's place; they go with the game.
    #[test]
    fn wii_u_ones_come_with_the_game_and_go_with_it() {
        let t = tempfile::tempdir().unwrap();
        let cfg = setup(t.path());
        let db = Db::open(&t.path().join("library.db")).unwrap();
        let games = t.path().join("shelf/roms/WiiU/GAMES");
        unpacked(&games.join("Avengers [ALRPWR]"), "00050000101BE900", "0000");
        fs::write(games.join("Avengers [ALRPWR]/code/a.rpx"), "r").unwrap();
        unpacked(&games.join("Avengers (UPDATE DATA) (v16)"), "0005000E101BE900", "0010");
        unpacked(&games.join("Avengers (UPDATE DATA) (v64)"), "0005000E101BE900", "0040");
        unpacked(&games.join("Avengers (DLC)"), "0005000C101BE900", "0050");
        unpacked(&games.join("Other (UPDATE DATA)"), "0005000E101C9500", "00D0");
        let g = game("WiiU", "Avengers [ALRPWR]", "code/a.rpx");
        crate::library::install(&cfg, &db, &g, &Cancel::default(), &mut |_| {}).unwrap();
        let kept = t.path().join("pc/WiiU/Updates and DLC");
        let names = || {
            let mut n: Vec<String> = fs::read_dir(&kept).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
            n.sort();
            n
        };
        assert_eq!(names(), ["0005000c101be900 v80", "0005000e101be900 v64"]);
        assert!(missing(&cfg, &g).unwrap().is_empty());
        let l = look(&cfg, &g).unwrap();
        assert_eq!(l.id, "00050000101be900");
        assert_eq!(l.rows.iter().map(|r| (r.extra.version.as_str(), r.on_shelf, r.here, r.state)).collect::<Vec<_>>(), [("v64", true, true, "used"), ("v16", true, false, "older"), ("v80", true, true, "used")]);
        // the game's own copy has nothing new in it that would be sent as saves
        assert!(transfer::changed_files(&g.local_path(&cfg), &g.shelf_path(&cfg), &|r| r.to_string_lossy().starts_with(".steam-fan")).unwrap().is_empty());
        // a copy that was stopped isn't used, and is finished the next time
        fs::remove_file(kept.join("0005000c101be900 v80").join(crate::saves::MARKER)).unwrap();
        assert_eq!(missing(&cfg, &g).unwrap().iter().map(label).collect::<Vec<_>>(), ["DLC v80"]);
        with_game(&cfg, &db, &g, &Cancel::default(), &mut |_| {});
        // a newer update on the shelf (its list of titles is read again after a minute)
        let newer = Extra { number: 80, version: "v80".into(), path: "GAMES/new".into(), ..missing_all(&cfg, &g)[0].clone() };
        unpacked(&games.join("new"), "0005000E101BE900", "0050");
        get(&cfg, &db, &g, &[newer], &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        assert_eq!(names(), ["0005000c101be900 v80", "0005000e101be900 v80"]);
        crate::library::remove(&cfg, &db, &g).unwrap();
        assert!(!kept.exists());
        assert!(!g.local_path(&cfg).exists());
        assert!(games.join("Avengers (DLC)/code/app.xml").is_file(), "the shelf keeps its own");
    }

    fn missing_all(cfg: &Config, g: &Game) -> Vec<Extra> {
        from_shelf(cfg, g).unwrap().extras.into_iter().filter(|e| e.what == What::Update).collect()
    }

    #[test]
    fn switch_ones_added_later_come_before_the_next_play() {
        use crate::switch_updates::tests::{nsp, xci};
        let t = tempfile::tempdir().unwrap();
        let cfg = setup(t.path());
        let db = Db::open(&t.path().join("library.db")).unwrap();
        let rom = "Maker 2 [01009B90006DC000]+[v3.0.1].xci";
        let dir = t.path().join("shelf/roms/Switch/Games/Maker 2");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(rom), xci(2, false)).unwrap();
        let g = game("Switch", "Maker 2", rom);
        crate::library::install(&cfg, &db, &g, &Cancel::default(), &mut |_| {}).unwrap();
        assert!(missing(&cfg, &g).unwrap().is_empty());
        assert_eq!(look(&cfg, &g).unwrap().rows[0].state, "used", "the one in its own file");
        fs::write(dir.join("M2 [01009B90006DC800][v393216].nsp"), nsp(&[("a.cnmt.nca", b"x")])).unwrap();
        fs::write(dir.join("M2 [01009B90006DC800][v458752].nsp"), nsp(&[("a.cnmt.nca", b"x")])).unwrap();
        fs::create_dir_all(dir.join("DLC")).unwrap();
        fs::write(dir.join("DLC/M2 [01009B90006DD001][v0].nsp"), nsp(&[("a.nca", b"x")])).unwrap();
        let want = missing(&cfg, &g).unwrap();
        assert_eq!(want.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(), ["DLC/M2 [01009B90006DD001][v0].nsp", "M2 [01009B90006DC800][v458752].nsp"]);
        get(&cfg, &db, &g, &want, &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        assert!(missing(&cfg, &g).unwrap().is_empty());
        let l = look(&cfg, &g).unwrap();
        assert_eq!(l.rows.iter().map(|r| (r.extra.what, r.extra.number, r.here, r.state)).collect::<Vec<_>>(), [(What::Update, 458752, true, "used"), (What::Update, 393216, false, "older"), (What::Dlc, 0, true, "used"), (What::Inside, 0, true, "older")]);
        // opened by itself, Ryujinx picks the update in the game's own file, not knowing the
        // others: the next start changes that, so that's what's shown. Once it knows them, it's a choice
        let (data, local) = (t.path().join("Ryujinx"), g.local_path(&cfg));
        let list = data.join("games/01009b90006dc000/updates.json");
        fs::create_dir_all(list.parent().unwrap()).unwrap();
        let (packed, newest) = (local.join(rom), local.join("M2 [01009B90006DC800][v458752].nsp"));
        let state = |paths: &[&Path]| {
            fs::write(&list, serde_json::json!({ "selected": packed, "paths": paths }).to_string()).unwrap();
            let set = switch::Set::read(&data, "01009b90006dc000").as_played(&packed, "01009b90006dc000");
            let r = rows(&from_shelf(&cfg, &g).unwrap(), &on_pc(&cfg, &g, System::Switch), Some(&set), &local);
            (r.iter().find(|r| r.extra.number == 458752).unwrap().state, r.iter().find(|r| r.extra.what == What::Inside).unwrap().state)
        };
        assert_eq!(state(&[&packed]).0, "used");
        assert_eq!(state(&[&packed, &newest]), ("other", "used"));
    }

    #[test]
    fn the_server_only_gives_updates_and_dlc() {
        let t = tempfile::tempdir().unwrap();
        let cfg = setup(t.path());
        let games = t.path().join("shelf/roms/WiiU/GAMES");
        unpacked(&games.join("Game"), "00050000101BE900", "0000");
        unpacked(&games.join("Its update"), "0005000E101BE900", "0040");
        assert!(remote_folder(&cfg, "rom:WiiU/Game").is_none());
        assert_eq!(remote_folder(&cfg, "extra:WiiU/GAMES/Its update").unwrap().unwrap(), games.join("Its update").canonicalize().unwrap());
        for no in ["extra:WiiU/GAMES/Game", "extra:WiiU/../../secrets", "extra:../roms/WiiU/GAMES/Its update", "extra:/etc"] {
            assert!(remote_folder(&cfg, no).unwrap().is_err(), "{no}");
        }
    }
}
