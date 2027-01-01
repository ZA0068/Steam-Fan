//! The shelf's trash. A game removed from the shelf waits in it for 30 days, then it's deleted
//! for good; Restore puts it back where it was. Its saves and extras stay where they are (`saves/`
//! and `extras/` on the shelf), so the game added again later finds them. Its pictures go with it,
//! and so do its programs for other systems (`programs`).
//!
//! `<shelf>/.steam-fan-trash/<key>/` holds `entry.json`, `game/<its folder or file>`, `artwork/`
//! and `windows/`. Places are kept relative to the shelf, so Steam-Fan-Server and a PC that mounts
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
pub(crate) const LITTER: [&str; 3] = ["@eaDir", ".DS_Store", "Thumbs.db"];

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
    /// A mod taken out of a game (`mods`), and that game's name.
    pub taken: Option<crate::mods::Trashed>,
    pub mod_of: String,
    /// One of a game's extras (`kept`): that game's name.
    pub extra_of: String,
    /// A game's program for another system (`programs`), taken away by itself: that game's name.
    #[serde(alias = "windows_of")]
    pub program_of: String,
    /// Single files of a game (`game_files`): that game's name. `game/` holds them laid out as in
    /// the game's folder (`from`). `replaced`: others took their place.
    pub files_of: String,
    pub replaced: bool,
    /// A folder that held no games, with the other files in it (`folders::delete`).
    pub folder: bool,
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
    // (said before this PC's copy goes)
    if cfg.guest() {
        bail!("{}", crate::remote::GUEST_NO);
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
        "{} is in the shelf's trash for {KEEP_DAYS} days (Settings > Trash puts it back); its saves and extras stay on the shelf",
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
    // (of a folder of versions: theirs)
    let others: Vec<(crate::programs::System, PathBuf)> = crate::programs::dirs(cfg, &w).into_iter().filter(|(_, d)| d.is_dir()).collect();
    let rel = |p: &Path| -> Result<String> {
        Ok(p.strip_prefix(&shelf).with_context(|| format!("{} isn't on the shelf", p.display()))?.to_string_lossy().replace('\\', "/"))
    };
    let at = now();
    let name = w.full_name();
    let (key, dir) = new_entry(cfg, at, &name)?;
    let mut e = Entry {
        key,
        id: w.id.clone(),
        name,
        kind: Some(w.kind),
        version: w.version.clone(),
        versions: if w.version.is_empty() { t.versions.len() } else { 0 },
        removed: at,
        until: at + KEEP_DAYS * 86_400,
        size: crate::transfer::dir_size(&src) + others.iter().map(|(_, d)| crate::transfer::dir_size(d)).sum::<u64>(),
        from: rel(&src)?,
        art_from: rel(&art)?,
        markers: vec![],
        ..Default::default()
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
    for (n, (sys, at)) in others.iter().enumerate() {
        if let Err(err) = library::move_path(at, &dir.join(sys.key())) {
            for (sys, at) in &others[..n] {
                let _ = library::move_path(&dir.join(sys.key()), at);
            }
            let _ = library::move_path(&dir.join("artwork"), &art);
            let _ = library::move_path(&item, &src);
            let _ = fs::remove_dir_all(&dir);
            return Err(err.context(format!("{}'s {} program couldn't be moved, so it was NOT removed", e.name, sys.name())));
        }
    }
    for (sys, at) in &others {
        crate::kept::tidy(&shelf.join(sys.key()), at);
    }
    e.markers = tidy(src.parent(), &kind_root(cfg, &w));
    tidy(art.parent(), &art_root(cfg, &w));
    write(&dir, &e)?;
    db.log(&w.id, &format!("removed from the shelf (in its trash for {KEEP_DAYS} days; the saves and extras stay)"));
    library::refresh_after_adding(cfg, db, &src)?;
    Ok(e)
}

/// A new folder in the trash.
fn new_entry(cfg: &Config, at: u64, name: &str) -> Result<(String, PathBuf)> {
    let base = format!("{at}-{}", shelf::safe_name(&name.replace(['/', '\\'], "-")));
    let (mut key, mut n) = (base.clone(), 1);
    while root(cfg).join(&key).exists() {
        n += 1;
        key = format!("{base}-{n}");
    }
    let dir = root(cfg).join(&key);
    fs::create_dir_all(&dir).with_context(|| format!("cannot make {}", dir.display()))?;
    Ok((key, dir))
}

/// A mod taken out of a game on the shelf (`mods::take`): its files move from `root`, the game's
/// folder. Copies of them in `saves` go too, or a PC would get them back as saves.
pub(crate) fn put_mod(cfg: &Config, g: &Game, name: &str, size: u64, what: crate::mods::Trashed, root_dir: &Path, saves: &Path) -> Result<()> {
    purge(cfg);
    let at = now();
    let (key, dir) = new_entry(cfg, at, name)?;
    let from = root_dir.strip_prefix(cfg.shelf()).unwrap_or(root_dir).to_string_lossy().replace('\\', "/");
    let e = Entry {
        key,
        id: g.id.clone(),
        name: name.to_string(),
        kind: Some(g.kind),
        removed: at,
        until: at + KEEP_DAYS * 86_400,
        size,
        from,
        mod_of: g.full_name(),
        taken: Some(what),
        ..Default::default()
    };
    let r = (|| {
        write(&dir, &e)?;
        let files = &e.taken.as_ref().unwrap().files;
        for (i, f) in files.iter().enumerate() {
            if let Err(err) = library::move_path(&root_dir.join(f), &dir.join("game").join(f)) {
                // all or nothing
                for b in &files[..i] {
                    let _ = library::move_path(&dir.join("game").join(b), &root_dir.join(b));
                }
                return Err(err.context(format!("{name} was NOT removed")));
            }
        }
        for f in files {
            let _ = library::move_path(&saves.join(f), &dir.join("saves").join(f));
        }
        Ok(())
    })();
    if r.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    r
}

/// One of a game's extras (`kept::take`): the file or folder `at`.
pub(crate) fn put_kept(cfg: &Config, g: &Game, name: &str, at: &Path) -> Result<()> {
    purge(cfg);
    let removed = now();
    let from = at.strip_prefix(cfg.shelf()).with_context(|| format!("{} isn't on the shelf", at.display()))?.to_string_lossy().replace('\\', "/");
    let (key, dir) = new_entry(cfg, removed, name)?;
    let e = Entry {
        key,
        id: g.id.clone(),
        name: name.to_string(),
        kind: Some(g.kind),
        removed,
        until: removed + KEEP_DAYS * 86_400,
        size: crate::transfer::dir_size(at),
        from,
        extra_of: g.full_name(),
        ..Default::default()
    };
    let r = write(&dir, &e).and_then(|_| library::move_path(at, &dir.join("game").join(name)));
    if let Err(err) = r {
        let _ = fs::remove_dir_all(&dir);
        return Err(err.context(format!("{name} was NOT removed")));
    }
    Ok(())
}

/// Single files or folders of a game (`game_files`), named from its folder `root_dir`.
pub(crate) fn put_files(cfg: &Config, g: &Game, root_dir: &Path, rels: &[String], replaced: bool) -> Result<()> {
    purge(cfg);
    let removed = now();
    let from = root_dir.strip_prefix(cfg.shelf()).with_context(|| format!("{} isn't on the shelf", root_dir.display()))?.to_string_lossy().replace('\\', "/");
    let name = crate::game_files::named(rels);
    let (key, dir) = new_entry(cfg, removed, &name)?;
    let e = Entry {
        key,
        id: g.id.clone(),
        name: name.clone(),
        kind: Some(g.kind),
        removed,
        until: removed + KEEP_DAYS * 86_400,
        size: rels.iter().map(|r| crate::transfer::dir_size(&root_dir.join(r))).sum(),
        from,
        files_of: g.full_name(),
        replaced,
        ..Default::default()
    };
    let went = std::cell::RefCell::new(vec![]);
    let go = || -> Result<()> {
        write(&dir, &e)?;
        for r in rels {
            library::move_path(&root_dir.join(r), &dir.join("game").join(r))?;
            went.borrow_mut().push(r);
        }
        Ok(())
    };
    if let Err(err) = go() {
        // all of them or none: what went already comes back
        for r in went.borrow().iter() {
            let _ = library::move_path(&dir.join("game").join(r), &root_dir.join(r));
        }
        let _ = fs::remove_dir_all(&dir);
        return Err(err.context(format!("{name} was NOT removed")));
    }
    Ok(())
}

/// A game's program for another system, in the folder `at` (`programs::take`).
pub(crate) fn put_program(cfg: &Config, g: &Game, sys: crate::programs::System, at: &Path) -> Result<()> {
    purge(cfg);
    let removed = now();
    let from = at.strip_prefix(cfg.shelf()).with_context(|| format!("{} isn't on the shelf", at.display()))?.to_string_lossy().replace('\\', "/");
    let name = format!("{} program of {}", sys.name(), g.full_name());
    let (key, dir) = new_entry(cfg, removed, &name)?;
    let e = Entry {
        key,
        id: g.id.clone(),
        name,
        kind: Some(g.kind),
        removed,
        until: removed + KEEP_DAYS * 86_400,
        size: crate::transfer::dir_size(at),
        from,
        program_of: g.full_name(),
        ..Default::default()
    };
    let r = write(&dir, &e).and_then(|_| library::move_path(at, &dir.join("game").join(at.file_name().context("no name")?)));
    if let Err(err) = r {
        let _ = fs::remove_dir_all(&dir);
        return Err(err.context(format!("the {} was NOT removed", e.name)));
    }
    Ok(())
}

/// A folder without games (`dir`, called `path` among the folders), with what else is in it.
pub(crate) fn put_folder(cfg: &Config, kind: Kind, path: &str, dir: &Path) -> Result<()> {
    purge(cfg);
    let removed = now();
    let name = path.replace('/', " › ");
    let from = dir.strip_prefix(cfg.shelf()).with_context(|| format!("{} isn't on the shelf", dir.display()))?.to_string_lossy().replace('\\', "/");
    let (key, at) = new_entry(cfg, removed, path)?;
    let e = Entry {
        key,
        id: format!("folder:{}/{path}", kind.folder()),
        name: name.clone(),
        kind: Some(kind),
        removed,
        until: removed + KEEP_DAYS * 86_400,
        size: crate::transfer::dir_size(dir),
        from,
        folder: true,
        ..Default::default()
    };
    let r = write(&at, &e).and_then(|_| library::move_path(dir, &at.join("game").join(dir.file_name().context("the folder has no name")?)));
    if let Err(err) = r {
        let _ = fs::remove_dir_all(&at);
        return Err(err.context(format!("{name} was NOT removed")));
    }
    Ok(())
}

/// A folder goes back. When it's there again, what's in it joins; never over a file.
fn give_folder_back(shelf: &Path, e: &Entry, item: &Path) -> Result<PathBuf> {
    let to = shelf.join(&e.from);
    if to.exists() {
        let own = |p: &Path| p.file_name().is_some_and(|n| MARKERS.iter().chain(&LITTER).any(|m| n == *m));
        for f in walkdir::WalkDir::new(item) {
            let f = f?;
            let rel = f.path().strip_prefix(item)?;
            let there = to.join(rel);
            if there.exists() && !own(rel) && !(f.file_type().is_dir() && there.is_dir()) {
                bail!("{} is on the shelf again with its own {}: move or rename that one first", e.name, rel.display());
            }
        }
        merge(item, &to);
        if let Some(f) = item.is_dir().then(|| crate::folders::something_in(item)).flatten() {
            bail!("{f} couldn't be put back; it's still in the trash");
        }
    } else {
        let parent = to.parent().context("no folder to go back to")?;
        // the folder it was in went too: a folder again, not a game
        if !parent.exists() {
            fs::create_dir_all(parent)?;
            if e.kind.is_some_and(|k| k.is_program() && parent != shelf.join(k.folder())) {
                fs::write(parent.join(shelf::COLLECTION_MARKER), "")?;
            }
        }
        library::move_path(item, &to)?;
    }
    Ok(to)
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
/// (A guest has one of its own, on its PC: what it took out of its copies of games.)
pub fn list(cfg: &Config) -> Result<Vec<Entry>> {
    if cfg.guest() {
        return list(&cfg.mine());
    }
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
    if cfg.guest() {
        return restore(&cfg.mine(), db, key);
    }
    if cfg.server_mode() {
        return crate::remote::trash_restore(cfg, db, key);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let dir = entry_dir(cfg, key)?;
    let e = read(&dir)?;
    if let Some(t) = &e.taken {
        let g = db.games()?.into_iter().find(|g| g.id == t.game).with_context(|| format!("{} isn't on the shelf any more (or it was renamed): its mod can't be put back", e.mod_of))?;
        crate::mods::give_back(cfg, &g, t, &dir.join("game"))?;
        let _ = fs::remove_dir_all(&dir);
        let said = format!("{} is back in {}", e.name, g.full_name());
        db.log(&g.id, &format!("{} was put back from the trash", e.name));
        return Ok(said);
    }
    if !e.extra_of.is_empty() && inside(&e.from) {
        let item = dir.join("game").join(&e.name);
        if !item.exists() {
            bail!("{}'s files aren't in the trash any more", e.name);
        }
        let g = db.games()?.into_iter().find(|g| g.id == e.id);
        crate::kept::give_back(cfg, g.as_ref(), &e.from, &item)?;
        let _ = fs::remove_dir_all(&dir);
        db.log(&e.id, &format!("{} was put back from the shelf's trash", e.name));
        return Ok(format!("{} is back in {}'s extras", e.name, g.map_or(e.extra_of, |g| g.full_name())));
    }
    if !e.files_of.is_empty() && inside(&e.from) {
        let g = db.games()?.into_iter().find(|g| g.id == e.id).with_context(|| format!("{} isn't on the shelf any more (or it was renamed): its files can't be put back", e.files_of))?;
        crate::game_files::give_back(cfg, db, &g, &dir.join("game"))?;
        let _ = fs::remove_dir_all(&dir);
        return Ok(format!("{} is back in {}", e.name, g.full_name()));
    }
    if !e.program_of.is_empty() && inside(&e.from) {
        let item = fs::read_dir(dir.join("game")).into_iter().flatten().flatten().next().map(|x| x.path()).with_context(|| format!("{}'s files aren't in the trash any more", e.name))?;
        let g = db.games()?.into_iter().find(|g| g.id == e.id);
        let sys = crate::programs::give_back(cfg, g.as_ref(), &e.from, &item)?.name();
        let _ = fs::remove_dir_all(&dir);
        db.log(&e.id, &format!("its {sys} program was put back from the shelf's trash"));
        return Ok(format!("{} has its {sys} program again", g.map_or(e.program_of, |g| g.full_name())));
    }
    if e.folder && inside(&e.from) {
        let item = fs::read_dir(dir.join("game")).into_iter().flatten().flatten().next().map(|x| x.path()).with_context(|| format!("{}'s files aren't in the trash any more", e.name))?;
        let to = give_folder_back(&cfg.shelf(), &e, &item)?;
        let _ = fs::remove_dir_all(&dir);
        library::refresh_after_adding(cfg, db, &to)?;
        return Ok(format!("The folder {} is back on the shelf", e.name));
    }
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
    for s in crate::programs::System::ALL {
        merge(&dir.join(s.key()), &shelf.join(s.key()).join(&e.from));
    }
    let _ = fs::remove_dir_all(&dir);
    db.log(&e.id, "put back from the shelf's trash");
    library::refresh_after_adding(cfg, db, &to)?;
    Ok(format!("{} is back on the shelf", e.name))
}

/// Move `a` to `b`, keeping what's at `b` already.
pub(crate) fn merge(a: &Path, b: &Path) {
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
    if cfg.guest() {
        return delete(&cfg.mine(), key);
    }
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
                n => format!("{n} {} are deleted for good ({} freed)", if all.iter().any(|e| e.taken.is_some() || !e.extra_of.is_empty() || !e.files_of.is_empty() || e.folder) { "things" } else { "games" }, human(all.iter().map(|e| e.size).sum())),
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
            built: 0, packed: false,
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
