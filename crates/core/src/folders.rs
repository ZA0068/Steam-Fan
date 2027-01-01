//! Folders to keep games in order: `<shelf>/fangames/<folder>/<game>`, and one level deeper,
//! `<folder>/<subfolder>/<game>`; the same for non-Steam games. Emulator games keep theirs inside
//! their system, which picks the emulator: `SWITCH/Mario/<game>`, `SWITCH/Mario/3D/<game>`.
//!
//! A folder made in the app holds a marker (`.steam-fan-collection`): it's read as a folder of
//! games even with one game in it or none, and it stays when its last game moves out. Putting a
//! game into a folder is a move (`library::relocate_title`).

use crate::artwork;
use crate::config::{expand, Config};
use crate::db::Db;
use crate::library::{self, move_path};
use crate::shelf::{self, Game, Kind, COLLECTION_MARKER, VERSIONS_MARKER};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Folder {
    pub kind: Kind,
    /// `Sonic`, or `Sonic/Classic`
    pub path: String,
}

/// Every folder, empty ones too, as the shelf was last read.
pub fn list(db: &Db) -> Result<Vec<Folder>> {
    Ok(db
        .folders()?
        .into_iter()
        .filter_map(|f| {
            let (k, path) = f.split_once('/')?;
            let kind = Kind::all().into_iter().find(|x| *x != Kind::Steam && x.folder() == k)?;
            Some(Folder { kind, path: path.to_string() })
        })
        .collect())
}

/// `Sonic › Classic`
fn shown(path: &str) -> String {
    path.replace('/', " › ")
}

/// A folder's path made safe: one or two names, each fine for the shelf; for emulator games,
/// the system first (`SWITCH/Mario`).
fn clean(kind: Kind, path: &str) -> Result<String> {
    if kind == Kind::Steam {
        bail!("Steam games aren't kept in folders");
    }
    let parts: Vec<String> = path.split('/').map(|p| shelf::safe_name(p.trim())).filter(|p| !p.is_empty()).collect();
    let system = usize::from(kind == Kind::Rom);
    if parts.len() <= system || parts.iter().any(|p| p.starts_with('.')) {
        bail!("give the folder a name");
    }
    if parts.len() > 2 + system {
        bail!("folders go two deep: a folder, and folders inside it");
    }
    Ok(parts.join("/"))
}

/// Where a folder is on the shelf. An emulator folder is in its system's games folder.
fn dir_of(cfg: &Config, kind: Kind, path: &str) -> PathBuf {
    match (kind, path.split_once('/')) {
        (Kind::Rom, Some((system, sub))) => shelf::rom_games_root(&cfg.shelf().join("roms").join(system), cfg.emulator(system)).join(sub),
        _ => cfg.shelf().join(kind.folder()).join(path),
    }
}

fn root(cfg: &Config, kind: Kind) -> PathBuf {
    cfg.shelf().join(kind.folder())
}

/// Where the games of this kind are copied to on this PC (emulator games: by system).
fn local_root(cfg: &Config, kind: Kind) -> PathBuf {
    expand(match kind {
        Kind::NonSteam => &cfg.nonsteam_local,
        Kind::Recomp => &cfg.recomp_local,
        Kind::Rom => &cfg.rom_local,
        _ => &cfg.fan_local,
    })
}

/// A game's place among the folders: its path, with the system in front for an emulator game.
pub(crate) fn place_of(g: &Game) -> String {
    match g.kind {
        Kind::Rom => format!("{}/{}", g.system, g.rel),
        _ => g.rel.clone(),
    }
}

/// The games (every version) in a folder or in the folders inside it.
fn inside(db: &Db, kind: Kind, path: &str) -> Result<Vec<Game>> {
    let pre = format!("{path}/");
    Ok(db.games()?.into_iter().filter(|g| g.kind == kind && place_of(g).starts_with(&pre)).collect())
}

/// The same game once its folder `path` is called `new_path`.
fn renamed(g: &Game, path: &str, new_path: &str) -> Game {
    let mut n = g.clone();
    let place = format!("{new_path}{}", &place_of(g)[path.len()..]);
    n.rel = match g.kind {
        Kind::Rom => place.split_once('/').map_or(place.clone(), |(_, r)| r.to_string()),
        _ => place,
    };
    n.id = Game::make_id(n.kind, &n.system, &n.rel);
    n
}

/// A new folder inside a folder (`Sonic/Classic`) that a game is about to be put in: made with
/// the marker, so one game in it isn't taken for the folder itself.
pub(crate) fn ready(cfg: &Config, kind: Kind, dir: &Path) -> Result<()> {
    let deep = dir.strip_prefix(root(cfg, kind)).map_or(false, |r| r.components().count() == 2);
    if !kind.is_program() || !deep || dir.exists() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    fs::write(dir.join(COLLECTION_MARKER), "")?;
    Ok(())
}

/// The folders an emulator game is about to be put in (`Mario`, `Mario/3D` in a system): any
/// folder there without the marker would be taken for a game.
pub(crate) fn ready_rom(cfg: &Config, system: &str, sub: &str) -> Result<()> {
    let mut path = system.to_string();
    for part in sub.split('/').filter(|p| !p.is_empty()) {
        path = format!("{path}/{part}");
        let dir = dir_of(cfg, Kind::Rom, &path);
        if !dir.join(COLLECTION_MARKER).exists() {
            if dir.exists() && something_in(&dir).is_some() {
                bail!("{} is a game, not a folder", shown(&path));
            }
            fs::create_dir_all(&dir)?;
            fs::write(dir.join(COLLECTION_MARKER), "")?;
        }
    }
    Ok(())
}

/// Make a folder (`Sonic`) or a folder inside one (`Sonic/Classic`). Returns its path.
pub fn make(cfg: &Config, db: &mut Db, kind: Kind, path: &str) -> Result<String> {
    let path = clean(kind, path)?;
    if cfg.server_mode() {
        return crate::remote::folder_make(cfg, db, kind, &path);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    if let (Kind::Rom, Some((system, _))) = (kind, path.split_once('/')) {
        if cfg.emulator(system).is_none() {
            bail!("{system} has no emulator in the settings");
        }
    }
    let dir = dir_of(cfg, kind, &path);
    if dir.exists() {
        bail!("{} is already there", shown(&path));
    }
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(COLLECTION_MARKER), "")?;
    library::refresh_after_adding(cfg, db, &dir)?;
    Ok(path)
}

/// Rename a folder (it stays where it is). Its games go along, with their saves and pictures,
/// their copies on this PC, and their Steam entries. Returns its new path.
pub fn rename(cfg: &Config, db: &mut Db, kind: Kind, path: &str, name: &str) -> Result<String> {
    let path = clean(kind, path)?;
    let name = shelf::safe_name(name.trim()).replace('/', "-");
    if name.is_empty() || name.starts_with('.') {
        bail!("give the folder a name");
    }
    let new_path = match path.rsplit_once('/') {
        Some((p, _)) => format!("{p}/{name}"),
        None => name,
    };
    if new_path == path {
        return Ok(path);
    }
    if cfg.server_mode() {
        return crate::remote::folder_rename(cfg, db, kind, &path, &new_path);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let k = kind.folder();
    let shelf = cfg.shelf();
    // emulator saves belong to the whole system: they stay
    let tops: &[&str] = if kind == Kind::Rom { &["artwork", crate::kept::FOLDER, crate::save_history::FOLDER] } else { &["saves", "artwork", crate::kept::FOLDER, crate::save_history::FOLDER, "linux", "windows", "mac"] };
    let mut moves: Vec<(PathBuf, PathBuf)> = vec![(dir_of(cfg, kind, &path), dir_of(cfg, kind, &new_path))];
    moves.extend(tops.iter().map(|top| (shelf.join(top).join(k).join(&path), shelf.join(top).join(k).join(&new_path))));
    if !moves[0].0.is_dir() {
        bail!("{} isn't on the shelf", shown(&path));
    }
    check(&moves, &new_path, &path)?;
    let games = before_rename_here(cfg, db, kind, &path, &new_path)?;
    for (a, b) in &moves {
        move_path(a, b)?;
    }
    let ids = moved_here(cfg, db, kind, &games, &path, &new_path)?;
    library::refresh_after_adding(cfg, db, &moves[0].1)?;
    follow_placements(cfg, db, kind, &path, &new_path, &ids);
    Ok(new_path)
}

/// Before a folder is renamed: nothing on this PC is in the way, and none of its games is
/// running. Returns its games.
pub(crate) fn before_rename_here(cfg: &Config, db: &Db, kind: Kind, path: &str, new_path: &str) -> Result<Vec<Game>> {
    let games = inside(db, kind, path)?;
    check(&here(cfg, kind, path, new_path), new_path, path)?;
    not_running(cfg, &games)?;
    Ok(games)
}

/// What a renamed folder moves on this computer, besides the shelf: the copies of its games,
/// and in server mode this PC's copy of their saves.
fn here(cfg: &Config, kind: Kind, path: &str, new_path: &str) -> Vec<(PathBuf, PathBuf)> {
    let lr = local_root(cfg, kind);
    let mut v = vec![(lr.join(path), lr.join(new_path))];
    if cfg.server_mode() && kind != Kind::Rom {
        let s = cfg.saves_root().join(kind.folder());
        v.push((s.join(path), s.join(new_path)));
    }
    v
}

/// Nothing is moved when something is in the way of any part.
fn check(moves: &[(PathBuf, PathBuf)], new_path: &str, path: &str) -> Result<()> {
    let only_case = new_path.eq_ignore_ascii_case(path);
    for (a, b) in moves {
        if a.exists() && b.exists() && !only_case {
            bail!("{} is already there ({})", shown(new_path), b.display());
        }
    }
    Ok(())
}

fn not_running(cfg: &Config, games: &[Game]) -> Result<()> {
    for g in games {
        let l = g.local_path(cfg);
        if l.exists() && crate::launch::game_running(&l) {
            bail!("{} seems to be running; close it first", g.full_name());
        }
    }
    Ok(())
}

/// After a folder was renamed on the shelf: the copies on this PC, the pictures kept here and
/// the ids the library and Steam know its games by follow. Returns old id -> new id.
pub(crate) fn moved_here(cfg: &Config, db: &mut Db, kind: Kind, games: &[Game], path: &str, new_path: &str) -> Result<HashMap<String, String>> {
    for (a, b) in here(cfg, kind, path, new_path) {
        move_path(&a, &b)?;
    }
    let mut ids = HashMap::new();
    let mut titles = HashSet::new();
    for g in games {
        let n = renamed(g, path, new_path);
        if titles.insert(g.title_id()) {
            // pictures kept here go by the game's id
            let _ = move_path(&artwork::cache_dir(g), &artwork::cache_dir(&n));
            ids.insert(g.title_id(), n.title_id());
        }
        ids.insert(g.id.clone(), n.id.clone());
    }
    for (old, new) in &ids {
        db.rename_game(old, new)?;
    }
    db.log(&format!("{}:{new_path}", kind.prefix()), &format!("folder {} renamed to {}", shown(path), shown(new_path)));
    Ok(ids)
}

/// Games shown in the folder softly, or as a version of a game in it, follow it.
fn follow_placements(cfg: &Config, db: &Db, kind: Kind, path: &str, new_path: &str, ids: &HashMap<String, String>) {
    if kind == Kind::Rom {
        return; // emulator games aren't placed softly
    }
    let Ok(games) = db.games() else { return };
    for t in library::titles(games) {
        if t.game.kind != kind {
            continue;
        }
        let mut info = artwork::info(&t.game);
        let mut p = info.place.clone();
        let g = p.group.trim().trim_matches('/').to_string();
        if g == path || g.starts_with(&format!("{path}/")) {
            p.group = format!("{new_path}{}", &g[path.len()..]);
        }
        if let Some(n) = ids.get(&p.version_of) {
            p.version_of = n.clone();
        }
        if p != info.place {
            info.place = p;
            if let Err(e) = artwork::save_info(cfg, &t.game, &info) {
                eprintln!("{} is still shown in {}: {e:#}", t.game.name, shown(path));
            }
        }
    }
}

/// What a server that puts folders in the trash says it knows.
pub const TRASH_FEATURE: &str = "folder-trash";

/// What a folder still holds that's no game Steam-Fan knows.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Left {
    /// What's right in it, by name.
    pub names: Vec<String>,
    pub files: usize,
    pub size: u64,
}

/// A folder's path for deleting it: an emulator's system too (`SWITCH`), which isn't made or
/// renamed here.
fn clean_any(kind: Kind, path: &str) -> Result<String> {
    let system = path.trim().trim_matches('/');
    if kind != Kind::Rom || system.contains('/') {
        return clean(kind, path);
    }
    if system.is_empty() || system.starts_with('.') || shelf::safe_name(system) != system {
        bail!("{path:?} isn't a folder of emulator games");
    }
    Ok(system.to_string())
}

/// What's left in a folder without games, to ask about before it goes. Empty: nothing is.
pub fn left_in(cfg: &Config, kind: Kind, path: &str) -> Result<Left> {
    let path = clean_any(kind, path)?;
    if cfg.server_mode() {
        return crate::remote::folder_left(cfg, kind, &path);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let mut left = Left::default();
    for e in fs::read_dir(dir_of(cfg, kind, &path)).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if ours_or_litter(&name) || (e.path().is_dir() && something_in(&e.path()).is_none()) {
            continue;
        }
        for f in walkdir::WalkDir::new(e.path()).into_iter().flatten().filter(|f| f.file_type().is_file()) {
            left.files += 1;
            left.size += f.metadata().map_or(0, |m| m.len());
        }
        left.names.push(name);
    }
    left.names.sort_by_key(|n| n.to_lowercase());
    Ok(left)
}

/// Delete a folder that holds no games. One with nothing in it (only what file browsers leave,
/// and empty folders) is gone at once. Other files in it: with `all` it goes into the shelf's
/// trash with them, without it stays.
pub fn delete(cfg: &Config, db: &mut Db, kind: Kind, path: &str, all: bool) -> Result<String> {
    let path = clean_any(kind, path)?;
    if cfg.server_mode() {
        return crate::remote::folder_delete(cfg, db, kind, &path, all);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let dir = dir_of(cfg, kind, &path);
    let n = inside(db, kind, &path)?.iter().map(Game::title_id).collect::<HashSet<_>>().len();
    if n > 0 {
        bail!("{} isn't empty: it holds {n} game{}. Move them out first (drag them onto another folder)", shown(&path), if n == 1 { "" } else { "s" });
    }
    if dir.exists() {
        match something_in(&dir) {
            Some(what) if !all => bail!("{} isn't empty: it holds {what}, which isn't a game. Look at it in your file manager first", shown(&path)),
            Some(_) => crate::trash::put_folder(cfg, kind, &path, &dir)?,
            None => fs::remove_dir_all(&dir)?,
        }
    }
    // what's left of it elsewhere, when empty (saves are never deleted)
    let shelf = cfg.shelf();
    for p in [shelf.join("artwork").join(kind.folder()).join(&path), local_root(cfg, kind).join(&path)] {
        let _ = fs::remove_dir(p);
    }
    library::refresh_after_adding(cfg, db, &dir)?;
    Ok(path)
}

/// Steam-Fan's own markers, and what file browsers leave.
fn ours_or_litter(name: &str) -> bool {
    [COLLECTION_MARKER, VERSIONS_MARKER].contains(&name) || crate::trash::LITTER.contains(&name)
}

/// The first thing in a folder that's more than Steam-Fan's markers, file-browser litter and
/// empty folders.
pub(crate) fn something_in(dir: &Path) -> Option<String> {
    for e in fs::read_dir(dir).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if ours_or_litter(&name) {
            continue;
        }
        if e.path().is_dir() {
            if let Some(x) = something_in(&e.path()) {
                return Some(format!("{name}/{x}"));
            }
        } else {
            return Some(name);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"MZ").unwrap();
    }

    fn setup() -> (tempfile::TempDir, Config, Db) {
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let cfg = Config {
            shelf: t.path().join("shelf").to_string_lossy().into(),
            fan_local: t.path().join("pc").to_string_lossy().into(),
            // never the real folders of whoever runs the tests
            nonsteam_local: t.path().join("nonsteam-pc").to_string_lossy().into(),
            recomp_local: t.path().join("recomps-pc").to_string_lossy().into(),
            rom_local: t.path().join("roms-pc").to_string_lossy().into(),
            ..Default::default()
        };
        fs::create_dir_all(cfg.shelf().join("fangames")).unwrap();
        let db = Db::open_default().unwrap();
        (t, cfg, db)
    }

    fn read(cfg: &Config, db: &mut Db) -> Vec<Game> {
        library::refresh(cfg, db, false, |_| {}).unwrap();
        db.games().unwrap()
    }

    fn paths(db: &Db) -> Vec<String> {
        list(db).unwrap().into_iter().map(|f| f.path).collect()
    }

    fn title(db: &Db, id: &str) -> library::Title {
        library::titles(db.games().unwrap()).into_iter().find(|t| t.id() == id).unwrap_or_else(|| panic!("{id} isn't in the library"))
    }

    /// Move a game (all its versions) into a folder, like dropping it there.
    fn put(cfg: &Config, db: &mut Db, id: &str, folder: &str, name: &str) -> String {
        let t = title(db, id);
        library::relocate_title(cfg, db, &t, Kind::Fan, folder, name).unwrap()
    }

    #[test]
    fn a_made_folder_shows_empty_and_keeps_games_with_their_versions() {
        let _env = crate::env_lock();
        let (_t, cfg, mut db) = setup();
        let s = cfg.shelf();
        touch(&s.join("fangames/Sonic/Spark/Spark.exe"));
        touch(&s.join("fangames/Sonic/World/R1/World.exe"));
        touch(&s.join("fangames/Sonic/World/R2/World.exe"));
        read(&cfg, &mut db);

        assert_eq!(make(&cfg, &mut db, Kind::Fan, "Sonic/Classic").unwrap(), "Sonic/Classic");
        assert_eq!(make(&cfg, &mut db, Kind::Fan, "Kirby").unwrap(), "Kirby");
        assert_eq!(paths(&db), ["Kirby", "Sonic", "Sonic/Classic"], "empty folders are listed too");
        assert!(make(&cfg, &mut db, Kind::Fan, "Kirby").unwrap_err().to_string().contains("already there"));
        assert!(make(&cfg, &mut db, Kind::Fan, "A/B/C").unwrap_err().to_string().contains("two deep"));
        assert!(make(&cfg, &mut db, Kind::Fan, "Sonic/Spark/Old").unwrap_err().to_string().contains("two deep"));
        assert!(make(&cfg, &mut db, Kind::Rom, "wii").is_err());

        // one game in it is still a folder with a game, not a game called Classic
        let id = put(&cfg, &mut db, "fan:Sonic/Spark", "Sonic/Classic", "Spark");
        assert_eq!(id, "fan:Sonic/Classic/Spark");
        let spark = db.games().unwrap().into_iter().find(|g| g.id == id).unwrap();
        assert_eq!((spark.group.as_str(), spark.name.as_str()), ("Classic", "Spark"));

        // a game in versions keeps them in there
        let id = put(&cfg, &mut db, "fan:Sonic/World", "Sonic/Classic", "World");
        assert_eq!(id, "fan:Sonic/Classic/World");
        assert_eq!(title(&db, &id).versions.len(), 2, "both versions, still one game");

        // the last game moving out leaves the folder
        put(&cfg, &mut db, "fan:Sonic/Classic/Spark", "Kirby", "Spark");
        put(&cfg, &mut db, "fan:Sonic/Classic/World", "Kirby", "World");
        assert!(paths(&db).contains(&"Sonic/Classic".to_string()));
        assert_eq!(title(&db, "fan:Kirby/World").versions.len(), 2);

        // a folder typed in Move that isn't there yet is made as a folder too
        put(&cfg, &mut db, "fan:Kirby/Spark", "Kirby/Dream", "Spark");
        assert!(db.games().unwrap().iter().any(|g| g.id == "fan:Kirby/Dream/Spark" && g.group == "Dream"));
    }

    #[test]
    fn a_renamed_folder_takes_its_games_saves_pictures_and_copies_along() {
        let _env = crate::env_lock();
        let (_t, cfg, mut db) = setup();
        let s = cfg.shelf();
        make(&cfg, &mut db, Kind::Fan, "Sonic/Classic").unwrap();
        touch(&s.join("fangames/Sonic/Classic/Spark/Spark.exe"));
        touch(&s.join("saves/fangames/Sonic/Classic/Spark/save.dat"));
        touch(&s.join("artwork/fangames/Sonic/Classic/Spark/cover.png"));
        let games = read(&cfg, &mut db);
        let spark = games.iter().find(|g| g.id == "fan:Sonic/Classic/Spark").unwrap().clone();
        touch(&spark.local_path(&cfg).join("Spark.exe"));
        touch(&artwork::cache_dir(&spark).join("cover.png"));

        assert_eq!(rename(&cfg, &mut db, Kind::Fan, "Sonic/Classic", "Retro").unwrap(), "Sonic/Retro");
        assert!(s.join("fangames/Sonic/Retro/Spark/Spark.exe").exists());
        assert!(s.join("fangames/Sonic/Retro").join(COLLECTION_MARKER).exists());
        assert!(s.join("saves/fangames/Sonic/Retro/Spark/save.dat").exists());
        assert!(s.join("artwork/fangames/Sonic/Retro/Spark/cover.png").exists());
        let moved = db.games().unwrap().into_iter().find(|g| g.id == "fan:Sonic/Retro/Spark").expect("in the library by its new path");
        assert_eq!(moved.group, "Retro");
        assert!(moved.local_path(&cfg).join("Spark.exe").exists(), "the copy on this PC went along");
        assert!(artwork::cache_dir(&moved).join("cover.png").exists());
        assert_eq!(db.renames().unwrap().get("fan:Sonic/Classic/Spark").map(String::as_str), Some("fan:Sonic/Retro/Spark"), "Steam is told");

        // the top folder, with what's inside
        assert_eq!(rename(&cfg, &mut db, Kind::Fan, "Sonic", "Sonic Fan").unwrap(), "Sonic Fan");
        assert!(db.games().unwrap().iter().any(|g| g.id == "fan:Sonic Fan/Retro/Spark"));
        assert_eq!(paths(&db), ["Sonic Fan", "Sonic Fan/Retro"]);

        make(&cfg, &mut db, Kind::Fan, "Kirby").unwrap();
        assert!(rename(&cfg, &mut db, Kind::Fan, "Kirby", "Sonic Fan").unwrap_err().to_string().contains("already there"));
        assert!(s.join("fangames/Kirby").exists(), "nothing moved");
    }

    fn game(db: &Db, id: &str) -> Game {
        db.games().unwrap().into_iter().find(|g| g.id == id).unwrap_or_else(|| panic!("{id} isn't in the library"))
    }

    #[test]
    fn emulator_folders_live_in_their_system() {
        let _env = crate::env_lock();
        let (t, mut cfg, mut db) = setup();
        cfg.rom_local = t.path().join("roms-pc").to_string_lossy().into();
        cfg.emulators = vec![crate::config::Emulator { system: "wii".into(), games_dir: String::new(), extensions: vec!["iso".into()], ..Default::default() }];
        let s = cfg.shelf();
        touch(&s.join("roms/wii/Mario Kart.iso"));
        touch(&s.join("roms/wii/Zelda/game.iso"));
        read(&cfg, &mut db);

        assert_eq!(make(&cfg, &mut db, Kind::Rom, "wii/Mario").unwrap(), "wii/Mario");
        assert!(s.join("roms/wii/Mario").join(COLLECTION_MARKER).exists());
        assert!(make(&cfg, &mut db, Kind::Rom, "wii").unwrap_err().to_string().contains("name"), "a system isn't made here");
        assert!(make(&cfg, &mut db, Kind::Rom, "wii/A/B/C").unwrap_err().to_string().contains("two deep"));
        assert!(make(&cfg, &mut db, Kind::Rom, "ps9/X").unwrap_err().to_string().contains("no emulator"));
        let rom_paths = |db: &Db| list(db).unwrap().into_iter().filter(|f| f.kind == Kind::Rom).map(|f| f.path).collect::<Vec<_>>();
        assert_eq!(rom_paths(&db), ["wii", "wii/Mario"]);
        assert!(game(&db, "rom:wii/Zelda").rel == "Zelda", "a folder without the marker is still a game");

        // a game put in it keeps its system (and its emulator), and its copy here follows
        let mk = game(&db, "rom:wii/Mario Kart.iso");
        touch(&mk.local_path(&cfg));
        let id = library::relocate(&cfg, &mut db, &mk, Kind::Rom, "wii/Mario", "Mario Kart", "").unwrap();
        assert_eq!(id, "rom:wii/Mario/Mario Kart.iso");
        let moved = game(&db, &id);
        assert_eq!((moved.system.as_str(), moved.rel.as_str()), ("wii", "Mario/Mario Kart.iso"));
        assert!(s.join("roms/wii/Mario/Mario Kart.iso").is_file());
        assert!(moved.local_path(&cfg).is_file());

        // a folder in it, typed in Move, is made as a folder
        let z = game(&db, "rom:wii/Zelda");
        let id = library::relocate(&cfg, &mut db, &z, Kind::Rom, "wii/Mario/Zelda games", "Zelda", "").unwrap();
        assert_eq!(id, "rom:wii/Mario/Zelda games/Zelda");
        assert_eq!(rom_paths(&db), ["wii", "wii/Mario", "wii/Mario/Zelda games"]);

        assert_eq!(rename(&cfg, &mut db, Kind::Rom, "wii/Mario", "Nintendo").unwrap(), "wii/Nintendo");
        assert!(db.games().unwrap().iter().any(|g| g.id == "rom:wii/Nintendo/Mario Kart.iso"));
        assert!(db.games().unwrap().iter().any(|g| g.id == "rom:wii/Nintendo/Zelda games/Zelda"));
        assert!(t.path().join("roms-pc/wii/Nintendo/Mario Kart.iso").is_file(), "the copy here was renamed along");
        for all in [false, true] {
            assert!(delete(&cfg, &mut db, Kind::Rom, "wii/Nintendo", all).unwrap_err().to_string().contains("holds 2 games"));
            assert!(delete(&cfg, &mut db, Kind::Rom, "wii", all).unwrap_err().to_string().contains("holds 2 games"), "nor its system");
        }
    }

    /// An emulator's system whose games all went: empty it's deleted, with other files it goes
    /// into the trash, and comes back from there.
    #[test]
    fn a_system_without_games_can_go() {
        let _env = crate::env_lock();
        let (_t, mut cfg, mut db) = setup();
        let emu = |system: &str| crate::config::Emulator { system: system.into(), games_dir: "Games".into(), extensions: vec!["nsp".into()], skip: vec!["Tools".into()], ..Default::default() };
        cfg.emulators = vec![emu("Switch"), emu("wii")];
        let s = cfg.shelf();
        fs::create_dir_all(s.join("roms/Switch/Games")).unwrap();
        fs::create_dir_all(s.join("roms/wii/Games/@eaDir")).unwrap();
        touch(&s.join("roms/Switch/Tools/Keys/a.zip"));
        touch(&s.join("roms/Switch/old emulator/run.exe"));
        touch(&s.join("saves/emulators/Switch/0/save.dat"));
        read(&cfg, &mut db);
        let systems = |db: &Db| list(db).unwrap().into_iter().filter(|f| f.kind == Kind::Rom).map(|f| f.path).collect::<Vec<_>>();
        assert_eq!(systems(&db), ["Switch", "wii"]);

        assert_eq!(left_in(&cfg, Kind::Rom, "wii").unwrap(), Left::default());
        delete(&cfg, &mut db, Kind::Rom, "wii", false).unwrap();
        assert!(!s.join("roms/wii").exists());
        assert!(crate::trash::list(&cfg).unwrap().is_empty(), "there was nothing to keep");

        assert_eq!(left_in(&cfg, Kind::Rom, "Switch").unwrap(), Left { names: vec!["old emulator".into(), "Tools".into()], files: 2, size: 4 });
        assert!(delete(&cfg, &mut db, Kind::Rom, "Switch", false).unwrap_err().to_string().contains("isn't empty"));
        assert!(s.join("roms/Switch/Tools/Keys/a.zip").exists());
        delete(&cfg, &mut db, Kind::Rom, "Switch", true).unwrap();
        assert!(!s.join("roms/Switch").exists());
        assert!(systems(&db).is_empty());
        assert!(s.join("saves/emulators/Switch/0/save.dat").exists(), "saves stay");
        let t = crate::trash::list(&cfg).unwrap();
        assert_eq!((t.len(), t[0].name.as_str(), t[0].size, t[0].folder), (1, "Switch", 4, true));

        // there again, with a file of the same name: nothing is lost, it says so
        touch(&s.join("roms/Switch/Tools/Keys/a.zip"));
        assert!(crate::trash::restore(&cfg, &mut db, &t[0].key).unwrap_err().to_string().contains("Tools/Keys/a.zip"));
        fs::remove_file(s.join("roms/Switch/Tools/Keys/a.zip")).unwrap();
        touch(&s.join("roms/Switch/Games/New.nsp"));
        crate::trash::restore(&cfg, &mut db, &t[0].key).unwrap();
        for f in ["Tools/Keys/a.zip", "old emulator/run.exe", "Games/New.nsp"] {
            assert!(s.join("roms/Switch").join(f).exists(), "{f}");
        }
        assert!(crate::trash::list(&cfg).unwrap().is_empty());
        assert_eq!(systems(&db), ["Switch"]);

        for bad in ["", "/", "..", ".hidden", "../saves"] {
            assert!(delete(&cfg, &mut db, Kind::Rom, bad, true).is_err(), "{bad}");
        }
        // (`..` counts for nothing: a folder inside the system, which isn't there)
        let _ = delete(&cfg, &mut db, Kind::Rom, "Switch/../../saves", true);
        assert!(s.join("saves/emulators/Switch/0/save.dat").exists() && s.join("roms/Switch").exists());
        // the same for a folder of fan games
        make(&cfg, &mut db, Kind::Fan, "Sonic/Classic").unwrap();
        touch(&s.join("fangames/Sonic/Classic/notes/readme.txt"));
        delete(&cfg, &mut db, Kind::Fan, "Sonic/Classic", true).unwrap();
        delete(&cfg, &mut db, Kind::Fan, "Sonic", false).unwrap();
        let key = crate::trash::list(&cfg).unwrap()[0].key.clone();
        crate::trash::restore(&cfg, &mut db, &key).unwrap();
        assert!(s.join("fangames/Sonic/Classic/notes/readme.txt").exists());
        assert!(paths(&db).contains(&"Sonic/Classic".to_string()));
    }

    #[test]
    fn two_games_become_versions_of_one() {
        let _env = crate::env_lock();
        let (_t, cfg, mut db) = setup();
        let s = cfg.shelf();
        for g in ["Sonic Mugen", "Sonic Mugen V2"] {
            touch(&s.join(format!("fangames/Sonic/{g}/Sonic MUGEN.exe")));
            touch(&s.join(format!("saves/fangames/Sonic/{g}/game/save.dat")));
            touch(&s.join(format!("artwork/fangames/Sonic/{g}/cover.png")));
            touch(&s.join(format!("artwork/fangames/Sonic/{g}/{}", crate::integrity::FILE)));
        }
        read(&cfg, &mut db);
        for g in ["Sonic Mugen", "Sonic Mugen V2"] {
            touch(&game(&db, &format!("fan:Sonic/{g}")).local_path(&cfg).join("Sonic MUGEN.exe"));
        }
        // V2 was shown softly as a version of the first one
        let v2 = game(&db, "fan:Sonic/Sonic Mugen V2");
        let mut info = artwork::info(&v2);
        info.place.version_of = "fan:Sonic/Sonic Mugen".into();
        artwork::save_info(&cfg, &v2, &info).unwrap();

        let (host, guest) = (title(&db, "fan:Sonic/Sonic Mugen"), title(&db, "fan:Sonic/Sonic Mugen V2"));
        let id = library::make_versions(&cfg, &mut db, &host, &guest, "Sonic Mugen", "V1", "V2").unwrap();
        assert_eq!(id, "fan:Sonic/Sonic Mugen");
        let t = title(&db, &id);
        assert_eq!(t.versions.iter().map(|v| v.version.as_str()).collect::<HashSet<_>>(), HashSet::from(["V1", "V2"]));
        assert!(!db.games().unwrap().iter().any(|g| g.id == "fan:Sonic/Sonic Mugen V2"));
        let f = |p: &str| s.join(p).exists();
        assert!(f("fangames/Sonic/Sonic Mugen/V1/Sonic MUGEN.exe") && f("fangames/Sonic/Sonic Mugen/V2/Sonic MUGEN.exe"));
        assert!(!f("fangames/Sonic/Sonic Mugen V2"));
        assert!(f("saves/fangames/Sonic/Sonic Mugen/V1/game/save.dat") && f("saves/fangames/Sonic/Sonic Mugen/V2/game/save.dat"), "each one's saves");
        assert!(f("artwork/fangames/Sonic/Sonic Mugen/cover.png"), "the game keeps its picture");
        assert!(f("artwork/fangames/Sonic/Sonic Mugen/V2/own/cover.png"), "V2's picture is its own");
        let sums = crate::integrity::FILE;
        assert!(f(&format!("artwork/fangames/Sonic/Sonic Mugen/V1/{sums}")) && f(&format!("artwork/fangames/Sonic/Sonic Mugen/V2/{sums}")), "each version's checksums");
        assert!(!f("artwork/fangames/Sonic/Sonic Mugen V2"));
        for v in &t.versions {
            assert!(v.local_path(&cfg).join("Sonic MUGEN.exe").exists(), "{}: the copy on this PC went along", v.version);
        }
        assert_eq!(artwork::info(&t.versions[0]).place, artwork::Place::default(), "no soft placement left");
        let renames = db.renames().unwrap();
        assert!(!renames.contains_key("fan:Sonic/Sonic Mugen"), "Steam's entry stays the game's");
        assert_eq!(renames.get("fan:Sonic/Sonic Mugen V2").map(String::as_str), Some("fan:Sonic/Sonic Mugen/V2"));

        // a game in versions brings them along; a name the game has gets a number
        for v in ["V2", "R3"] {
            touch(&s.join(format!("fangames/Sonic/Mugen Plus/{v}/Sonic MUGEN.exe")));
        }
        read(&cfg, &mut db);
        let (host, guest) = (title(&db, "fan:Sonic/Sonic Mugen"), title(&db, "fan:Sonic/Mugen Plus"));
        library::make_versions(&cfg, &mut db, &host, &guest, "Sonic Mugen", "", "").unwrap();
        let names: HashSet<String> = title(&db, "fan:Sonic/Sonic Mugen").versions.iter().map(|v| v.version.clone()).collect();
        assert_eq!(names, HashSet::from(["V1", "V2", "V2 (2)", "R3"].map(String::from)));
        assert!(!f("fangames/Sonic/Mugen Plus"));
    }

    /// Super Mario Party Jamboree: one recomp for the Switch version, one for the Switch 2 Edition.
    #[test]
    fn two_recomps_become_versions_of_one() {
        let _env = crate::env_lock();
        let (_t, cfg, mut db) = setup();
        let s = cfg.shelf();
        for (g, program) in [("Jamboree", "Jamboree"), ("Jamboree TV", "smpj")] {
            let dir = s.join(format!("recomps/Mario/{g}"));
            fs::write(dir.join(program).tap_dir(), b"#!/bin/sh\n").unwrap();
            fs::write(dir.join("recomplauncher.json"), format!(r#"{{"name":"{g}","start":{{"program":["{program}"]}},"saves":["{{install}}/data/user"]}}"#)).unwrap();
            touch(&dir.join("data/game/code.so"));
            touch(&s.join(format!("saves/recomps/Mario/{g}/game/data/user/save.dat")));
        }
        read(&cfg, &mut db);
        for (g, program) in [("Jamboree", "Jamboree"), ("Jamboree TV", "smpj")] {
            let here = game(&db, &format!("recomp:Mario/{g}")).local_path(&cfg);
            fs::write(here.join(program).tap_dir(), b"#!/bin/sh\n").unwrap();
            touch(&here.join("data/user/save.dat"));
        }
        let (host, guest) = (title(&db, "recomp:Mario/Jamboree"), title(&db, "recomp:Mario/Jamboree TV"));
        let id = library::make_versions(&cfg, &mut db, &host, &guest, "Jamboree", "Switch", "Switch 2").unwrap();
        assert_eq!(id, "recomp:Mario/Jamboree");

        // read anew, as the server does: still one game, and each version starts its own program
        read(&cfg, &mut db);
        let t = title(&db, &id);
        assert_eq!(t.versions.iter().map(|v| v.version.as_str()).collect::<HashSet<_>>(), HashSet::from(["Switch", "Switch 2"]));
        assert!(!db.games().unwrap().iter().any(|g| g.id == "recomp:Mario/Jamboree TV"));
        for v in &t.versions {
            let program = if v.version == "Switch" { "Jamboree" } else { "smpj" };
            let card = crate::recomps::card(&v.shelf_path(&cfg)).unwrap();
            assert_eq!(card.program(&v.shelf_path(&cfg)).as_deref(), Some(program), "{}", v.version);
            assert!(v.local_path(&cfg).join(program).is_file(), "{}: the copy on this PC went along", v.version);
            assert!(v.local_path(&cfg).join("data/user/save.dat").is_file(), "{}: with its save", v.version);
            assert!(s.join(format!("saves/recomps/Mario/Jamboree/{}/game/data/user/save.dat", v.version)).is_file(), "{}: each one's saves", v.version);
        }
    }

    #[test]
    fn different_games_keep_their_pictures() {
        let _env = crate::env_lock();
        let (_t, cfg, mut db) = setup();
        let s = cfg.shelf();
        for v in ["Grand Metropolis", "VIE"] {
            touch(&s.join(format!("fangames/Sonic/Infinity Engine/{v}/Game.exe")));
        }
        touch(&s.join("artwork/fangames/Sonic/Infinity Engine/cover.png"));
        fs::write(s.join("artwork/fangames/Sonic/Infinity Engine/Grand Metropolis/own/cover.png").tap_dir(), b"GM").unwrap();
        read(&cfg, &mut db);
        assert_eq!(title(&db, "fan:Sonic/Infinity Engine").versions.len(), 2);

        let gm = game(&db, "fan:Sonic/Infinity Engine/Grand Metropolis");
        library::set_separate(&cfg, &mut db, &gm, true).unwrap();
        let art = s.join("artwork/fangames/Sonic/Infinity Engine");
        assert_eq!(fs::read(art.join("Grand Metropolis/cover.png")).unwrap(), b"GM", "its own picture is the game's now");
        assert!(art.join("VIE/cover.png").exists(), "one without its own keeps showing the picture it showed");
        assert!(paths(&db).contains(&"Sonic/Infinity Engine".to_string()), "a folder of games");
        assert!(db.games().unwrap().iter().any(|g| g.id == "fan:Sonic/Infinity Engine/VIE" && g.version.is_empty()));

        let gm = game(&db, "fan:Sonic/Infinity Engine/Grand Metropolis");
        library::set_separate(&cfg, &mut db, &gm, false).unwrap();
        assert_eq!(fs::read(art.join("Grand Metropolis/own/cover.png")).unwrap(), b"GM", "back to a version's own picture");
    }

    trait TapDir {
        fn tap_dir(self) -> Self;
    }
    impl TapDir for PathBuf {
        /// The folder made, the path kept: for `fs::write` into a new folder.
        fn tap_dir(self) -> Self {
            fs::create_dir_all(self.parent().unwrap()).unwrap();
            self
        }
    }

    #[test]
    fn only_a_folder_without_games_is_deleted() {
        let _env = crate::env_lock();
        let (_t, cfg, mut db) = setup();
        let s = cfg.shelf();
        make(&cfg, &mut db, Kind::Fan, "Kirby").unwrap();
        make(&cfg, &mut db, Kind::Fan, "Kirby/Dream").unwrap();
        touch(&s.join("fangames/Kirby/@eaDir/thumb.jpg"));
        touch(&s.join("fangames/Sonic/Spark/Spark.exe"));
        make(&cfg, &mut db, Kind::Fan, "Notes").unwrap();
        touch(&s.join("fangames/Notes/readme.txt"));
        read(&cfg, &mut db);

        assert!(delete(&cfg, &mut db, Kind::Fan, "Sonic", false).unwrap_err().to_string().contains("holds 1 game"));
        assert!(delete(&cfg, &mut db, Kind::Fan, "Notes", false).unwrap_err().to_string().contains("readme.txt"));
        delete(&cfg, &mut db, Kind::Fan, "Kirby", false).unwrap();
        assert!(!s.join("fangames/Kirby").exists());
        assert_eq!(paths(&db), ["Notes", "Sonic"]);
        assert!(s.join("fangames/Sonic/Spark/Spark.exe").exists());
    }
}
