//! Games whose saves still have to go to the shelf. Steam-Fan backs them up when a game ends;
//! Steam's Stop (or logging out) ends Steam-Fan together with the game, before it can.
//!
//! So a note is kept on this PC (`playing/` in Steam-Fan's folder) from a game's start until its
//! saves are backed up. A note whose Steam-Fan has ended is work left over: the app sends those
//! saves when it finds one, and starting the game again sends them first.

use crate::config::{data_dir, Config};
use crate::db::Db;
use crate::emulators::{Def, Ready};
use crate::shelf::Game;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Note {
    id: String,
    /// The emulator Steam-Fan keeps for it, and its data folders on this PC.
    emulator: Option<String>,
    data: Vec<(PathBuf, String)>,
    /// The Steam-Fan that waits for the game's end: its process, and when that started (a
    /// number alone may belong to another program by now).
    pid: u32,
    since: u64,
}

fn dir() -> PathBuf {
    data_dir().join("playing")
}

fn started(pid: u32) -> Option<u64> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let pid = Pid::from_u32(pid);
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    sys.process(pid).map(|p| p.start_time())
}

/// A game that's running: its saves aren't on the shelf yet.
pub struct Playing(PathBuf);

/// Note that a game starts. Never stands in the way of playing.
pub fn begin(g: &Game, kept: Option<(&Def, &Ready)>) -> Option<Playing> {
    let pid = std::process::id();
    let note = Note {
        id: g.id.clone(),
        emulator: kept.map(|(d, _)| d.id.to_string()),
        data: kept.map(|(_, r)| r.data.clone()).unwrap_or_default(),
        pid,
        since: started(pid)?,
    };
    let f = dir().join(format!("{:08x}-{pid}.json", crc32fast::hash(g.id.as_bytes())));
    fs::create_dir_all(dir()).ok()?;
    // whole or not at all: the app may be looking
    let part = f.with_extension("part");
    fs::write(&part, serde_json::to_vec(&note).ok()?).ok()?;
    fs::rename(&part, &f).ok()?;
    Some(Playing(f))
}

impl Playing {
    /// Its saves are on the shelf.
    pub fn sent(self) {
        let _ = fs::remove_file(self.0);
    }
}

fn notes() -> Vec<(PathBuf, Note)> {
    let Ok(rd) = fs::read_dir(dir()) else { return vec![] };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| Some((p.clone(), serde_json::from_slice(&fs::read(&p).ok()?).ok()?)))
        .collect()
}

/// The notes left over: Steam-Fan ended without backing up. (A process's start time is worked out
/// from the clock, which may be corrected a little meanwhile.)
fn left_over() -> Vec<(PathBuf, Note)> {
    notes().into_iter().filter(|(_, n)| !started(n.pid).is_some_and(|t| t.abs_diff(n.since) < 60)).collect()
}

/// The game a note is about, as it's known now (it may have been renamed or moved), and whether
/// it still runs without its Steam-Fan.
fn look_up(cfg: &Config, db: &Db, id: &str) -> Result<(Option<Game>, bool)> {
    let now = db.renames()?.get(id).cloned().unwrap_or_else(|| id.to_string());
    let game = db.games()?.into_iter().find(|g| g.id == now);
    let runs = game.as_ref().map(|g| g.local_path(cfg)).is_some_and(|p| p.exists() && crate::platform::running_in(&p));
    Ok((game, runs))
}

/// The games whose saves were left on this PC and can go now: the id in the note, and the game
/// (none: it isn't on the shelf any more).
pub fn games(cfg: &Config, db: &Db) -> Vec<(String, Option<Game>)> {
    let mut ids: Vec<String> = left_over().into_iter().map(|(_, n)| n.id).collect();
    ids.sort();
    ids.dedup();
    ids.into_iter()
        .filter_map(|id| match look_up(cfg, db, &id) {
            Ok((game, false)) => Some((id, game)),
            _ => None,
        })
        .collect()
}

/// Send the saves a game left on this PC. False: nothing to send (now).
pub fn send(cfg: &Config, db: &Db, id: &str) -> Result<bool> {
    let left = || left_over().into_iter().filter(|(_, n)| n.id == id).collect::<Vec<_>>();
    if left().is_empty() {
        return Ok(false);
    }
    // the app and a game that starts may both want to: the second waits, and finds nothing left
    let lock = fs::File::create(dir().join("lock"))?;
    lock.lock()?;
    let left = left();
    if left.is_empty() {
        return Ok(false);
    }
    let (game, runs) = look_up(cfg, db, id)?;
    if runs {
        return Ok(false);
    }
    let mut sent = false;
    for (_, n) in &left {
        if let Some(d) = n.emulator.as_deref().and_then(crate::emulators::def) {
            crate::emulators::push_data(cfg, d, &Ready { command: vec![], data: n.data.clone() })?;
            sent = true;
        }
    }
    // (taken off this PC since: that backed them up already)
    if let Some(g) = game.as_ref().filter(|g| g.local_path(cfg).exists()) {
        crate::saves::backup(cfg, g)?;
        sent = true;
    }
    for (f, _) in &left {
        let _ = fs::remove_file(f);
    }
    if sent {
        db.log(game.as_ref().map_or(id, |g| &g.id), "saves backed up afterwards: Steam-Fan had ended before it could");
    }
    Ok(sent)
}

/// Before a game starts: what an earlier run of it left goes first, so the newest saves are on
/// the shelf when it looks for newer ones there.
pub fn send_first(cfg: &Config, db: &Db, g: &Game) {
    if cfg.shelf_online() {
        if let Err(e) = send(cfg, db, &g.id) {
            db.log(&g.id, &format!("saves of an earlier run still not backed up: {e:#}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::{Kind, Platform};

    /// The note of a Steam-Fan that was ended: the saves go to the shelf afterwards. Those of
    /// one that still waits for its game don't.
    #[test]
    fn saves_of_a_cut_off_game_follow() {
        if !crate::platform::LINUX {
            return;
        }
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let shelf = t.path().join("shelf");
        fs::create_dir_all(shelf.join("fangames/Sonic/Boll")).unwrap();
        fs::write(shelf.join("fangames/Sonic/Boll/boll.exe"), "MZ").unwrap();
        let cfg = Config { shelf: shelf.to_string_lossy().into(), fan_local: t.path().join("games").to_string_lossy().into(), ..Default::default() };
        let mut db = Db::open(&t.path().join("library.db")).unwrap();
        crate::library::refresh(&cfg, &mut db, false, |_| {}).unwrap();
        let g = db.games().unwrap().into_iter().find(|g| g.kind == Kind::Fan).unwrap();
        assert!(matches!(g.platform, Platform::Windows));
        let local = g.local_path(&cfg);
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join("boll.exe"), "MZ").unwrap();
        fs::write(local.join("save.dat"), "world 3").unwrap();

        // it runs: this very process is its Steam-Fan
        let playing = begin(&g, None).unwrap();
        assert!(games(&cfg, &db).is_empty());
        assert!(!send(&cfg, &db, &g.id).unwrap());
        // backed up as usual: no note is left
        playing.sent();
        assert!(notes().is_empty());

        // cut off: its Steam-Fan is gone (the number may even belong to another program now)
        let f = begin(&g, None).unwrap().0;
        let mut n: Note = serde_json::from_slice(&fs::read(&f).unwrap()).unwrap();
        n.since -= 1000;
        fs::write(&f, serde_json::to_vec(&n).unwrap()).unwrap();
        assert_eq!(games(&cfg, &db).iter().map(|(id, g)| (id.clone(), g.is_some())).collect::<Vec<_>>(), [(g.id.clone(), true)]);
        // still played, without Steam-Fan: later
        let mut plays = std::process::Command::new("sleep").arg("30").current_dir(&local).spawn().unwrap();
        assert!(games(&cfg, &db).is_empty() && !send(&cfg, &db, &g.id).unwrap());
        plays.kill().unwrap();
        plays.wait().unwrap();
        assert!(send(&cfg, &db, &g.id).unwrap());
        assert_eq!(fs::read_to_string(g.save_path(&cfg).join("game/save.dat")).unwrap(), "world 3");
        assert!(games(&cfg, &db).is_empty() && !send(&cfg, &db, &g.id).unwrap(), "once");

        // the shelf is away: the note stays
        fs::write(&f, serde_json::to_vec(&n).unwrap()).unwrap();
        let away = Config { shelf: t.path().join("gone").to_string_lossy().into(), ..cfg.clone() };
        assert!(send(&away, &db, &g.id).is_err());
        assert_eq!(notes().len(), 1);
        std::env::remove_var("XDG_DATA_HOME");
    }
}
