//! Changes made on this PC while the shelf (or Steam-Fan-Server) can't be reached: a game's or
//! a version's text, its pictures and screenshots, the version Play uses, its collections.
//! They're saved here, where they show at once, and sent to the shelf as soon as it answers
//! again. Until then, what the shelf says about those games doesn't overwrite them here.
//!
//! The list is `pending.json` in Steam-Fan's folder on this PC. Only the newest state of a text
//! or a picture is sent (changing it three times sends it once); screenshots are sent one by one.

use crate::artwork::{self, Art, Shots};
use crate::config::Config;
use crate::db::Db;
use crate::library::Title;
use crate::shelf::Game;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

static ON: AtomicBool = AtomicBool::new(false);
/// One change to the list at a time (the window does several things at once).
static LOCK: Mutex<()> = Mutex::new(());
/// One sending at a time.
static SENDING: Mutex<()> = Mutex::new(());

/// Keep changes for later when the shelf can't be reached, instead of refusing them.
/// For PCs: Steam-Fan-Server writes to its own shelf and never calls this.
pub fn enable() {
    ON.store(true, Ordering::Relaxed);
}

fn on() -> bool {
    #[cfg(test)]
    return TEST_ON.with(|c| c.get());
    #[cfg(not(test))]
    ON.load(Ordering::Relaxed)
}

// tests turn it on for their own thread only
#[cfg(test)]
thread_local! {
    pub(crate) static TEST_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Is a change to be kept on this PC for later (the shelf can't be reached right now)?
/// (Never for a guest: the shelf wouldn't take it.)
pub(crate) fn later(cfg: &Config) -> bool {
    on() && !cfg.shelf_online() && !cfg.guest()
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "change", rename_all = "kebab-case")]
pub enum Change {
    /// A game's info (`id`: the game's): its text, collections, the version Play uses…
    Info { id: String },
    /// A version's own text (`id`: the version's)
    OwnInfo { id: String },
    /// A picture chosen or taken away (`own`: a version's own, `id` the version's)
    Art { id: String, own: bool, art: Art },
    /// A screenshot added: its file in the screenshots folder on this PC
    ShotAdd { id: String, own: bool, name: String },
    /// A screenshot taken away
    ShotRemove { id: String, own: bool, name: String },
}

impl Change {
    fn id(&self) -> &str {
        match self {
            Change::Info { id } | Change::OwnInfo { id } | Change::Art { id, .. } | Change::ShotAdd { id, .. } | Change::ShotRemove { id, .. } => id,
        }
    }
    fn own(&self) -> bool {
        match self {
            Change::Info { .. } => false,
            Change::OwnInfo { .. } => true,
            Change::Art { own, .. } | Change::ShotAdd { own, .. } | Change::ShotRemove { own, .. } => *own,
        }
    }
}

fn file() -> PathBuf {
    crate::config::data_dir().join("pending.json")
}

fn load() -> Vec<Change> {
    fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save(list: &[Change]) -> Result<()> {
    let p = file();
    if list.is_empty() {
        let _ = fs::remove_file(&p);
        return Ok(());
    }
    fs::create_dir_all(p.parent().unwrap())?;
    let tmp = p.with_extension("json.new");
    fs::write(&tmp, serde_json::to_string_pretty(list)?)?;
    fs::rename(tmp, p)?;
    Ok(())
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keep a change for when the shelf is back.
pub(crate) fn add(c: Change) -> Result<()> {
    let _l = lock();
    let mut list = load();
    match &c {
        // what's sent is how it is then: once is enough
        Change::Info { .. } | Change::OwnInfo { .. } | Change::Art { .. } => list.retain(|x| *x != c),
        // added here and taken away again: the shelf never needs to hear of it
        Change::ShotRemove { id, own, name } => {
            let added = Change::ShotAdd { id: id.clone(), own: *own, name: name.clone() };
            if list.contains(&added) {
                list.retain(|x| *x != added);
                return save(&list);
            }
        }
        Change::ShotAdd { .. } => {}
    }
    list.push(c);
    save(&list)
}

fn done(c: &Change) {
    let _l = lock();
    let mut list = load();
    if let Some(i) = list.iter().position(|x| x == c) {
        list.remove(i);
        let _ = save(&list);
    }
}

/// How many changes wait for the shelf.
pub fn count() -> usize {
    load().len()
}

/// Does a change to this game or version (its id) wait for the shelf? Then what the shelf has
/// for it isn't copied here: it would undo the change.
pub fn waiting(id: &str) -> bool {
    // no list (nearly always): one look at the disk
    if !file().exists() {
        return false;
    }
    load().iter().any(|c| c.id() == id)
}

/// The game, or the version, a change is about.
fn target<'a>(titles: &'a [Title], c: &Change) -> Option<&'a Game> {
    if c.own() {
        titles.iter().flat_map(|t| &t.versions).find(|v| v.id == c.id())
    } else {
        titles.iter().find(|t| t.id() == c.id()).map(|t| &t.game)
    }
}

fn send(cfg: &Config, g: &Game, c: &Change) -> Result<()> {
    // gone again since the last look: keep it for the next time
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    match c {
        Change::Info { .. } => artwork::save_info(cfg, g, &artwork::info(g)),
        Change::OwnInfo { .. } => crate::own::save_info(cfg, g, &crate::own::info(g)),
        Change::Art { own: false, art, .. } => match artwork::local(g, *art) {
            Some(p) => artwork::store_file(cfg, g, *art, &p).map(|_| ()),
            None => artwork::remove(cfg, g, *art),
        },
        Change::Art { own: true, art, .. } => match crate::own::local(g, *art) {
            Some(p) => crate::own::store(cfg, g, *art, &fs::read(&p)?).map(|_| ()),
            None => crate::own::remove(cfg, g, *art),
        },
        Change::ShotAdd { own, name, .. } => {
            let s = Shots::of(g, *own);
            let p = s.cache().join(name);
            if !p.is_file() {
                return Ok(()); // taken away on this PC by hand
            }
            artwork::add_shots(cfg, s, &[p]).map(|_| ())
        }
        // one the shelf no longer has is fine
        Change::ShotRemove { own, name, .. } => {
            if let Err(e) = artwork::remove_shot(cfg, Shots::of(g, *own), name) {
                // not sent at all (the server is gone again): try again later
                if !cfg.shelf_online() {
                    return Err(e);
                }
            }
            Ok(())
        }
    }
}

/// Send the changes kept on this PC to the shelf, oldest first, then take what the shelf has
/// for those games (its names for the screenshots, the pictures' dates). Stops at the first
/// change that fails: it and the ones after it are tried again next time.
/// Returns how many were sent (0 when another sending is under way).
pub fn flush(cfg: &Config, db: &Db) -> Result<usize> {
    let Ok(_s) = SENDING.try_lock() else { return Ok(0) };
    let mut list = load();
    if list.is_empty() || !cfg.shelf_online() {
        return Ok(0);
    }
    // an older Steam-Fan-Server would put a version's own screenshots on the whole game:
    // those wait until it's updated (the rest is sent)
    if cfg.server_mode() && !crate::remote::server_knows(cfg, "own-shots") {
        list.retain(|c| !matches!(c, Change::ShotAdd { own: true, .. } | Change::ShotRemove { own: true, .. }));
        if list.is_empty() {
            return Ok(0);
        }
    }
    let titles = crate::library::titles(db.games()?);
    let mut sent = 0;
    let mut touched: Vec<(String, bool)> = vec![];
    let mut failed = None;
    for c in &list {
        match target(&titles, c) {
            // the game isn't in the library any more: nothing to send it to
            None => done(c),
            Some(g) => match send(cfg, g, c) {
                Ok(()) => {
                    done(c);
                    sent += 1;
                    if !touched.iter().any(|(id, own)| id == c.id() && *own == c.own()) {
                        touched.push((c.id().to_string(), c.own()));
                    }
                }
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            },
        }
    }
    for (id, own) in &touched {
        if waiting(id) {
            continue;
        }
        let probe = if *own { Change::OwnInfo { id: id.clone() } } else { Change::Info { id: id.clone() } };
        if let Some(g) = target(&titles, &probe) {
            let _ = if cfg.server_mode() {
                if *own { crate::remote::update_own(cfg, g) } else { crate::remote::update_entry(cfg, g) }
            } else {
                if *own { crate::own::mirror(cfg, g) } else { artwork::mirror(cfg, g) };
                Ok(())
            };
        }
    }
    match failed {
        Some(e) if sent == 0 => Err(e),
        _ => Ok(sent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_keeps_the_newest_state_once() {
        let _env = crate::env_lock();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", tmp.path());
        let info = Change::Info { id: "fan:A/B".into() };
        add(info.clone()).unwrap();
        add(info.clone()).unwrap();
        assert_eq!(count(), 1, "a text changed twice is sent once");
        assert!(waiting("fan:A/B"));
        assert!(!waiting("fan:A/C"));
        let shot = |own| Change::ShotAdd { id: "fan:A/B@1".into(), own, name: "001-a.png".into() };
        add(shot(true)).unwrap();
        add(Change::ShotRemove { id: "fan:A/B@1".into(), own: true, name: "001-a.png".into() }).unwrap();
        assert_eq!(count(), 1, "added and taken away again: nothing to send");
        add(Change::ShotRemove { id: "fan:A/B@1".into(), own: true, name: "002-b.png".into() }).unwrap();
        assert_eq!(count(), 2);
        done(&info);
        assert!(!waiting("fan:A/B"));
        done(&Change::ShotRemove { id: "fan:A/B@1".into(), own: true, name: "002-b.png".into() });
        assert_eq!(count(), 0);
        assert!(!file().exists(), "an empty list leaves no file");
        std::env::remove_var("XDG_DATA_HOME");
    }
}
