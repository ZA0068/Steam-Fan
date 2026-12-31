//! A newer version of a recomp takes the old one's place.
//!
//! Its download is only the program. What the program built from the player's console game is
//! gigabytes and up to half an hour of work, and it's in the game's folder too, with saves,
//! settings and mods. So unlike for other games, the old copy isn't thrown away with all that's in
//! it (`library::redownload`): the new files replace the old ones, and the rest stays (`keep`).
//!
//! A PC with a copy then gets only what changed (`plan`, `finish`). A file that was changed there
//! (a setting, a cache) stays as it is.

use crate::integrity::Manifest;
use crate::remote::{same, FileEntry};
use crate::shelf::{Game, Platform};
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};

// ---------------------------------------------------------------- on the shelf

/// Can this download (`new`) take the place of the copy in `old`?
pub fn fits(g: &Game, old: &Path, new: &Path) -> Result<()> {
    let name = |p: Platform| match p {
        Platform::Windows => "Windows",
        Platform::Linux => "Linux",
        _ => "another system",
    };
    let Some((_, made_for)) = crate::shelf::pick_program(new, &g.name) else { bail!("there's no program in this download") };
    if !g.program.is_empty() && made_for != g.platform {
        let add = if made_for == Platform::Windows { ". Add it under Windows version, on the game's page" } else { "" };
        bail!("this download is for {}, and the one on the shelf is for {}{add}", name(made_for), name(g.platform));
    }
    if crate::recomps::built_folder(old).is_some() && crate::recomps::built_folder(new).is_none() {
        bail!("this doesn't look like a download of {}", g.name);
    }
    Ok(())
}

/// A stopped update left the old copy aside, and what's in its place isn't whole: put it back. The
/// next one would throw it away.
pub fn heal(shelf: &Path, aside: &Path) -> Result<()> {
    if !aside.is_dir() {
        return Ok(());
    }
    let whole = |d: &Path| crate::recomps::built_folder(d).map_or_else(|| fs::read_dir(d).map_or(0, |r| r.count()), |_| usize::from(crate::recomps::finished_in(d)));
    if shelf.is_dir() && whole(shelf) >= whole(aside) {
        return Ok(());
    }
    if shelf.is_dir() {
        fs::remove_dir_all(shelf)?;
    }
    fs::rename(aside, shelf).context("cannot put the old copy back")
}

/// Move what stays from the old copy into the new one: all that the new one doesn't have, but not
/// the old program under its old name (`Game-v1.2.AppImage`). In a folder both have, the program's
/// own ones (`lib`) are the new one's alone; what's built, and mods, are put together, and so is
/// every folder of a recomp that doesn't say what is what.
///
/// Everything stays on one disk, so it's quick. When something goes wrong, all of it goes back.
pub fn keep(old: &Path, new: &Path, program: &str, sums: &mut Manifest, old_sums: Option<&Manifest>) -> Result<()> {
    keep_in(old, new, program, sums, old_sums, crate::recomps::built_folder(old))
}

/// `built`: the folder where what's built is, for one that says so.
pub(crate) fn keep_in(old: &Path, new: &Path, program: &str, sums: &mut Manifest, old_sums: Option<&Manifest>, built: Option<String>) -> Result<()> {
    let mut moved = vec![];
    let done = (|| -> Result<()> {
        for e in fs::read_dir(old)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            let to = new.join(e.file_name());
            if name.starts_with(".steam-fan") || (name == program && !to.exists()) {
                continue;
            }
            let together = built.as_ref().is_none_or(|b| *b == name) || name.eq_ignore_ascii_case("mods");
            if together || !to.exists() {
                merge(&e.path(), &to, &mut moved)?;
            }
        }
        Ok(())
    })();
    if let Err(e) = done {
        for (was, is) in moved.into_iter().rev() {
            let _ = fs::rename(is, was);
        }
        return Err(e);
    }
    for (rel, sum) in old_sums.into_iter().flatten() {
        if !sums.contains_key(rel) && new.join(rel).is_file() {
            sums.insert(rel.clone(), sum.clone());
        }
    }
    Ok(())
}

/// Move `from` to `to`; in a folder that's there already, what it doesn't have.
fn merge(from: &Path, to: &Path, moved: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    if fs::symlink_metadata(to).is_err() {
        fs::rename(from, to).with_context(|| format!("cannot move {}", from.display()))?;
        moved.push((from.to_path_buf(), to.to_path_buf()));
        return Ok(());
    }
    let folder = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    if folder(from) && folder(to) {
        for e in fs::read_dir(from)? {
            let e = e?;
            merge(&e.path(), &to.join(e.file_name()), moved)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- on a PC

/// What this PC's copy needs to follow the shelf.
#[derive(Debug, Default)]
pub struct Plan {
    pub get: Vec<FileEntry>,
    /// The same file with another date.
    touch: Vec<FileEntry>,
    gone: Vec<FileEntry>,
}

/// The files on the shelf before and after an update → what to do in this PC's copy.
pub fn plan(local: &Path, before: &[FileEntry], after: &[FileEntry]) -> Result<Plan> {
    let was: HashMap<&str, &FileEntry> = before.iter().map(|f| (f.path.as_str(), f)).collect();
    let mut p = Plan::default();
    let mut now: BTreeMap<&str, ()> = BTreeMap::new();
    for f in after {
        now.insert(&f.path, ());
        let to = local.join(safe(&f.path)?);
        let old = was.get(f.path.as_str());
        if same(&to, f) || old.is_some_and(|o| (o.size, o.mtime) == (f.size, f.mtime)) {
            continue;
        }
        // changed on this PC: the player's
        if to.exists() && !old.is_some_and(|o| same(&to, o)) {
            continue;
        }
        if to.exists() && f.sha256.is_some() && old.is_some_and(|o| o.sha256 == f.sha256) {
            p.touch.push(f.clone());
        } else {
            p.get.push(f.clone());
        }
    }
    for f in before.iter().filter(|f| !now.contains_key(f.path.as_str())) {
        if same(&local.join(safe(&f.path)?), f) {
            p.gone.push(f.clone());
        }
    }
    Ok(p)
}

fn safe(rel: &str) -> Result<&Path> {
    let p = Path::new(rel);
    if rel.is_empty() || !p.components().all(|c| matches!(c, Component::Normal(_))) {
        bail!("not a place inside the game: {rel}");
    }
    Ok(p)
}

/// Where the new files wait until all of them are here: a copy that's half new wouldn't start.
pub fn waiting(local: &Path) -> Result<PathBuf> {
    let name = local.file_name().context("no folder")?.to_string_lossy();
    let d = local.with_file_name(format!(".{name}.steam-fan-new"));
    if d.exists() {
        fs::remove_dir_all(&d)?;
    }
    fs::create_dir_all(&d)?;
    Ok(d)
}

/// Everything in `p.get` is in `waiting`: put it in the game.
pub fn finish(local: &Path, waiting: &Path, p: &Plan) -> Result<()> {
    if let Some(no) = p.get.iter().find(|f| !waiting.join(&f.path).is_file()) {
        bail!("{} didn't arrive", no.path);
    }
    for f in &p.gone {
        let gone = local.join(&f.path);
        fs::remove_file(&gone).with_context(|| format!("removing {}", gone.display()))?;
        // (folders that are empty now; one with something in it stays)
        let mut dir = gone.parent();
        while let Some(d) = dir.filter(|d| *d != local && d.starts_with(local)) {
            if fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
    }
    for f in &p.get {
        let to = local.join(&f.path);
        fs::create_dir_all(to.parent().context("no folder")?)?;
        fs::rename(waiting.join(&f.path), &to).with_context(|| format!("replacing {}", to.display()))?;
    }
    for f in &p.touch {
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(f.mtime.max(0) as u64);
        let _ = fs::File::options().write(true).open(local.join(&f.path)).and_then(|x| x.set_modified(at));
    }
    let _ = fs::remove_dir_all(waiting);
    Ok(())
}

/// The files of a shelf folder, as a server lists them.
pub fn list(dir: &Path) -> Result<Vec<FileEntry>> {
    let mut out = vec![];
    for e in walkdir::WalkDir::new(dir).follow_links(false) {
        let e = e?;
        let Some(md) = e.metadata().ok().filter(|m| m.is_file()) else { continue };
        let mtime = md.modified()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        out.push(FileEntry { path: e.path().strip_prefix(dir)?.to_string_lossy().replace('\\', "/"), size: md.len(), mtime, sha256: None });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::Cancel;
    use crate::{library, Config, Db, Kind};

    fn put(p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn elf(p: &Path, more: &str) {
        put(p, "");
        fs::write(p, [&b"\x7fELF"[..], &[0; 60], more.as_bytes()].concat()).unwrap();
    }
    fn all(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = list(d).unwrap().into_iter().map(|f| f.path).collect();
        v.sort();
        v
    }

    /// Maker 2: a new version comes as a folder. What was set up, saves and mods stay, on the shelf
    /// and on this PC.
    #[test]
    fn a_new_version_keeps_what_was_built() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("home"));
        let at = |s: &str| t.path().join(s).to_string_lossy().into_owned();
        let cfg = Config { shelf: at("shelf"), recomp_local: at("pc"), fan_local: at("fan"), steam_root: at("steam"), ..Default::default() };
        let there = t.path().join("shelf/recomps/Mario/Maker 2");
        elf(&there.join("smm2recomp"), "0.8.4");
        put(&there.join("lib/old.so"), "old");
        put(&there.join("lib/same.so"), "same");
        put(&there.join("README.txt"), "0.8.4");
        put(&there.join("data/extracted/smm2game.so"), "built here");
        put(&there.join("data/extracted/romfs/a.bin"), "game");
        put(&there.join("data/mods/skin/mod.ini"), "a mod");
        let mut db = Db::open(&t.path().join("library.db")).unwrap();
        library::refresh(&cfg, &mut db, true, |_| {}).unwrap();
        let mut games = db.games().unwrap();
        library::find_programs(&cfg, &db, &mut games, &[], true, |_| {}).unwrap();
        let g = games.remove(0);
        assert_eq!((g.id.as_str(), g.kind, g.program.as_str(), g.platform), ("recomp:Mario/Maker 2", Kind::Recomp, "smm2recomp", Platform::Linux));
        let quiet = &mut |_: &crate::transfer::Progress| {};
        library::install(&cfg, &db, &g, &Cancel::default(), quiet).unwrap();
        let here = g.local_path(&cfg);
        // played on this PC: a save, a setting, and a file of the game it changed
        put(&here.join("data/save/save_0/save.dat"), "my courses");
        put(&here.join("data/extracted/romfs/a.bin"), "changed here");

        let new = t.path().join("dl/SMM2Recomp-linux-x86_64");
        elf(&new.join("smm2recomp"), "0.8.5!");
        put(&new.join("lib/new.so"), "new");
        put(&new.join("lib/same.so"), "same");
        put(&new.join("README.txt"), "0.8.5");
        library::redownload(&cfg, &mut db, &g, None, Some(&new), &Cancel::default(), &mut |_| {}, quiet).unwrap();

        let shelf = ["README.txt", "data/extracted/romfs/a.bin", "data/extracted/smm2game.so", "data/mods/skin/mod.ini", "lib/new.so", "lib/same.so", "smm2recomp"];
        assert_eq!(all(&there), shelf);
        assert!(fs::read(there.join("smm2recomp")).unwrap().ends_with(b"0.8.5!"));
        assert!(!there.with_file_name("Maker 2.steam-fan-old").exists());
        // its checksums are those of all that's there
        let sums = crate::integrity::read(&crate::integrity::manifest_path(&cfg, &g)).unwrap();
        assert!(["lib/new.so", "smm2recomp", "README.txt"].iter().all(|f| sums.contains_key(*f)) && !sums.contains_key("lib/old.so"));
        // this PC follows, and keeps what's its own
        assert!(fs::read(here.join("smm2recomp")).unwrap().ends_with(b"0.8.5!"));
        assert!(here.join("lib/new.so").is_file() && !here.join("lib/old.so").exists());
        assert_eq!(fs::read_to_string(here.join("data/save/save_0/save.dat")).unwrap(), "my courses");
        assert_eq!(fs::read_to_string(here.join("data/extracted/romfs/a.bin")).unwrap(), "changed here");
        assert_eq!(fs::read_to_string(here.join("data/extracted/smm2game.so")).unwrap(), "built here");
        assert_eq!(all(here.parent().unwrap()).iter().filter(|f| f.contains("steam-fan-new")).count(), 0);

        // the wrong download: nothing changes
        let wrong = t.path().join("dl/windows");
        put(&wrong.join("smm2recomp.exe"), "MZ");
        let e = library::redownload(&cfg, &mut db, &g, None, Some(&wrong), &Cancel::default(), &mut |_| {}, quiet).unwrap_err();
        assert!(format!("{e:#}").contains("put back"), "{e:#}");
        assert_eq!(all(&there), shelf);
        std::env::remove_var("XDG_DATA_HOME");
    }

    /// Wonder: one file with the version in its name, beside what it built.
    #[test]
    fn a_new_appimage_takes_the_old_ones_place() {
        let t = tempfile::tempdir().unwrap();
        let (old, new) = (t.path().join("old"), t.path().join("new"));
        elf(&old.join("Wonder-v1.2.0.AppImage"), "");
        put(&old.join("game/libwonder_game.so"), "built");
        put(&old.join("mods/a/x"), "mod");
        put(&old.join("pc-settings.ini"), "mine");
        elf(&new.join("Wonder-v1.3.0.AppImage"), "");
        put(&new.join("mods/readme.txt"), "put mods here");
        let mut sums = Manifest::from([("Wonder-v1.3.0.AppImage".into(), (64, "n".into()))]);
        let had = Manifest::from([("Wonder-v1.2.0.AppImage".into(), (64, "o".into())), ("game/libwonder_game.so".into(), (5, "b".into()))]);
        keep(&old, &new, "Wonder-v1.2.0.AppImage", &mut sums, Some(&had)).unwrap();
        assert_eq!(all(&new), ["Wonder-v1.3.0.AppImage", "game/libwonder_game.so", "mods/a/x", "mods/readme.txt", "pc-settings.ini"]);
        assert_eq!(sums.keys().collect::<Vec<_>>(), ["Wonder-v1.3.0.AppImage", "game/libwonder_game.so"]);
    }

    /// The NAS restarted in the middle: the set-up game isn't lost with the old copy.
    #[test]
    fn a_stopped_update_is_put_right() {
        let t = tempfile::tempdir().unwrap();
        let (shelf, aside) = (t.path().join("Maker 2"), t.path().join("Maker 2.steam-fan-old"));
        heal(&shelf, &aside).unwrap();
        elf(&aside.join("smm2recomp"), "");
        put(&aside.join("data/extracted/smm2game.so"), "built");
        // the new one was only half there
        elf(&shelf.join("smm2recomp"), "new");
        heal(&shelf, &aside).unwrap();
        assert!(shelf.join("data/extracted/smm2game.so").is_file() && !aside.exists());
        // it had all of it already: the old one can go
        elf(&aside.join("smm2recomp"), "");
        heal(&shelf, &aside).unwrap();
        assert!(shelf.join("data/extracted/smm2game.so").is_file() && aside.exists());
    }

    #[test]
    fn a_pc_gets_only_what_changed() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("Game");
        let f = |path: &str, size: u64, mtime: i64, sha: &str| FileEntry { path: path.into(), size, mtime, sha256: Some(sha.into()) };
        let here = |p: &str, text: &str, at: u64| {
            put(&d.join(p), text);
            fs::File::options().write(true).open(d.join(p)).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at)).unwrap();
        };
        here("prog", "aa", 10);
        here("lib/x", "xx", 10);
        here("lib/gone/y", "yy", 10);
        here("cache.bin", "newer here", 99);
        here("set.ini", "mine", 50);
        let before = [f("prog", 2, 10, "1"), f("lib/x", 2, 10, "2"), f("lib/gone/y", 2, 10, "3"), f("cache.bin", 3, 10, "4"), f("set.ini", 1, 10, "5"), f("deleted here", 1, 10, "6")];
        let after = [f("prog", 3, 20, "1b"), f("lib/x", 2, 20, "2"), f("cache.bin", 3, 10, "4"), f("set.ini", 2, 20, "5b"), f("deleted here", 1, 10, "6"), f("new/z", 1, 20, "7")];
        let p = plan(&d, &before, &after).unwrap();
        let names = |l: &[FileEntry]| l.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
        assert_eq!((names(&p.get), names(&p.touch), names(&p.gone)), (vec!["prog".into(), "new/z".into()], vec!["lib/x".to_string()], vec!["lib/gone/y".to_string()]));
        let w = waiting(&d).unwrap();
        put(&w.join("prog"), "bbb");
        assert!(finish(&d, &w, &p).is_err() && fs::read_to_string(d.join("prog")).unwrap() == "aa", "not all here: nothing changes");
        put(&w.join("new/z"), "z");
        finish(&d, &w, &p).unwrap();
        assert_eq!(all(&d), ["cache.bin", "lib/x", "new/z", "prog", "set.ini"]);
        assert!(same(&d.join("lib/x"), &after[1]) && !w.exists());
        assert!(plan(&d, &[], &[f("../x", 1, 1, "")]).is_err());
    }
}
