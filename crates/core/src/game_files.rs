//! The files of a game on the shelf, one by one: look at them, add or replace some, rename one,
//! take some away. Its list of checksums follows, so Verify and the PCs that get the game know
//! the new files. What's replaced or taken away goes into the shelf's trash (`trash`), and comes
//! back to its place from there.
//!
//! A PC's own copy of the game isn't touched: it gets the changed files with the next Install.

use crate::config::Config;
use crate::db::Db;
use crate::integrity;
use crate::library;
use crate::mods::as_on_disk;
use crate::shelf::{self, Game, Kind};
use crate::transfer::{self, human, Cancel, Progress};
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

pub use crate::kept::Part;

/// What a server that changes single files says it knows.
pub const FEATURE: &str = "game-files";

/// One change at a time: the list of checksums is read, changed and written.
static CHANGING: Mutex<()> = Mutex::new(());

/// A place in a game's folder as it was typed (`data\level.dat`, `/data/`), and nothing that leads
/// out of it or is Steam-Fan's own.
fn clean(rel: &str) -> Result<String> {
    let r = rel.trim().replace('\\', "/");
    let r = r.trim_matches('/');
    let marker = |p: &str| p == shelf::VERSIONS_MARKER || p == shelf::COLLECTION_MARKER;
    if r.is_empty() || !Path::new(r).components().all(|c| matches!(c, Component::Normal(_))) || integrity::ours(r) || r.split('/').any(|p| marker(p) || p == "." || p.is_empty()) {
        bail!("{rel:?} isn't a place in the game's folder");
    }
    Ok(r.to_string())
}

/// The game's folder on the shelf.
fn folder(cfg: &Config, g: &Game) -> Result<PathBuf> {
    if g.kind == Kind::Steam {
        bail!("Steam looks after the files of its games");
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let p = g.shelf_path(cfg);
    if p.is_file() {
        bail!("{} is one file on the shelf, not a folder of files", g.full_name());
    }
    if !p.is_dir() {
        bail!("{} is no longer on the shelf", g.full_name());
    }
    Ok(p)
}

/// Every file of a game on the shelf.
pub fn list(cfg: &Config, g: &Game) -> Result<Vec<Part>> {
    if cfg.server_mode() {
        let m = crate::remote::manifest(cfg, g)?;
        let mut v: Vec<Part> = m.files.into_iter().map(|f| Part { path: f.path, size: f.size, mtime: f.mtime }).collect();
        v.sort_by(|a, b| a.path.cmp(&b.path));
        return Ok(v);
    }
    if g.kind != Kind::Steam && !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let root = g.shelf_path(cfg);
    if root.is_file() {
        let m = fs::metadata(&root)?;
        return Ok(vec![Part { path: root.file_name().unwrap().to_string_lossy().into_owned(), size: m.len(), mtime: transfer::secs(&m) }]);
    }
    let mut v = vec![];
    for e in walkdir::WalkDir::new(&root).sort_by_file_name() {
        let e = e?;
        let rel = e.path().strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
        if e.file_type().is_file() && !integrity::ours(&rel) {
            let m = e.metadata()?;
            v.push(Part { path: rel, size: m.len(), mtime: transfer::secs(&m) });
        }
    }
    Ok(v)
}

/// Where a file or folder from this PC goes: `at` names it, or the folder it goes into (written
/// with a `/` at its end, or one that's there). Nothing said: right in the game's folder.
fn goal(source: &Path, at: &str, there: &[Part]) -> Result<String> {
    let name = source.file_name().context("that has no name")?.to_string_lossy().into_owned();
    if at.trim().trim_matches(['/', '\\']).is_empty() {
        return clean(&name);
    }
    let dir = clean(at)?;
    let low = format!("{}/", dir.to_lowercase());
    let into = at.trim_end().ends_with(['/', '\\']) || there.iter().any(|f| f.path.to_lowercase().starts_with(&low));
    // (a folder given its own name again goes onto itself, not into itself)
    let itself = source.is_dir() && dir.rsplit('/').next().is_some_and(|d| d.eq_ignore_ascii_case(&name)) && !at.trim_end().ends_with('/');
    if into && !itself { clean(&format!("{dir}/{name}")) } else { Ok(dir) }
}

/// Add a file or a folder of this PC to a game on the shelf; what has the same name there is
/// replaced. It's copied: the one given stays where it is.
#[allow(clippy::too_many_arguments)]
pub fn add(cfg: &Config, db: &mut Db, g: &Game, source: &Path, at: &str, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    if cfg.guest() {
        bail!("{}", crate::remote::GUEST_NO);
    }
    if !source.exists() {
        bail!("{} isn't there", source.display());
    }
    if cfg.server_mode() {
        crate::remote::game_files_ready(cfg)?;
    }
    let rel = goal(source, at, &list(cfg, g)?)?;
    let files = crate::folder_stream::Sender::one(source, &rel)?;
    if files.files() == 0 {
        bail!("{} is empty", source.display());
    }
    if cfg.server_mode() {
        status("sending to the server");
        let said = crate::remote::game_files_send(cfg, g, files, cancel, cb)?;
        crate::remote::refresh(cfg, db)?;
        return Ok(said);
    }
    folder(cfg, g)?;
    if let Some(free) = transfer::free_space(&cfg.shelf()).filter(|f| *f < files.file_bytes()) {
        bail!("not enough space on the shelf: {} needed, {} free", human(files.file_bytes()), human(free));
    }
    status("putting it on the shelf");
    let there = crate::mods::Arriving::new(cfg)?;
    let to = there.dir().join(&rel);
    if source.is_dir() {
        transfer::copy_tree(source, &to, &|_| false, cancel, cb)?;
    } else {
        let dir = to.parent().context("no folder")?;
        fs::create_dir_all(dir)?;
        transfer::copy_tree(source, dir, &|_| false, cancel, cb)?;
        let came = dir.join(source.file_name().context("no name")?);
        if came != to {
            fs::rename(came, &to)?;
        }
    }
    status("checksums");
    let sums = integrity::hash_tree(there.dir(), cancel, cb)?;
    put(cfg, db, g, there.dir(), &sums)
}

/// Files that arrived on the shelf, laid out as in the game's folder (`sums`: their checksums),
/// go into it. What they replace goes into the trash first.
pub fn put(cfg: &Config, db: &mut Db, g: &Game, arrived: &Path, sums: &integrity::Manifest) -> Result<String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let root = folder(cfg, g)?;
    let mut to: BTreeMap<String, String> = BTreeMap::new();
    for rel in sums.keys() {
        let at = as_on_disk(&root, &clean(rel)?);
        if root.join(&at).is_dir() {
            bail!("{at} is a folder in {}: a file can't take its place", g.full_name());
        }
        let blocked = Path::new(&at).ancestors().skip(1).filter(|a| !a.as_os_str().is_empty()).find(|a| root.join(a).is_file());
        if let Some(a) = blocked {
            bail!("{} is a file in {}: nothing goes into it", a.display(), g.full_name());
        }
        to.insert(rel.clone(), at);
    }
    let old: Vec<String> = to.values().filter(|at| root.join(at).is_file()).cloned().collect();
    if !old.is_empty() {
        crate::trash::put_files(cfg, g, &root, &old, true)?;
    }
    for (rel, at) in &to {
        library::move_path(&arrived.join(rel), &root.join(at))?;
    }
    sums_follow(cfg, g, |m| {
        for (rel, at) in &to {
            m.insert(at.clone(), sums[rel].clone());
        }
    })?;
    let size: u64 = sums.values().map(|s| s.0).sum();
    let what = if let [one] = to.values().collect::<Vec<_>>()[..] { one.clone() } else { format!("{} files", to.len()) };
    let said = format!(
        "{what} ({}) {} in {} on the shelf{}",
        human(size),
        if to.len() == 1 { "is" } else { "are" },
        g.full_name(),
        match old.len() {
            0 => String::new(),
            1 => "; the one it replaced is in the shelf's trash".into(),
            n => format!("; the {n} they replaced are in the shelf's trash"),
        }
    );
    after(cfg, db, g, &said)?;
    Ok(said)
}

/// Take files or folders out of a game on the shelf, into the shelf's trash.
pub fn remove(cfg: &Config, db: &mut Db, g: &Game, rels: &[String]) -> Result<String> {
    if cfg.guest() {
        bail!("{}", crate::remote::GUEST_NO);
    }
    if cfg.server_mode() {
        let said = crate::remote::game_files_remove(cfg, g, rels)?;
        crate::remote::refresh(cfg, db)?;
        return Ok(said);
    }
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let root = folder(cfg, g)?;
    let mut go: Vec<String> = vec![];
    for r in rels {
        let at = as_on_disk(&root, &clean(r)?);
        if !root.join(&at).exists() {
            bail!("{} has no {at} on the shelf", g.full_name());
        }
        if !go.contains(&at) {
            go.push(at);
        }
    }
    // (one inside another that goes too: it goes with that one)
    let all = go.clone();
    go.retain(|r| !all.iter().any(|a| r.starts_with(&format!("{a}/"))));
    if go.is_empty() {
        bail!("which file?");
    }
    let left = list(cfg, g)?.iter().filter(|f| !go.iter().any(|r| f.path == *r || f.path.starts_with(&format!("{r}/")))).count();
    if left == 0 {
        bail!("nothing would be left of {}: to take the whole game off the shelf, delete the game", g.full_name());
    }
    crate::trash::put_files(cfg, g, &root, &go, false)?;
    sums_follow(cfg, g, |m| m.retain(|k, _| !go.iter().any(|r| k == r || k.starts_with(&format!("{r}/")))))?;
    let said = format!("{} went from {} into the shelf's trash for {} days", named(&go), g.full_name(), crate::trash::KEEP_DAYS);
    after(cfg, db, g, &said)?;
    Ok(said)
}

/// Another name, or another folder in the game, for one of its files or folders.
pub fn rename(cfg: &Config, db: &mut Db, g: &Game, rel: &str, new: &str) -> Result<String> {
    if cfg.guest() {
        bail!("{}", crate::remote::GUEST_NO);
    }
    if cfg.server_mode() {
        let said = crate::remote::game_files_rename(cfg, g, rel, new)?;
        crate::remote::refresh(cfg, db)?;
        return Ok(said);
    }
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let root = folder(cfg, g)?;
    let from = as_on_disk(&root, &clean(rel)?);
    // only a name: it stays in its folder
    let new = new.trim();
    let to = match from.rsplit_once('/') {
        Some((dir, _)) if !new.contains(['/', '\\']) => clean(&format!("{dir}/{new}"))?,
        _ => clean(new)?,
    };
    if !root.join(&from).exists() {
        bail!("{} has no {from} on the shelf", g.full_name());
    }
    if to == from {
        return Ok(format!("{from} has that name already"));
    }
    if to.starts_with(&format!("{from}/")) {
        bail!("{from} can't go into itself");
    }
    // (only other capitals: the same file, where the shelf's disk doesn't tell them apart)
    if root.join(&to).exists() && !to.eq_ignore_ascii_case(&from) {
        bail!("there's a {to} in {} already", g.full_name());
    }
    library::move_path(&root.join(&from), &root.join(&to))?;
    sums_follow(cfg, g, |m| {
        let pre = format!("{from}/");
        let moved: Vec<String> = m.keys().filter(|k| **k == from || k.starts_with(&pre)).cloned().collect();
        for k in moved {
            if let Some(v) = m.remove(&k) {
                m.insert(format!("{to}{}", &k[from.len()..]), v);
            }
        }
    })?;
    let said = format!("{from} is {to} now in {}", g.full_name());
    after(cfg, db, g, &said)?;
    Ok(said)
}

/// Copy one file or folder of a game on the shelf to this PC, into the folder `to`.
pub fn get(cfg: &Config, g: &Game, rel: &str, to: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    let want = clean(rel)?;
    let low = want.to_lowercase();
    let pre = format!("{low}/");
    let files: Vec<Part> = list(cfg, g)?.into_iter().filter(|f| f.path.to_lowercase() == low || f.path.to_lowercase().starts_with(&pre)).collect();
    if files.is_empty() {
        bail!("{} has no {want} on the shelf", g.full_name());
    }
    let dst = to.join(want.rsplit('/').next().unwrap_or(&want));
    if dst.exists() {
        bail!("{} is there already", dst.display());
    }
    let mut p = Progress { total_bytes: files.iter().map(|f| f.size).sum(), total_files: files.len() as u64, ..Default::default() };
    if let Some(free) = transfer::free_space(to).filter(|f| *f < p.total_bytes) {
        bail!("not enough space: {want} needs {}, {} free", human(p.total_bytes), human(free));
    }
    let root = g.shelf_path(cfg);
    for f in files {
        let inside = &f.path[want.len()..];
        let at = if inside.is_empty() { dst.clone() } else { dst.join(inside.trim_start_matches('/')) };
        fs::create_dir_all(at.parent().context("no folder")?)?;
        p.current = f.path.clone();
        let before = p.done_bytes;
        if cfg.server_mode() {
            crate::remote::game_file(cfg, g, &f.path, f.size, f.mtime, &at, cancel, &mut |q| {
                p.done_bytes = before + q.done_bytes;
                cb(&p);
            })?;
        } else {
            let from = if root.is_file() { root.clone() } else { root.join(&f.path) };
            let dir = at.parent().context("no folder")?;
            transfer::copy_tree(&from, dir, &|_| false, cancel, &mut |q| {
                p.done_bytes = before + q.done_bytes;
                cb(&p);
            })?;
        }
        p.done_bytes = before + f.size;
        p.done_files += 1;
        cb(&p);
    }
    Ok(dst)
}

/// Files come back out of the trash (`trash::restore`): `from` holds them, laid out as in the
/// game. What has their name now goes into the trash in their place.
pub(crate) fn give_back(cfg: &Config, db: &mut Db, g: &Game, from: &Path) -> Result<()> {
    let root = folder(cfg, g)?;
    let back: Vec<String> = list_in(from)?;
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let now_there: Vec<String> = back.iter().filter(|r| root.join(r).is_file()).cloned().collect();
    if let Some(r) = back.iter().find(|r| root.join(r).is_dir()) {
        bail!("{r} is a folder in {} now: rename or remove that one first", g.full_name());
    }
    if !now_there.is_empty() {
        crate::trash::put_files(cfg, g, &root, &now_there, true)?;
    }
    let mut sums = integrity::Manifest::new();
    let listed = integrity::manifest_path(cfg, g).is_file();
    for r in &back {
        let p = from.join(r);
        if listed {
            sums.insert(r.clone(), (fs::metadata(&p)?.len(), integrity::hash_file(&p, &Cancel::default(), &mut |_| {})?));
        }
        library::move_path(&p, &root.join(r))?;
    }
    sums_follow(cfg, g, |m| m.extend(sums))?;
    after(cfg, db, g, &format!("{} came back from the shelf's trash", named(&back)))
}

fn list_in(dir: &Path) -> Result<Vec<String>> {
    let mut v = vec![];
    for e in walkdir::WalkDir::new(dir).sort_by_file_name() {
        let e = e?;
        if e.file_type().is_file() {
            v.push(e.path().strip_prefix(dir)?.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(v)
}

/// `data/level.dat`, or `3 files`.
pub(crate) fn named(rels: &[String]) -> String {
    match rels {
        [one] => one.clone(),
        many => format!("{} files", many.len()),
    }
}

/// Change the game's list of checksums, when it has one.
fn sums_follow(cfg: &Config, g: &Game, change: impl FnOnce(&mut integrity::Manifest)) -> Result<()> {
    let at = integrity::manifest_path(cfg, g);
    if let Some(mut m) = integrity::read(&at) {
        change(&mut m);
        integrity::write(&at, &m)?;
    }
    Ok(())
}

/// The game's files changed: what starts it may be another one now.
fn after(cfg: &Config, db: &mut Db, g: &Game, said: &str) -> Result<()> {
    db.log(&g.id, said);
    let root = g.shelf_path(cfg);
    let known = db.programs()?.get(&g.id).map(|p| p.0.clone()).unwrap_or_default();
    if known.is_empty() || !root.join(&known).exists() {
        db.forget_program(&g.id)?;
    }
    library::refresh_after_adding(cfg, db, &root)?;
    let mut one: Vec<Game> = db.games()?.into_iter().filter(|x| x.id == g.id).collect();
    library::find_programs(cfg, db, &mut one, &[], false, |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;

    struct World {
        _t: tempfile::TempDir,
        cfg: Config,
        db: Db,
        g: Game,
        root: PathBuf,
        here: PathBuf,
    }

    fn world() -> World {
        let t = tempfile::tempdir().unwrap();
        let shelf = t.path().join("shelf");
        let root = shelf.join("fangames/Sonic/SRB2");
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(root.join("srb2.exe"), b"MZ one").unwrap();
        fs::write(root.join("data/level.dat"), b"level one").unwrap();
        fs::write(root.join("data/music.dat"), b"music").unwrap();
        let cfg = Config { shelf: shelf.to_string_lossy().into(), fan_local: t.path().join("pc").to_string_lossy().into(), ..Default::default() };
        let mut db = Db::in_memory().unwrap();
        library::refresh(&cfg, &mut db, true, |_| {}).unwrap();
        let mut games = db.games().unwrap();
        library::find_programs(&cfg, &db, &mut games, &[], false, |_| {}).unwrap();
        let g = games.into_iter().find(|g| g.name == "SRB2").unwrap();
        assert_eq!(g.program, "srb2.exe");
        integrity::record(&cfg, &g, &root, &Cancel::default(), &mut |_| {}).unwrap();
        let here = t.path().join("here");
        fs::create_dir_all(&here).unwrap();
        World { cfg, db, g, root, here, _t: t }
    }

    impl World {
        fn add(&mut self, from: &str, at: &str) -> Result<String> {
            add(&self.cfg, &mut self.db, &self.g, &self.here.join(from), at, &Cancel::default(), &mut |_| {}, &mut |_| {})
        }
        fn sums(&self) -> integrity::Manifest {
            integrity::read(&integrity::manifest_path(&self.cfg, &self.g)).unwrap()
        }
        /// The list of checksums is what's really there.
        fn right(&self) {
            assert_eq!(self.sums(), integrity::hash_tree(&self.root, &Cancel::default(), &mut |_| {}).unwrap());
        }
    }

    #[test]
    fn a_file_is_added_replaced_and_comes_back() {
        let mut w = world();
        fs::write(w.here.join("level.dat"), b"level two").unwrap();
        // into a folder that's there, over the one of the same name
        let said = w.add("level.dat", "data").unwrap();
        assert!(said.contains("data/level.dat") && said.contains("trash"), "{said}");
        assert_eq!(fs::read(w.root.join("data/level.dat")).unwrap(), b"level two");
        assert!(w.here.join("level.dat").exists(), "the one given stays");
        w.right();
        // a new one, in a new folder, under another name
        assert!(!w.add("level.dat", "levels/one.dat").unwrap().contains("trash"));
        assert!(w.root.join("levels/one.dat").exists());
        w.right();
        // the old level comes back, and the new one waits in the trash
        let e = crate::trash::list(&w.cfg).unwrap();
        assert_eq!((e.len(), e[0].name.as_str(), e[0].files_of.as_str()), (1, "data/level.dat", "SRB2"));
        crate::trash::restore(&w.cfg, &mut w.db, &e[0].key).unwrap();
        assert_eq!(fs::read(w.root.join("data/level.dat")).unwrap(), b"level one");
        w.right();
        let e = crate::trash::list(&w.cfg).unwrap();
        assert_eq!(e.len(), 1, "swapped");
        crate::trash::restore(&w.cfg, &mut w.db, &e[0].key).unwrap();
        assert_eq!(fs::read(w.root.join("data/level.dat")).unwrap(), b"level two");
        w.right();
    }

    #[test]
    fn a_folder_goes_in_as_one() {
        let mut w = world();
        fs::create_dir_all(w.here.join("patch/data")).unwrap();
        fs::write(w.here.join("patch/data/a"), b"a").unwrap();
        fs::write(w.here.join("patch/b"), b"b").unwrap();
        w.add("patch", "").unwrap();
        assert!(w.root.join("patch/data/a").exists() && w.root.join("patch/b").exists());
        // the same again goes onto itself
        w.add("patch", "patch").unwrap();
        assert!(!w.root.join("patch/patch").exists());
        w.right();
        // a file never takes a folder's place, nor goes into a file
        fs::write(w.here.join("data"), b"x").unwrap();
        assert!(w.add("data", "").unwrap_err().to_string().contains("is a folder"));
        assert!(w.add("data", "srb2.exe/").unwrap_err().to_string().contains("nothing goes into it"));
        w.right();
    }

    #[test]
    fn renamed_and_taken_away() {
        let mut w = world();
        assert!(rename(&w.cfg, &mut w.db, &w.g, "data/level.dat", "music.dat").unwrap_err().to_string().contains("already"));
        rename(&w.cfg, &mut w.db, &w.g, "data/level.dat", "first.dat").unwrap();
        assert!(w.root.join("data/first.dat").exists(), "only a name: it stays in its folder");
        rename(&w.cfg, &mut w.db, &w.g, "data", "stuff").unwrap();
        w.right();
        // another name for the program: it's found again
        rename(&w.cfg, &mut w.db, &w.g, "srb2.exe", "game.exe").unwrap();
        let program = |w: &World| w.db.games().unwrap().into_iter().find(|g| g.id == w.g.id).unwrap().program;
        assert_eq!(program(&w), "game.exe");
        remove(&w.cfg, &mut w.db, &w.g, &["stuff/first.dat".into(), "stuff".into()]).unwrap();
        assert!(!w.root.join("stuff").exists());
        w.right();
        assert!(remove(&w.cfg, &mut w.db, &w.g, &["game.exe".into()]).unwrap_err().to_string().contains("nothing would be left"));
        let e = crate::trash::list(&w.cfg).unwrap();
        crate::trash::restore(&w.cfg, &mut w.db, &e[0].key).unwrap();
        assert!(w.root.join("stuff/first.dat").exists() && w.root.join("stuff/music.dat").exists());
        w.right();
    }

    #[test]
    fn nothing_outside_the_game() {
        let mut w = world();
        for bad in ["../x", "/", "", "data/../../x", ".steam-fan-versions", "data/.steam-fan-x", "a//b"] {
            assert!(remove(&w.cfg, &mut w.db, &w.g, &[bad.to_string()]).is_err(), "{bad}");
        }
        assert_eq!(clean("/data\\level.dat/").unwrap(), "data/level.dat");
        let guest = Config { shelf: w.cfg.shelf.clone(), ..w.cfg.clone() };
        assert!(list(&guest, &w.g).unwrap().iter().map(|f| f.path.as_str()).eq(["data/level.dat", "data/music.dat", "srb2.exe"]));
    }

    #[test]
    fn one_comes_to_the_pc() {
        let w = world();
        let to = w.here.clone();
        let mut last = Progress::default();
        let got = get(&w.cfg, &w.g, "data", &to, &Cancel::default(), &mut |p| last = p.clone()).unwrap();
        assert_eq!(got, to.join("data"));
        assert_eq!(fs::read(to.join("data/level.dat")).unwrap(), b"level one");
        assert_eq!((last.done_bytes, last.total_bytes, last.done_files), (14, 14, 2));
        assert!(get(&w.cfg, &w.g, "data", &to, &Cancel::default(), &mut |_| {}).is_err(), "never over something");
    }
}
