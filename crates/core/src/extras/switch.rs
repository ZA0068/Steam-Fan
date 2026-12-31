//! Switch add-ons (DLC), for Ryujinx. Like an update, an add-on is a file of its own beside the
//! game, and Ryujinx only uses what's on its list for the game (`games/<title id>/dlc.json`),
//! which names each add-on inside its file. (Updates: `crate::switch_updates`.)
//!
//! Only names and lists are read, nothing that's encrypted. That leaves the add-ons packed into
//! a game's own file (`… [v1.6.0+2DLC].xci`): which part of the file belongs to which can't be
//! told. Ryujinx puts those on its list itself when it opens with the game in its own library, so
//! Steam-Fan makes sure the game's folder is part of that.

use super::{Extra, Found, What};
use crate::switch_updates::{self as updates, about, base, inside, is_update};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// A file with add-ons on Ryujinx's list.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Container {
    path: String,
    #[serde(default)]
    dlc_nca_list: Vec<Part>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Part {
    path: String,
    title_id: u64,
    is_enabled: bool,
}

fn is_addon(id: u64) -> bool {
    id & 0x1000 != 0
}

fn mtime(m: &fs::Metadata) -> i64 {
    crate::transfer::secs(m)
}

/// A game's id, and the updates and add-ons in its folder.
pub fn find(dir: &Path, program: &str, learned: Option<u64>) -> Found {
    let rom = if program.is_empty() { dir.to_path_buf() } else { dir.join(program) };
    // one loose file among other games: nothing beside it is its own
    if !dir.is_dir() || !rom.is_file() {
        return Found { id: about(&rom).id.or(learned).map(|i| format!("{:016x}", base(i))).unwrap_or_default(), ..Default::default() };
    }
    let own = about(&rom);
    let id = updates::game_id(&rom, &own, learned);
    let mut found = Found { id: id.map(|i| format!("{i:016x}")).unwrap_or_default(), ..Default::default() };
    let row = |p: &Path, what: What, id: String, version: &updates::Version, titles: usize| {
        let m = fs::metadata(p).ok()?;
        Some(Extra {
            what,
            id,
            name: p.file_name()?.to_string_lossy().into_owned(),
            path: p.strip_prefix(dir).ok()?.to_string_lossy().replace('\\', "/"),
            number: version.number.unwrap_or(0),
            version: version.text(),
            size: m.len(),
            mtime: mtime(&m),
            missing: 0,
            titles,
        })
    };
    if own.titles > 1 {
        found.extras.extend(row(&rom, What::Inside, found.id.clone(), &own.version, own.titles - 1));
    }
    for p in updates::beside(dir, &rom) {
        let a = about(&p);
        let Some(i) = a.id.filter(|i| Some(base(*i)) == id) else { continue };
        let what = if is_update(i) {
            What::Update
        } else if is_addon(i) {
            What::Dlc
        } else {
            continue;
        };
        found.extras.extend(row(&p, what, format!("{i:016x}"), &a.version, a.titles.max(1)));
    }
    found
}

/// Ryujinx's folder for a game.
fn game_dir(data: &Path, id: &str) -> PathBuf {
    data.join("games").join(id)
}

fn read<T: serde::de::DeserializeOwned>(p: &Path) -> Option<T> {
    let b = fs::read(p).ok()?;
    serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).ok()
}

/// What Ryujinx is set to use of these files: the update it has selected (None: nothing was
/// chosen yet), and per file with add-ons whether any is on.
pub struct Set {
    pub update: Option<String>,
    /// Every update on its list.
    known: Vec<String>,
    addons: BTreeMap<String, bool>,
    off: Vec<u64>,
}

impl Set {
    pub fn read(data: &Path, id: &str) -> Set {
        let dir = game_dir(data, id);
        let list: Vec<Container> = read(&dir.join("dlc.json")).unwrap_or_default();
        let list_of_updates: Option<updates::List> = read(&dir.join("updates.json"));
        let known = list_of_updates.as_ref().map(|l| l.paths.clone()).unwrap_or_default();
        let update = list_of_updates.map(|l| l.selected);
        // chosen by Steam-Fan: a newer one takes its place by itself
        let ours = fs::read_to_string(dir.join(updates::OURS)).is_ok_and(|t| Some(t.trim()) == update.as_deref());
        Set {
            update: update.filter(|_| !ours),
            known,
            off: list.iter().flat_map(|c| &c.dlc_nca_list).filter(|p| !p.is_enabled).map(|p| p.title_id).collect(),
            addons: list.into_iter().map(|c| (c.path, c.dlc_nca_list.iter().any(|p| p.is_enabled))).collect(),
        }
    }
    /// What the next start does with it (`updates::choose`): an update Ryujinx picked by itself,
    /// without knowing the newest one here, isn't the player's choice.
    pub fn as_played(mut self, rom: &Path, id: &str) -> Set {
        let newest = u64::from_str_radix(id, 16).ok().and_then(|i| updates::newest(rom, i, &about(rom)));
        if newest.is_some_and(|(p, _)| !self.known.iter().any(|k| Path::new(k) == p)) {
            self.update = None;
        }
        self
    }
    /// Is an add-on in this file on? None: it's not on the list.
    pub fn addon(&self, file: &Path) -> Option<bool> {
        self.addons.get(file.to_string_lossy().as_ref()).copied()
    }
    /// Was this add-on taken off in Ryujinx?
    pub fn off(&self, id: &str) -> bool {
        u64::from_str_radix(id, 16).is_ok_and(|i| self.off.contains(&i))
    }
}

/// The part of an add-on's file that is the add-on (its biggest; the rest describes it).
fn part(p: &Path) -> Option<String> {
    let (name, _, _) = inside(p).into_iter().filter(|(n, _, _)| n.ends_with(".nca") && !n.ends_with(".cnmt.nca")).max_by_key(|(_, _, size)| *size)?;
    Some(format!("/{name}"))
}

/// Before a game starts: put its add-ons on Ryujinx's list (`data`: Ryujinx's folder; `dir`: the
/// game's). One that was turned off in Ryujinx stays off. How many are new on it.
pub fn use_addons(data: &Path, dir: &Path, found: &Found) -> Result<usize> {
    // the newest file of each
    let mut newest: BTreeMap<u64, &Extra> = BTreeMap::new();
    for e in found.extras.iter().filter(|e| e.what == What::Dlc && e.titles == 1) {
        let Ok(id) = u64::from_str_radix(&e.id, 16) else { continue };
        if newest.get(&id).is_none_or(|b| e.number > b.number) {
            newest.insert(id, e);
        }
    }
    if newest.is_empty() {
        return Ok(0);
    }
    let file = game_dir(data, &found.id).join("dlc.json");
    let mut list: Vec<Container> = match fs::read(&file) {
        // (one that can't be read is Ryujinx's to deal with: don't write over it)
        Ok(b) => serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).with_context(|| file.display().to_string())?,
        Err(_) => vec![],
    };
    let before = list.clone();
    let mut new = 0;
    for (id, e) in newest {
        let path = dir.join(&e.path).to_string_lossy().into_owned();
        if list.iter().any(|c| c.path == path && c.dlc_nca_list.iter().any(|p| p.title_id == id)) {
            continue;
        }
        let Some(nca) = part(Path::new(&path)) else { continue };
        let on = !list.iter().flat_map(|c| &c.dlc_nca_list).any(|p| p.title_id == id && !p.is_enabled);
        // an older file of it on this PC (other PCs' files stay on the list: it's shared)
        for c in list.iter_mut().filter(|c| Path::new(&c.path).is_file()) {
            c.dlc_nca_list.retain(|p| p.title_id != id);
        }
        list.retain(|c| !c.dlc_nca_list.is_empty());
        list.push(Container { path, dlc_nca_list: vec![Part { path: nca, title_id: id, is_enabled: on }] });
        new += 1;
    }
    if list != before {
        fs::create_dir_all(file.parent().unwrap())?;
        let part = file.with_extension("json.steam-fan-part");
        fs::write(&part, serde_json::to_vec_pretty(&list)?)?;
        fs::rename(&part, &file)?;
    }
    Ok(new)
}

/// Are there add-ons in the game's own file that Ryujinx has to put on its list itself?
pub fn packed_waiting(data: &Path, dir: &Path, found: &Found) -> bool {
    let Some(e) = found.extras.iter().find(|e| e.what == What::Inside) else { return false };
    // the game and one more: nearly always its update
    (e.titles > 1 || e.name.to_lowercase().contains("dlc")) && Set::read(data, &found.id).addon(&dir.join(&e.path)).is_none()
}

/// Put a folder on Ryujinx's list of game folders. False: it's there (or Ryujinx was never opened).
pub fn list_folder(data: &Path, folder: &Path) -> Result<bool> {
    let file = data.join("Config.json");
    let Some(mut cfg) = read::<serde_json::Value>(&file) else { return Ok(false) };
    let folder = folder.to_string_lossy().into_owned();
    let Some(dirs) = cfg.get_mut("game_dirs").and_then(|d| d.as_array_mut()) else { return Ok(false) };
    if dirs.iter().any(|d| d.as_str() == Some(&folder)) {
        return Ok(false);
    }
    dirs.push(folder.into());
    let part = file.with_extension("json.steam-fan-part");
    fs::write(&part, serde_json::to_vec_pretty(&cfg)?)?;
    fs::rename(&part, &file)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::switch_updates::tests::{nsp, xci};

    const GAME: &str = "010074f013262000";

    struct Pc {
        t: tempfile::TempDir,
    }
    impl Pc {
        fn new(rom: &str, titles: usize) -> Pc {
            let pc = Pc { t: tempfile::tempdir().unwrap() };
            fs::create_dir_all(pc.dir().join("DLC")).unwrap();
            fs::write(pc.dir().join(rom), xci(titles, false)).unwrap();
            pc
        }
        fn dir(&self) -> PathBuf {
            self.t.path().join("Xenoblade 3")
        }
        fn data(&self) -> PathBuf {
            self.t.path().join("data")
        }
        fn addon(&self, name: &str) -> PathBuf {
            let p = self.dir().join("DLC").join(name);
            fs::write(&p, nsp(&[("a.cnmt.nca", b"descr"), ("small.nca", b"s"), ("big.nca", b"the add-on")])).unwrap();
            p
        }
        fn found(&self, rom: &str) -> Found {
            find(&self.dir(), rom, None)
        }
        fn list(&self) -> Vec<Container> {
            read(&self.data().join("games").join(GAME).join("dlc.json")).unwrap()
        }
    }

    #[test]
    fn addons_go_on_the_list_and_stay_off_when_turned_off() {
        let rom = "Xenoblade 3 [010074F013262000][v0].xci";
        let pc = Pc::new(rom, 1);
        let one = pc.addon("X3 DLC 1 [010074F013263001][v0].nsp");
        let two = pc.addon("X3 DLC 2 [010074F013263002][v65536].nsp");
        pc.addon("Another game's [0100000000011001][v0].nsp");
        fs::write(pc.dir().join("X3 [010074F013262800][v458752].nsp"), nsp(&[("a.cnmt.nca", b"x")])).unwrap();
        let f = pc.found(rom);
        assert_eq!(f.id, GAME);
        assert_eq!(f.extras.iter().map(|e| (e.what, e.path.as_str(), e.number)).collect::<Vec<_>>(), [
            (What::Dlc, "DLC/X3 DLC 1 [010074F013263001][v0].nsp", 0),
            (What::Dlc, "DLC/X3 DLC 2 [010074F013263002][v65536].nsp", 65536),
            (What::Update, "X3 [010074F013262800][v458752].nsp", 458752),
        ]);
        assert_eq!(use_addons(&pc.data(), &pc.dir(), &f).unwrap(), 2);
        let l = pc.list();
        assert_eq!(l[0], Container { path: one.to_string_lossy().into(), dlc_nca_list: vec![Part { path: "/big.nca".into(), title_id: 0x010074F013263001, is_enabled: true }] });
        assert_eq!(use_addons(&pc.data(), &pc.dir(), &f).unwrap(), 0, "once");
        // turned off in Ryujinx, and one from another PC on the shared list
        let mut l2 = l.clone();
        l2[1].dlc_nca_list[0].is_enabled = false;
        l2.push(Container { path: "/home/other/x.nsp".into(), dlc_nca_list: vec![Part { path: "/o.nca".into(), title_id: 0x010074F013263001, is_enabled: true }] });
        fs::write(pc.data().join("games").join(GAME).join("dlc.json"), serde_json::to_vec(&l2).unwrap()).unwrap();
        // a newer file of the one that's off
        let newer = pc.addon("X3 DLC 2 [010074F013263002][v131072].nsp");
        let f = pc.found(rom);
        assert_eq!(use_addons(&pc.data(), &pc.dir(), &f).unwrap(), 1);
        let l = pc.list();
        assert_eq!(l.len(), 3);
        assert!(!l.iter().any(|c| c.path == two.to_string_lossy()), "the older file's gone from the list");
        let set = Set::read(&pc.data(), GAME);
        assert_eq!((set.addon(&one), set.addon(&newer), set.addon(&two)), (Some(true), Some(false), None));
        assert!(set.off("010074f013263002") && !set.off("010074f013263001"));
        // a list that can't be read isn't written over
        let file = pc.data().join("games").join(GAME).join("dlc.json");
        fs::write(&file, "{ not a list").unwrap();
        assert!(use_addons(&pc.data(), &pc.dir(), &f).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ not a list");
    }

    #[test]
    fn a_game_without_an_id_is_known_by_what_is_beside_it() {
        let pc = Pc::new("Xenoblade 3.xci", 1);
        assert_eq!(pc.found("Xenoblade 3.xci").id, "");
        pc.addon("DLC 1 [010074F013263001][v0].nsp");
        assert_eq!(pc.found("Xenoblade 3.xci").id, GAME);
        assert_eq!(pc.found("Xenoblade 3.xci").extras.len(), 1);
        pc.addon("Other [0100000000011001][v0].nsp");
        assert_eq!(pc.found("Xenoblade 3.xci").id, "", "two games: can't be told");
    }

    #[test]
    fn addons_in_the_games_own_file_are_ryujinxs_to_list() {
        let rom = "Zelda [010074F013262000][v1.6.0+2DLC].xci";
        let pc = Pc::new(rom, 4);
        let f = pc.found(rom);
        assert_eq!((f.extras[0].what, f.extras[0].titles, f.extras[0].version.as_str()), (What::Inside, 3, "1.6.0"));
        assert!(packed_waiting(&pc.data(), &pc.dir(), &f));
        assert_eq!(use_addons(&pc.data(), &pc.dir(), &f).unwrap(), 0);
        // never opened: nothing to change
        assert!(!list_folder(&pc.data(), pc.t.path()).unwrap());
        fs::create_dir_all(pc.data()).unwrap();
        fs::write(pc.data().join("Config.json"), "\u{feff}{\"version\": 70, \"game_dirs\": [], \"res_scale_custom\": 1.0}").unwrap();
        assert!(list_folder(&pc.data(), pc.t.path()).unwrap());
        assert!(!list_folder(&pc.data(), pc.t.path()).unwrap());
        let c: serde_json::Value = read(&pc.data().join("Config.json")).unwrap();
        assert_eq!((c["version"].as_u64(), c["game_dirs"][0].as_str()), (Some(70), pc.t.path().to_str()));
        // only an update in it: nothing to wait for
        let rom = "Maker [010074F013262000]+[v3.0.1].xci";
        let pc = Pc::new(rom, 2);
        assert!(!packed_waiting(&pc.data(), &pc.dir(), &pc.found(rom)));
    }
}
