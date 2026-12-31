//! What a guest changes for itself. The shelf is read-only to a guest, but how a game looks on its
//! own PC is up to it: other pictures, screenshots, texts, collections, another name or place.
//!
//! All of that lies over what the shelf says, in `mine/` in the game's (or a version's) picture
//! folder on this PC, and nothing of it goes to the shelf:
//! * `cover.png`, `hero.jpg`, …: shown instead of the shelf's
//! * `screenshots/`: shown after the shelf's; `hidden.json`: the shelf's that aren't shown
//! * `info.json`: only the fields that were changed. Everything else keeps following the shelf.
//!
//! So reading the library again never undoes it, and taking a change away shows the shelf's again.
//! `found/` beside it has what SteamGridDB had for a game the shelf has no picture of: it goes
//! under the shelf's, which wins as soon as there is one.

use crate::artwork::{self, Art, Info, EXTS};
use anyhow::Result;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const DIR: &str = "mine";
const FOUND: &str = "found";
const TEXT: &str = "info.json";
const HIDDEN: &str = "hidden.json";
/// What the About page has. (The rest of `Info`: collections, name, place, versions.)
const ABOUT: [&str; 6] = ["description", "developer", "released", "links", "page", "download"];

/// Is this PC a guest, so that its own go over the shelf's? Asked for every picture shown, so the
/// answer is remembered for a moment.
pub fn on() -> bool {
    #[cfg(test)]
    return crate::remote::guest_token();
    #[cfg(not(test))]
    {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        static LAST: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
        let mut l = LAST.lock().unwrap_or_else(|e| e.into_inner());
        match *l {
            Some((at, is)) if at.elapsed() < Duration::from_secs(2) => is,
            _ => {
                let is = crate::remote::guest_token();
                *l = Some((Instant::now(), is));
                is
            }
        }
    }
}

/// `cache`: a game's or a version's picture folder (`artwork::cache_dir`, `own::cache`).
pub fn dir(cache: &Path) -> PathBuf {
    cache.join(DIR)
}

fn found_dir(cache: &Path) -> PathBuf {
    cache.join(FOUND)
}

// ---------------------------------------------------------------- pictures

/// This PC's own pictures of a game, by name. None of them: not a guest.
pub(crate) fn pictures(cache: &Path) -> Vec<(String, PathBuf)> {
    if on() { artwork::pictures_in(&dir(cache)) } else { vec![] }
}

/// The ones SteamGridDB had.
pub(crate) fn found(cache: &Path) -> Vec<(String, PathBuf)> {
    if on() { artwork::pictures_in(&found_dir(cache)) } else { vec![] }
}

/// Which pictures this PC chose itself.
pub fn arts(cache: &Path) -> Vec<Art> {
    let have = pictures(cache);
    Art::all().into_iter().filter(|a| artwork::pick(&have, &[a.name()]).is_some()).collect()
}

fn put(dir: PathBuf, art: Art, data: &[u8], ext: &str) -> Result<PathBuf> {
    fs::create_dir_all(&dir)?;
    clear(&dir, art);
    let p = dir.join(format!("{}.{ext}", art.name()));
    fs::write(&p, data)?;
    Ok(p)
}

fn clear(dir: &Path, art: Art) {
    for e in EXTS {
        let _ = fs::remove_file(dir.join(format!("{}.{e}", art.name())));
    }
    artwork::forget_views(dir, art.name());
}

pub(crate) fn store(cache: &Path, art: Art, data: &[u8], ext: &str) -> Result<PathBuf> {
    put(dir(cache), art, data, ext)
}

pub(crate) fn store_found(cache: &Path, art: Art, data: &[u8], ext: &str) -> Result<PathBuf> {
    put(found_dir(cache), art, data, ext)
}

/// The shelf's again.
pub(crate) fn remove(cache: &Path, art: Art) {
    clear(&dir(cache), art);
}

// ---------------------------------------------------------------- texts

type Fields = serde_json::Map<String, serde_json::Value>;

fn fields(i: &Info) -> Fields {
    match serde_json::to_value(i) {
        Ok(serde_json::Value::Object(m)) => m,
        _ => Fields::new(),
    }
}

fn changed(cache: &Path) -> Fields {
    fs::read(dir(cache).join(TEXT)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write(cache: &Path, changed: &Fields) -> Result<()> {
    let p = dir(cache).join(TEXT);
    if changed.is_empty() {
        let _ = fs::remove_file(p);
        return Ok(());
    }
    fs::create_dir_all(dir(cache))?;
    let new = p.with_extension("json.new");
    fs::write(&new, serde_json::to_vec_pretty(changed)?)?;
    fs::rename(new, p)?;
    Ok(())
}

/// What the shelf says about a game, with what this PC changed over it.
pub(crate) fn over(cache: &Path, shelf: Info) -> Info {
    if !on() {
        return shelf;
    }
    let mine = changed(cache);
    if mine.is_empty() {
        return shelf;
    }
    let mut all = fields(&shelf);
    for (k, v) in mine {
        // (null: the shelf has something there, and this PC nothing)
        if v.is_null() {
            all.remove(&k);
        } else {
            all.insert(k, v);
        }
    }
    serde_json::from_value(serde_json::Value::Object(all)).unwrap_or(shelf)
}

/// Keep what differs from the shelf's. What's the same follows the shelf (again).
pub(crate) fn save_info(cache: &Path, shelf: &Info, new: &Info) -> Result<()> {
    let (was, now) = (fields(shelf), fields(new));
    let keys: BTreeSet<&String> = was.keys().chain(now.keys()).collect();
    let mine = keys.into_iter().filter(|k| was.get(*k) != now.get(*k)).map(|k| (k.clone(), now.get(k).cloned().unwrap_or_default())).collect();
    write(cache, &mine)
}

/// Has this PC an About text of its own for it?
pub fn has_text(cache: &Path) -> bool {
    on() && changed(cache).keys().any(|k| ABOUT.contains(&k.as_str()))
}

/// The shelf's About text again. Collections, name and place stay as they were chosen here.
pub fn forget_text(cache: &Path) -> Result<()> {
    let mut mine = changed(cache);
    mine.retain(|k, _| !ABOUT.contains(&k.as_str()));
    write(cache, &mine)
}

// ---------------------------------------------------------------- screenshots

pub(crate) fn shots_dir(cache: &Path) -> PathBuf {
    dir(cache).join("screenshots")
}

/// This PC's own screenshot of that name.
pub fn shot(cache: &Path, name: &str) -> Option<PathBuf> {
    Some(shots_dir(cache).join(name)).filter(|p| on() && p.is_file())
}

pub(crate) fn hidden(cache: &Path) -> Vec<String> {
    if !on() {
        return vec![];
    }
    fs::read(dir(cache).join(HIDDEN)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// How many of the shelf's screenshots aren't shown here.
pub fn hidden_shots(cache: &Path) -> usize {
    hidden(cache).len()
}

/// Don't show one of the shelf's.
pub(crate) fn hide(cache: &Path, name: &str) -> Result<()> {
    let mut l = hidden(cache);
    if !l.iter().any(|n| n == name) {
        l.push(name.to_string());
    }
    fs::create_dir_all(dir(cache))?;
    Ok(fs::write(dir(cache).join(HIDDEN), serde_json::to_vec(&l)?)?)
}

/// Show all of the shelf's again.
pub fn show_shots(cache: &Path) {
    let _ = fs::remove_file(dir(cache).join(HIDDEN));
}
