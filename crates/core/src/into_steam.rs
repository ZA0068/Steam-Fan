//! Steam's library can only be changed while Steam is closed: Steam is quit, its library updated
//! (`library::sync_to_steam`), and Steam started again, with a game if one was to be played.

use crate::config::Config;
use crate::db::Db;
use crate::library::{self, SyncOutcome};
use crate::shelf::Game;
use crate::transfer::Cancel;
use crate::{platform, steam};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The Steam app, as this needs it (tests use a made-up one).
pub trait App {
    fn running(&self) -> bool;
    fn quit(&self);
    /// Start it, on its own: it keeps running when Steam-Fan ends.
    fn start(&self, url: Option<&str>);
    /// Between two looks at whether it's gone, and after that: it finishes writing its files.
    fn pause(&self, long: bool) {
        std::thread::sleep(Duration::from_millis(if long { 2000 } else { 500 }));
    }
    /// How long it gets to quit.
    fn patience(&self) -> Duration {
        Duration::from_secs(90)
    }
}

pub struct Real<'a>(pub &'a Config);

impl App for Real<'_> {
    fn running(&self) -> bool {
        steam::running()
    }
    fn quit(&self) {
        platform::quit_steam(self.0);
    }
    fn start(&self, url: Option<&str>) {
        platform::start_steam(self.0, url);
    }
}

pub struct Done {
    pub sync: SyncOutcome,
    /// Steam ran before, and was started again.
    pub restarted: bool,
}

/// The ids Steam knows the games by. A game that was renamed or moved since Steam's library was
/// last updated is found under its new id too.
pub fn ids(cfg: &Config, db: &Db) -> HashMap<String, u32> {
    let mut ids = steam::shortcut_ids(cfg);
    for (old, new) in db.renames().unwrap_or_default() {
        if let Some(v) = ids.get(&old).copied() {
            ids.insert(new, v);
        }
    }
    ids
}

/// Steam's id for a game: its entry is the whole game's (it starts the version Play uses); an
/// entry from before the game was kept in versions has the version's own id.
pub fn id_of(ids: &HashMap<String, u32>, g: &Game) -> Option<u32> {
    ids.get(&g.title_id()).or_else(|| ids.get(&g.id)).copied()
}

/// Update Steam's library, quitting Steam for it. Steam runs again afterwards if it ran before,
/// also when the update went wrong. With a game to `play`, Steam starts with it; nothing is
/// quit when that game can't be put into Steam.
pub fn update(cfg: &Config, db: &mut Db, app: &dyn App, play: Option<&Game>, cancel: &Cancel, mut status: impl FnMut(&str)) -> Result<Done> {
    if let Some(g) = play {
        let title = g.title_id();
        let would = library::sync_to_steam(cfg, db, &[], false, true, &mut status)?;
        let now: Vec<Game> = db.games()?.into_iter().filter(|o| o.title_id() == title).collect();
        if now.is_empty() {
            bail!("{} can't be put into Steam: it isn't on the shelf any more", g.name);
        }
        if now.iter().any(|o| would.not_playable.contains(&o.id)) {
            bail!("{} can't be put into Steam: no program to start was found in its folder", g.name);
        }
    }
    if cancel.is_cancelled() {
        bail!("stopped");
    }
    // no Steam here, or nobody signed in: said before anything is closed
    steam::user_config_dir(&cfg.steam_root())?;
    let ran = app.running();
    if ran {
        status("quitting Steam");
        app.quit();
        let start = Instant::now();
        while app.running() {
            if start.elapsed() > app.patience() {
                bail!("Steam didn't quit within {} seconds; quit it yourself (Steam > Exit) and try again", app.patience().as_secs());
            }
            if cancel.is_cancelled() {
                bail!("stopped");
            }
            app.pause(false);
        }
        app.pause(true);
    }
    let sync = library::sync_to_steam(cfg, db, &[], false, false, &mut status);
    let id = play.and_then(|g| id_of(&ids(cfg, db), g));
    let url = id.filter(|_| sync.is_ok()).map(steam::run_url);
    if ran || url.is_some() {
        status("starting Steam");
        app.start(url.as_deref());
    }
    let sync = sync?;
    if let Some(g) = play {
        id.with_context(|| format!("{} didn't get into Steam's library", g.name))?;
    }
    Ok(Done { sync, restarted: ran })
}

/// How Play starts a game.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum How {
    /// Steam has it under this id.
    Steam(u32),
    /// Steam is there, but doesn't have it ready: it's added first (`update`), or played without.
    Add,
    /// No Steam on this PC, or nobody signed in: Steam-Fan starts it itself.
    Direct,
}

/// Fan games, recomps and emulator games don't need Steam: without one they start all the same.
pub fn how(cfg: &Config, ids: &HashMap<String, u32>, g: &Game, windows: bool) -> How {
    if steam::user_config_dir(&cfg.steam_root()).is_err() {
        return How::Direct;
    }
    match id_of(ids, g) {
        Some(id) if !windows || steam::can_start(cfg, id) => How::Steam(id),
        _ => How::Add,
    }
}

/// Start a game without Steam: `steam-fan launch`, what Steam would run too. It copies the game
/// first if it isn't on this PC, and looks after its saves.
pub fn start_directly(cfg: &Config, g: &Game) -> Result<()> {
    if started(g) {
        bail!("{} is running already", g.name);
    }
    // on Linux a Windows game needs Steam's Proton (or a Wine from the settings): said here
    if g.kind != crate::Kind::Rom {
        platform::game_command(cfg, &g.local_path(cfg).join(&g.program), g.platform)?;
    }
    platform::start_apart(&library::self_exe(), &["launch", &g.title_id()]).with_context(|| format!("{} didn't start", g.name))
}

/// The game that's being played now, if one is: quitting Steam would close it.
pub fn playing() -> Option<String> {
    // tests don't look at what's played on the PC they run on
    if cfg!(test) {
        return None;
    }
    playing_in(platform::processes().iter().map(|p| p.cmd.as_str()))
}

fn playing_in<'a>(cmds: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut found = None;
    for c in cmds {
        // what Steam-Fan starts says which game it is
        if let Some(id) = launched(c) {
            return Some(id.rsplit('/').next().unwrap_or(id).to_string());
        }
        // Steam on Linux runs every game under this
        if c.contains("/reaper SteamLaunch AppId=") {
            found = Some("A game".to_string());
        }
    }
    found
}

/// Has Steam started this game (it copies its files or runs)?
pub fn started(g: &Game) -> bool {
    let id = g.title_id();
    platform::processes().iter().any(|p| launched(&p.cmd).is_some_and(|c| c == id))
}

/// The game a `steam-fan launch <id> <program…>` starts: the id is one of its arguments, and
/// ends where the program Steam passes begins.
fn launched(cmd: &str) -> Option<&str> {
    let (prog, rest) = cmd.split_once(" launch ")?;
    let prog = prog.trim_matches('"');
    if !(prog.ends_with("steam-fan") || prog.ends_with("steam-fan.exe")) || prog.contains(" SteamLaunch ") {
        return None;
    }
    let kinds = ["fan:", "recomp:", "nonsteam:", "rom:"];
    let rest = rest.trim_start_matches('"');
    kinds.iter().any(|k| rest.starts_with(k)).then(|| {
        let end = [" /", " \"", "\" ", " Z:\\", " C:\\"].iter().filter_map(|e| rest.find(e)).min().unwrap_or(rest.len());
        rest[..end].trim_end_matches('"')
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::fs;

    #[derive(Default)]
    struct Made {
        runs: Cell<bool>,
        stuck: bool,
        /// what happens the moment Steam is gone
        gone: Option<Box<dyn Fn()>>,
        log: RefCell<Vec<String>>,
    }
    impl App for Made {
        fn running(&self) -> bool {
            self.runs.get()
        }
        fn quit(&self) {
            self.log.borrow_mut().push("quit".into());
            if !self.stuck {
                self.runs.set(false);
                if let Some(f) = &self.gone {
                    f();
                }
            }
        }
        fn start(&self, url: Option<&str>) {
            self.runs.set(true);
            self.log.borrow_mut().push(format!("start {}", url.unwrap_or("-")));
        }
        fn pause(&self, _: bool) {}
        fn patience(&self) -> Duration {
            Duration::from_millis(30)
        }
    }

    fn shelf(r: &std::path::Path) -> Config {
        std::env::set_var("XDG_DATA_HOME", r.join("data"));
        let s = |p: &str| r.join(p).to_string_lossy().into_owned();
        fs::create_dir_all(r.join("shelf/fangames/Mario/SM63")).unwrap();
        fs::write(r.join("shelf/fangames/Mario/SM63/sm63.exe"), b"MZ").unwrap();
        fs::create_dir_all(r.join("shelf/fangames/Mario/Only Notes")).unwrap();
        fs::write(r.join("shelf/fangames/Mario/Only Notes/readme.txt"), b"hi").unwrap();
        fs::create_dir_all(r.join("steam/userdata/7/config")).unwrap();
        Config { shelf: s("shelf"), fan_local: s("pc/NonSteam"), steam_root: s("steam"), ..Default::default() }
    }

    fn game(db: &Db, id: &str) -> Game {
        db.games().unwrap().into_iter().find(|g| g.id == id).unwrap()
    }

    #[test]
    fn a_game_steam_doesnt_have_is_added_and_started() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let cfg = shelf(t.path());
        let mut db = Db::in_memory().unwrap();
        library::refresh(&cfg, &mut db, false, |_| {}).unwrap();
        let g = game(&db, "fan:Mario/SM63");
        assert_eq!(id_of(&ids(&cfg, &db), &g), None);

        // Steam runs: it's closed for the update, then opened with the game
        let app = Made { runs: Cell::new(true), ..Default::default() };
        let d = update(&cfg, &mut db, &app, Some(&g), &Cancel::default(), |_| {}).unwrap();
        assert!(d.restarted && d.sync.steam.added.contains(&g.id));
        let url = steam::run_url(id_of(&ids(&cfg, &db), &g).unwrap());
        assert_eq!(*app.log.borrow(), ["quit".to_string(), format!("start {url}")]);

        // Steam is closed: only opened, with the game
        let app = Made::default();
        assert!(!update(&cfg, &mut db, &app, Some(&g), &Cancel::default(), |_| {}).unwrap().restarted);
        assert_eq!(*app.log.borrow(), [format!("start {url}")]);

        // only the update: Steam comes back if it ran, and isn't opened if it didn't
        let app = Made { runs: Cell::new(true), ..Default::default() };
        update(&cfg, &mut db, &app, None, &Cancel::default(), |_| {}).unwrap();
        assert_eq!(*app.log.borrow(), ["quit", "start -"]);
        let app = Made::default();
        update(&cfg, &mut db, &app, None, &Cancel::default(), |_| {}).unwrap();
        assert!(app.log.borrow().is_empty());
        std::env::remove_var("XDG_DATA_HOME");
    }

    #[test]
    fn steam_isnt_closed_for_nothing_and_comes_back_when_it_goes_wrong() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let cfg = shelf(t.path());
        let mut db = Db::in_memory().unwrap();
        library::refresh(&cfg, &mut db, false, |_| {}).unwrap();
        let no = |app: &Made, db: &mut Db, g: &Game, c: &Cancel| format!("{:#}", update(&cfg, db, app, Some(g), c, |_| {}).err().unwrap());

        // nothing to start in it
        let app = Made { runs: Cell::new(true), ..Default::default() };
        let notes = game(&db, "fan:Mario/Only Notes");
        assert!(no(&app, &mut db, &notes, &Cancel::default()).contains("no program"));
        assert!(app.log.borrow().is_empty(), "Steam is left alone");

        // stopped before anything happened
        let g = game(&db, "fan:Mario/SM63");
        let c = Cancel::default();
        c.cancel();
        assert_eq!(no(&app, &mut db, &g, &c), "stopped");
        assert!(app.log.borrow().is_empty());

        // nobody signed in to Steam on this PC yet
        let nobody = Config { steam_root: t.path().join("pc").to_string_lossy().into(), ..cfg.clone() };
        fs::create_dir_all(t.path().join("pc/config")).unwrap();
        let e = update(&nobody, &mut db, &app, None, &Cancel::default(), |_| {}).err().unwrap();
        assert!(format!("{e:#}").contains("sign in with your own account"));
        assert!(app.log.borrow().is_empty());

        // it doesn't quit
        let app = Made { runs: Cell::new(true), stuck: true, ..Default::default() };
        assert!(no(&app, &mut db, &g, &Cancel::default()).contains("didn't quit"));
        assert_eq!(*app.log.borrow(), ["quit"]);

        // the shelf goes away the moment Steam is closed: Steam still comes back
        let (a, b) = (t.path().join("shelf"), t.path().join("away"));
        let app = Made { runs: Cell::new(true), gone: Some(Box::new(move || fs::rename(&a, &b).unwrap())), ..Default::default() };
        no(&app, &mut db, &g, &Cancel::default());
        assert_eq!(*app.log.borrow(), ["quit", "start -"]);

        // gone from the start: Steam isn't touched
        let app = Made { runs: Cell::new(true), ..Default::default() };
        no(&app, &mut db, &g, &Cancel::default());
        assert!(app.log.borrow().is_empty());
        std::env::remove_var("XDG_DATA_HOME");
    }

    /// Looks at this PC: cargo test -p steam-fan-core playing_now -- --ignored --nocapture
    #[test]
    #[ignore]
    fn playing_now() {
        println!("{:?}", playing_in(platform::processes().iter().map(|p| p.cmd.as_str())));
    }

    /// Steam starts games where it can; a PC without one, or where nobody signed in, plays too.
    #[test]
    fn games_start_without_steam_too() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let cfg = shelf(t.path());
        let mut db = Db::in_memory().unwrap();
        library::refresh(&cfg, &mut db, false, |_| {}).unwrap();
        let g = game(&db, "fan:Mario/SM63");
        let how = |cfg: &Config, db: &Db, windows| how(cfg, &ids(cfg, db), &g, windows);
        // Steam is here, the game isn't in it yet
        assert_eq!(how(&cfg, &db, true), How::Add);
        update(&cfg, &mut db, &Made::default(), Some(&g), &Cancel::default(), |_| {}).unwrap();
        let id = id_of(&ids(&cfg, &db), &g).unwrap();
        assert_eq!(how(&cfg, &db, false), How::Steam(id));
        // an entry Windows wouldn't start (its folder isn't there): put right first
        assert_eq!(how(&cfg, &db, true), How::Add);
        // nobody signed in, then no Steam at all
        let without = |p: &str| Config { steam_root: t.path().join(p).to_string_lossy().into(), ..cfg.clone() };
        fs::create_dir_all(t.path().join("fresh/config")).unwrap();
        assert_eq!(how(&without("fresh"), &db, true), How::Direct);
        assert_eq!(how(&without("none"), &db, true), How::Direct);
        // Linux can't play a Windows game without Proton: that's said, nothing is started
        if platform::LINUX {
            assert!(format!("{:#}", start_directly(&cfg, &g).unwrap_err()).contains("Proton"));
        }
        std::env::remove_var("XDG_DATA_HOME");
    }

    #[test]
    fn what_is_being_played() {
        let ours = "/home/me/.local/bin/steam-fan launch recomp:Super Mario Bros/New Super Mario Bros U Deluxe /home/me/.local/share/Steam/reaper SteamLaunch AppId=4176308780 -- /home/me/x";
        assert_eq!(launched(ours), Some("recomp:Super Mario Bros/New Super Mario Bros U Deluxe"));
        assert_eq!(launched("/home/me/.local/bin/steam-fan launch rom:wii/The Legend of Zelda Skyward Sword [VANP]"), Some("rom:wii/The Legend of Zelda Skyward Sword [VANP]"));
        assert_eq!(launched(r#""C:\Apps\steam-fan.exe" launch "fan:Sonic/Boll" "#), Some("fan:Sonic/Boll"));
        let reaper = "/home/me/.local/share/Steam/steamrt64/reaper SteamLaunch AppId=620 -- /games/portal2";
        assert_eq!(launched(reaper), None);
        assert_eq!(playing_in([reaper].into_iter()), Some("A game".into()));
        assert_eq!(playing_in([reaper, ours].into_iter()), Some("New Super Mario Bros U Deluxe".into()));
        assert_eq!(playing_in(["/usr/bin/grep steam-fan launch", "steam", "/home/me/.local/bin/steam-fan-app"].into_iter()), None);
    }
}
