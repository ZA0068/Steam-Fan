//! The shelf's trash. A game removed from the shelf waits in it for 30 days, then it's deleted
//! for good; Restore puts it back where it was. Its saves stay where they are (`saves/` on the
//! shelf), so the game added again later finds its progress. Its pictures go with it.
//!
//! `<shelf>/.steam-fan-trash/<key>/` holds `entry.json`, `game/<its folder or file>` and
//! `artwork/`. Places are kept relative to the shelf, so Steam-Fan-Server and a PC that mounts
//! the shelf see the same trash.

use crate::artwork;
use crate::config::Config;
use crate::db::Db;
use crate::library::{self, Title};
use crate::shelf::{self, Game, Kind};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// How long a removed game waits before it's deleted for good.
pub const KEEP_DAYS: u64 = 30;
const DIR: &str = ".steam-fan-trash";
const ENTRY: &str = "entry.json";
const MARKERS: [&str; 2] = [shelf::VERSIONS_MARKER, shelf::COLLECTION_MARKER];
/// What file browsers leave in a folder (Synology's thumbnails, macOS, Windows): a folder
/// holding only these (and Steam-Fan's markers) is empty.
const LITTER: [&str; 3] = ["@eaDir", ".DS_Store", "Thumbs.db"];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Entry {
    /// Its folder in the trash.
    pub key: String,
    /// Its id in the library: the game's, or the version's.
    pub id: String,
    pub name: String,
    pub kind: Option<Kind>,
    /// The version's folder name, when one version was removed on its own.
    pub version: String,
    /// The versions that went with it (0: a game without versions, or one version).
    pub versions: usize,
    /// When it was removed, and when it's deleted for good (seconds since 1970).
    pub removed: u64,
    pub until: u64,
    pub size: u64,
    /// Where it goes back to, and its pictures, relative to the shelf.
    pub from: String,
    pub art_from: String,
    /// The markers of the folder it was in, when that folder was left empty and went too.
    pub markers: Vec<String>,
}

fn root(cfg: &Config) -> PathBuf {
    cfg.shelf().join(DIR)
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// What goes: the game, one of its versions, or the game with all its versions (their folder,
/// as if it were one game).
fn what(t: &Title, only: Option<&str>) -> Result<(Game, Vec<Game>)> {
    if let Some(id) = only.filter(|_| t.versions.len() > 1) {
        let v = t.versions.iter().find(|v| v.id == id).with_context(|| format!("{id} isn't a version of {}", t.game.name))?;
        return Ok((v.clone(), vec![v.clone()]));
    }
    if t.versions.is_empty() {
        return Ok((t.game.clone(), vec![t.game.clone()]));
    }
    let mut w = t.game.clone();
    w.rel = t.game.title_rel();
    w.version.clear();
    w.id = Game::make_id(w.kind, &w.system, &w.rel);
    Ok((w, t.versions.clone()))
}

/// Where the games of its kind are kept (nothing above it is tidied away).
fn kind_root(cfg: &Config, g: &Game) -> PathBuf {
    match g.kind {
        Kind::Rom => shelf::rom_games_root(&cfg.shelf().join("roms").join(&g.system), cfg.emulator(&g.system)),
        k => cfg.shelf().join(k.folder()),
    }
}

fn art_root(cfg: &Config, g: &Game) -> PathBuf {
    let base = cfg.shelf().join("artwork");
    match g.kind {
        Kind::Rom => base.join("roms").join(&g.system),
        k => base.join(k.folder()),
    }
}

/// Remove a game, or one of its versions (`only`, a version's id), from the shelf into its
/// trash. This PC's copy goes first, after its saves are backed up. Returns what to tell.
pub fn remove(cfg: &Config, db: &mut Db, t: &Title, only: Option<&str>) -> Result<String> {
    if t.game.kind == Kind::Steam {
        bail!("Steam games are uninstalled in Steam; the NAS keeps their archive copy");
    }
    if cfg.server_mode() {
        crate::remote::trash_ready(cfg)?;
    } else if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let (w, versions) = what(t, only)?;
    for v in &versions {
        let l = v.local_path(cfg);
        if l.exists() && crate::launch::game_running(&l) {
            bail!("{} seems to be running (or a program is open in its folder); close it first", v.full_name());
        }
    }
    for v in &versions {
        library::remove(cfg, db, v)?;
    }
    if w.version.is_empty() && !t.versions.is_empty() {
        // the folder of versions on this PC, now empty
        let _ = fs::remove_dir(w.local_path(cfg));
    }
    let e = if cfg.server_mode() { crate::remote::trash_remove(cfg, db, &t.game.id, only)? } else { put_away(cfg, db, t, only)? };
    // what this PC kept of its pictures
    let _ = fs::remove_dir_all(if w.version.is_empty() { artwork::cache_dir(&w) } else { crate::own::cache(&w) });
    Ok(format!(
        "{} is in the shelf's trash for {KEEP_DAYS} days (Settings > Trash puts it back); its saves stay on the shelf",
        e.name
    ))
}

/// The shelf's part of `remove`, also what Steam-Fan-Server does.
pub fn put_away(cfg: &Config, db: &mut Db, t: &Title, only: Option<&str>) -> Result<Entry> {
    if t.game.kind == Kind::Steam {
        bail!("Steam games are uninstalled in Steam; the NAS keeps their archive copy");
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    purge(cfg);
    let (w, _) = what(t, only)?;
    let shelf = cfg.shelf();
    let src = w.shelf_path(cfg);
    if !src.exists() {
        bail!("{} is no longer on the shelf", w.full_name());
    }
    let art = if w.version.is_empty() { artwork::shelf_dir(cfg, &w) } else { artwork::version_dir(cfg, &w) };
    let rel = |p: &Path| -> Result<String> {
        Ok(p.strip_prefix(&shelf).with_context(|| format!("{} isn't on the shelf", p.display()))?.to_string_lossy().replace('\\', "/"))
    };
    let at = now();
    let name = w.full_name();
    let base = format!("{at}-{}", shelf::safe_name(&name));
    let (mut key, mut n) = (base.clone(), 1);
    while root(cfg).join(&key).exists() {
        n += 1;
        key = format!("{base}-{n}");
    }
    let dir = root(cfg).join(&key);
    fs::create_dir_all(&dir).with_context(|| format!("cannot make {}", dir.display()))?;
    let mut e = Entry {
        key,
        id: w.id.clone(),
        name,
        kind: Some(w.kind),
        version: w.version.clone(),
        versions: if w.version.is_empty() { t.versions.len() } else { 0 },
        removed: at,
        until: at + KEEP_DAYS * 86_400,
        size: crate::transfer::dir_size(&src),
        from: rel(&src)?,
        art_from: rel(&art)?,
        markers: vec![],
    };
    // written first: whatever happens next, the trash knows where it goes back to
    write(&dir, &e)?;
    let item = dir.join("game").join(src.file_name().context("the game has no name")?);
    if let Err(err) = library::move_path(&src, &item) {
        let _ = fs::remove_dir_all(&dir);
        return Err(err.context(format!("{} was NOT removed", e.name)));
    }
    if let Err(err) = library::move_path(&art, &dir.join("artwork")) {
        // all or nothing: the game goes back
        let _ = library::move_path(&item, &src);
        let _ = fs::remove_dir_all(&dir);
        return Err(err.context(format!("{}'s pictures couldn't be moved, so it was NOT removed", e.name)));
    }
    e.markers = tidy(src.parent(), &kind_root(cfg, &w));
    tidy(art.parent(), &art_root(cfg, &w));
    write(&dir, &e)?;
    db.log(&w.id, &format!("removed from the shelf (in its trash for {KEEP_DAYS} days; the saves stay)"));
    library::refresh_after_adding(cfg, db, &src)?;
    Ok(e)
}

/// Remove the folders a game leaves empty, up to `stop`. Returns the markers the first one had.
fn tidy(from: Option<&Path>, stop: &Path) -> Vec<String> {
    let mut markers = vec![];
    let mut cur = from.map(Path::to_path_buf);
    let mut first = true;
    while let Some(d) = cur {
        if d == stop || !d.starts_with(stop) {
            break;
        }
        let names: Vec<String> = match fs::read_dir(&d) {
            Ok(r) => r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
            Err(_) => break,
        };
        if !names.iter().all(|n| MARKERS.contains(&n.as_str()) || LITTER.contains(&n.as_str())) {
            break;
        }
        if first {
            markers = names.iter().filter(|n| MARKERS.contains(&n.as_str())).cloned().collect();
        }
        for n in &names {
            let p = d.join(n);
            let _ = if p.is_dir() { fs::remove_dir_all(&p) } else { fs::remove_file(&p) };
        }
        if fs::remove_dir(&d).is_err() {
            break;
        }
        first = false;
        cur = d.parent().map(Path::to_path_buf);
    }
    markers
}

fn write(dir: &Path, e: &Entry) -> Result<()> {
    let tmp = dir.join(format!("{ENTRY}.new"));
    fs::write(&tmp, serde_json::to_vec_pretty(e)?)?;
    fs::rename(&tmp, dir.join(ENTRY))?;
    Ok(())
}

fn read(dir: &Path) -> Result<Entry> {
    let p = dir.join(ENTRY);
    let mut e: Entry = serde_json::from_slice(&fs::read(&p).with_context(|| format!("cannot read {}", p.display()))?)?;
    e.key = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(e)
}

/// An entry's folder; nothing outside the trash.
fn entry_dir(cfg: &Config, key: &str) -> Result<PathBuf> {
    if key.is_empty() || key.starts_with('.') || key.contains(['/', '\\']) {
        bail!("{key:?} isn't in the shelf's trash");
    }
    let d = root(cfg).join(key);
    if !d.is_dir() {
        bail!("{key} isn't in the shelf's trash (deleted already?)");
    }
    Ok(d)
}

/// A place inside the shelf (an entry's file could have been edited by hand).
fn inside(rel: &str) -> bool {
    !rel.is_empty() && Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)))
}

fn entries(cfg: &Config) -> Vec<Entry> {
    let mut all: Vec<Entry> = fs::read_dir(root(cfg)).into_iter().flatten().flatten().filter_map(|d| read(&d.path()).ok()).collect();
    all.sort_by(|a, b| b.removed.cmp(&a.removed).then_with(|| a.name.cmp(&b.name)));
    all
}

/// What's in the trash, newest first (and what waited its 30 days is deleted now).
pub fn list(cfg: &Config) -> Result<Vec<Entry>> {
    if cfg.server_mode() {
        return crate::remote::trash_list(cfg);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    purge(cfg);
    Ok(entries(cfg))
}

/// Put it back where it was. Its saves are still there.
pub fn restore(cfg: &Config, db: &mut Db, key: &str) -> Result<String> {
    if cfg.server_mode() {
        return crate::remote::trash_restore(cfg, db, key);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let dir = entry_dir(cfg, key)?;
    let e = read(&dir)?;
    if !inside(&e.from) || !inside(&e.art_from) {
        bail!("{}'s place in the trash's notes isn't on the shelf", e.name);
    }
    let shelf = cfg.shelf();
    let to = shelf.join(&e.from);
    let item = fs::read_dir(dir.join("game"))
        .into_iter()
        .flatten()
        .flatten()
        .next()
        .map(|x| x.path())
        .with_context(|| format!("{}'s files aren't in the trash any more", e.name))?;
    if to.exists() {
        // a folder of versions there again (one of them was put back first): the others join it
        let joins = e.versions > 0 && item.is_dir() && to.join(shelf::VERSIONS_MARKER).exists();
        let clash = fs::read_dir(&item).into_iter().flatten().flatten().any(|c| c.file_name() != shelf::VERSIONS_MARKER && to.join(c.file_name()).exists());
        if !joins || clash {
            bail!("{} is on the shelf again ({}): move or rename that one first", e.name, e.from);
        }
        for c in fs::read_dir(&item)?.flatten().filter(|c| c.file_name() != shelf::VERSIONS_MARKER) {
            library::move_path(&c.path(), &to.join(c.file_name()))?;
        }
    } else {
        let parent = to.parent().context("no folder to go back to")?;
        fs::create_dir_all(parent)?;
        let mut markers = e.markers.clone();
        if !e.version.is_empty() {
            markers.push(shelf::VERSIONS_MARKER.into());
        }
        for m in markers.iter().filter(|m| MARKERS.contains(&m.as_str())) {
            if !parent.join(m).exists() {
                let _ = fs::write(parent.join(m), "");
            }
        }
        library::move_path(&item, &to)?;
    }
    merge(&dir.join("artwork"), &shelf.join(&e.art_from));
    let _ = fs::remove_dir_all(&dir);
    db.log(&e.id, "put back from the shelf's trash");
    library::refresh_after_adding(cfg, db, &to)?;
    Ok(format!("{} is back on the shelf", e.name))
}

/// Move `a` to `b`, keeping what's at `b` already.
fn merge(a: &Path, b: &Path) {
    if !a.exists() {
        return;
    }
    if !b.exists() {
        if let Some(p) = b.parent() {
            let _ = fs::create_dir_all(p);
        }
        let _ = fs::rename(a, b);
    } else if a.is_dir() && b.is_dir() {
        for c in fs::read_dir(a).into_iter().flatten().flatten() {
            merge(&c.path(), &b.join(c.file_name()));
        }
    }
}

/// Delete one entry for good, or (`None`) all of them.
pub fn delete(cfg: &Config, key: Option<&str>) -> Result<String> {
    if cfg.server_mode() {
        return crate::remote::trash_delete(cfg, key);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    use crate::transfer::human;
    match key {
        Some(k) => {
            let dir = entry_dir(cfg, k)?;
            let e = read(&dir).unwrap_or_else(|_| Entry { name: k.to_string(), ..Default::default() });
            fs::remove_dir_all(&dir).with_context(|| format!("cannot delete {}", dir.display()))?;
            Ok(format!("{} is deleted for good ({} freed)", e.name, human(e.size)))
        }
        None => {
            let all = entries(cfg);
            let r = root(cfg);
            if r.exists() {
                fs::remove_dir_all(&r).with_context(|| format!("cannot delete {}", r.display()))?;
            }
            Ok(match all.len() {
                0 => "The trash was empty".into(),
                1 => format!("{} is deleted for good ({} freed)", all[0].name, human(all[0].size)),
                n => format!("{n} games are deleted for good ({} freed)", human(all.iter().map(|e| e.size).sum())),
            })
        }
    }
}

/// Delete what waited its 30 days (and a half-written entry as old). Returns how many went.
pub fn purge(cfg: &Config) -> usize {
    let t = now();
    let old = |p: &Path| p.metadata().and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok()).is_some_and(|a| a.as_secs() > KEEP_DAYS * 86_400);
    let mut n = 0;
    for d in fs::read_dir(root(cfg)).into_iter().flatten().flatten() {
        let p = d.path();
        let due = match read(&p) {
            Ok(e) => e.until <= t,
            Err(_) => p.is_dir() && old(&p),
        };
        if due && fs::remove_dir_all(&p).is_ok() {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Title;

    fn touch(p: &Path) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"x").unwrap();
    }

    fn setup() -> (tempfile::TempDir, Config, Db) {
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let cfg = Config {
            shelf: t.path().join("shelf").to_string_lossy().into(),
            fan_local: t.path().join("pc").to_string_lossy().into(),
            ..Default::default()
        };
        let db = Db::open_default().unwrap();
        (t, cfg, db)
    }

    fn game(rel: &str, version: &str) -> Game {
        let name = if version.is_empty() { rel.rsplit('/').next().unwrap() } else { rel.rsplit('/').nth(1).unwrap() };
        Game {
            id: Game::make_id(Kind::Fan, "", rel),
            kind: Kind::Fan,
            rel: rel.into(),
            system: String::new(),
            name: name.into(),
            version: version.into(),
            group: rel.split('/').next().unwrap().into(),
            program: format!("{name}.exe"),
            platform: shelf::Platform::Windows,
            appid: 0,
            buildid: String::new(),
            installdir: String::new(),
            size: 0,
            built: 0,
        }
    }

    fn title(game: Game, versions: Vec<Game>) -> Title {
        Title { game, versions, pinned: false, newest_marked: false }
    }

    #[test]
    fn a_removed_game_comes_back_with_its_pictures_and_keeps_its_saves() {
        let _env = crate::env_lock();
        let (_t, cfg, mut db) = setup();
        let s = cfg.shelf();
        touch(&s.join("fangames/Sonic/Spark/Spark.exe"));
        touch(&s.join("fangames/Other/Keep/Keep.exe"));
        touch(&s.join("artwork/fangames/Sonic/Spark/cover.png"));
        touch(&s.join("saves/fangames/Sonic/Spark/save.dat"));
        touch(&cfg.shelf().join("../pc/Sonic/Spark/Spark.exe"));
        let g = game("Sonic/Spark", "");

        let said = remove(&cfg, &mut db, &title(g.clone(), vec![]), None).unwrap();
        assert!(said.contains("Spark is in the shelf's trash"), "{said}");
        assert!(!s.join("fangames/Sonic").exists(), "the group it left empty goes too");
        assert!(s.join("fangames/Other/Keep/Keep.exe").exists());
        assert!(!s.join("artwork/fangames/Sonic").exists());
        assert!(s.join("saves/fangames/Sonic/Spark/save.dat").exists(), "the saves stay");
        assert!(!g.local_path(&cfg).exists(), "this PC's copy goes too");
        let l = list(&cfg).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].name.as_str(), l[0].from.as_str(), l[0].until - l[0].removed), ("Spark", "fangames/Sonic/Spark", KEEP_DAYS * 86_400));
        assert!(!db.games().unwrap().iter().any(|x| x.id == g.id), "out of the library");

        // something new in its place blocks putting it back
        touch(&s.join("fangames/Sonic/Spark/other.exe"));
        assert!(restore(&cfg, &mut db, &l[0].key).unwrap_err().to_string().contains("on the shelf again"));
        fs::remove_dir_all(s.join("fangames/Sonic")).unwrap();

        assert_eq!(restore(&cfg, &mut db, &l[0].key).unwrap(), "Spark is back on the shelf");
        assert!(s.join("fangames/Sonic/Spark/Spark.exe").exists());
        assert!(s.join("artwork/fangames/Sonic/Spark/cover.png").exists());
        assert!(list(&cfg).unwrap().is_empty());
        assert!(db.games().unwrap().iter().any(|x| x.id == g.id), "in the library again");
    }

    #[test]
    fn one_version_goes_alone_and_comes_back_into_its_folder() {
        let _env = crate::env_lock();
        let (_t, cfg, mut db) = setup();
        let s = cfg.shelf();
        touch(&s.join("fangames/Sonic/Boll/.steam-fan-versions"));
        touch(&s.join("fangames/Sonic/Boll/1.0/Boll.exe"));
        touch(&s.join("fangames/Sonic/Boll/2.0/Boll.exe"));
        touch(&s.join("artwork/fangames/Sonic/Boll/cover.png"));
        touch(&s.join("artwork/fangames/Sonic/Boll/1.0/own/logo.png"));
        let (v1, v2) = (game("Sonic/Boll/1.0", "1.0"), game("Sonic/Boll/2.0", "2.0"));
        let t = title(v2.clone(), vec![v2.clone(), v1.clone()]);

        remove(&cfg, &mut db, &t, Some(&v1.id)).unwrap();
        assert!(!s.join("fangames/Sonic/Boll/1.0").exists());
        assert!(s.join("fangames/Sonic/Boll/2.0/Boll.exe").exists() && s.join("fangames/Sonic/Boll/.steam-fan-versions").exists());
        assert!(s.join("artwork/fangames/Sonic/Boll/cover.png").exists(), "the game's pictures stay");
        assert!(!s.join("artwork/fangames/Sonic/Boll/1.0").exists(), "the version's own go with it");

        // the last one takes the whole folder; the first comes back into a new one
        remove(&cfg, &mut db, &title(v2.clone(), vec![v2.clone()]), None).unwrap();
        assert!(!s.join("fangames/Sonic").exists());
        let l = list(&cfg).unwrap();
        let first = l.iter().find(|e| e.version == "1.0").unwrap();
        restore(&cfg, &mut db, &first.key).unwrap();
        assert!(s.join("fangames/Sonic/Boll/1.0/Boll.exe").exists());
        assert!(s.join("fangames/Sonic/Boll/.steam-fan-versions").exists(), "still a folder of versions");
        assert!(s.join("artwork/fangames/Sonic/Boll/1.0/own/logo.png").exists());
        // and the rest joins it
        let rest = list(&cfg).unwrap().pop().unwrap();
        restore(&cfg, &mut db, &rest.key).unwrap();
        assert!(s.join("fangames/Sonic/Boll/2.0/Boll.exe").exists() && s.join("artwork/fangames/Sonic/Boll/cover.png").exists());
        assert!(list(&cfg).unwrap().is_empty());
    }

    #[test]
    fn after_thirty_days_it_is_deleted_for_good() {
        let _env = crate::env_lock();
        let (_t, cfg, mut db) = setup();
        let s = cfg.shelf();
        for n in ["A", "B", "C"] {
            touch(&s.join(format!("fangames/G/{n}/{n}.exe")));
            remove(&cfg, &mut db, &title(game(&format!("G/{n}"), ""), vec![]), None).unwrap();
        }
        let l = list(&cfg).unwrap();
        assert_eq!(l.len(), 3);
        // A's 30 days are over
        let a = l.iter().find(|e| e.name == "A").unwrap();
        let dir = root(&cfg).join(&a.key);
        write(&dir, &Entry { until: now() - 1, ..read(&dir).unwrap() }).unwrap();
        assert_eq!(list(&cfg).unwrap().len(), 2);
        assert!(!dir.exists());
        let b = l.iter().find(|e| e.name == "B").unwrap();
        assert!(delete(&cfg, Some(&b.key)).unwrap().starts_with("B is deleted for good"));
        assert!(delete(&cfg, Some("../fangames")).is_err(), "nothing outside the trash");
        assert!(delete(&cfg, None).unwrap().starts_with("C is deleted for good"));
        assert!(list(&cfg).unwrap().is_empty() && !root(&cfg).exists());
    }
}
