//! Steam-Fan's own updates in the window: looked for in the background, downloaded, and put in
//! when nothing is in the way: at the next start (before the window opens), on "Restart now", or
//! while Steam-Fan has been in the tray for a while with nothing to do (it goes back there).
//! What an update is and how it's put in: `steam_fan_core::app_update`.

use crate::App;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use steam_fan_core::app_update::{self as up, New, Way, AFTER, HIDDEN};
use steam_fan_core::{transfer, Config};
use tauri::{AppHandle, Emitter, Manager, State};

/// Between two looks at GitHub.
const LOOK_EVERY: Duration = Duration::from_secs(4 * 3600);
/// A release that has no file for this PC yet: GitHub is still building it.
const LOOK_SOON: Duration = Duration::from_secs(15 * 60);
/// This long in the tray without anything to do, then it may start anew by itself.
const QUIET: Duration = Duration::from_secs(5 * 60);

/// What the window shows.
#[derive(Serialize, Clone, Default)]
pub struct View {
    /// This Steam-Fan's version.
    here: &'static str,
    /// "" (not looked yet) · looking · newest · found (its file isn't downloaded) · soon (GitHub is still
    /// building it) · loading · ready (a new start puts it in) · by-hand · failed
    state: &'static str,
    /// The new version (ready, but none: another build was installed while this one runs).
    version: String,
    page: String,
    fraction: Option<f32>,
    /// Why it failed, or why it can't be put in from here.
    text: String,
    /// The version before, at the first start after an update.
    was: Option<String>,
    /// Windows asks for permission first.
    asks: bool,
    auto: bool,
}

static VIEW: Mutex<Option<View>> = Mutex::new(None);
static FOUND: Mutex<Option<New>> = Mutex::new(None);
static WORKING: AtomicBool = AtomicBool::new(false);

fn view() -> View {
    VIEW.lock().unwrap().get_or_insert_with(|| View { here: up::VERSION, ..Default::default() }).clone()
}

fn show(app: &AppHandle, change: impl FnOnce(&mut View)) {
    let mut v = view();
    change(&mut v);
    *VIEW.lock().unwrap() = Some(v);
    let _ = app.emit("app-update", app_update(app.state()));
}

/// Before the window opens: an update that waits goes in now. True: this Steam-Fan ends, the new
/// one is starting.
pub fn at_start(cfg: &Config, hidden: bool) -> bool {
    let way = up::way();
    let Some(r) = up::ready(&way).filter(|r| cfg.auto_update && !way.asks() && r.tries < up::TRIES) else { return false };
    if up::in_the_way().is_some() {
        return false;
    }
    match new_start(&way, Some(&r), hidden) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("Steam-Fan: the update to {} didn't go in: {e:#}", r.version);
            false
        }
    }
}

/// Put the update in (none: it's in already), and start the new Steam-Fan. This one ends then.
fn new_start(way: &Way, r: Option<&up::Ready>, hidden: bool) -> anyhow::Result<()> {
    let mut args = vec![AFTER.to_string(), std::process::id().to_string()];
    if hidden {
        args.push(HIDDEN.into());
    }
    let c = match r {
        Some(r) => up::put_in(way, r, &args)?,
        None => Some(up::start_command(way, &args)),
    };
    match c {
        Some(mut c) => up::start_new(&mut c),
        None => Ok(()),
    }
}

/// The Steam-Fan this one comes after is still ending: wait for it (its tray icon, its port).
pub fn wait_for_the_old_one() {
    let args: Vec<String> = std::env::args().collect();
    let Some(pid) = args.iter().position(|a| a == AFTER).and_then(|i| args.get(i + 1)?.parse::<u32>().ok()) else { return };
    let t0 = std::time::Instant::now();
    while t0.elapsed() < Duration::from_secs(20) && steam_fan_core::platform::alive(pid) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Look now and then, download what's new, and put it in when Steam-Fan has nothing to do.
pub fn watch(app: AppHandle) {
    std::thread::spawn(move || {
        if let Some(was) = up::just_updated() {
            show(&app, |v| v.was = Some(was));
        }
        std::thread::sleep(Duration::from_secs(if std::env::var_os("STEAM_FAN_RELEASES").is_some() { 2 } else { 20 }));
        // by the clock, not by counting: the PC may sleep in between
        let mut next = SystemTime::now();
        let mut quiet_since: Option<SystemTime> = None;
        loop {
            let auto = app.state::<App>().cfg.lock().unwrap().auto_update;
            let way = up::way();
            if view().state != "ready" && up::replaced(&way) {
                show(&app, |v| (v.state, v.version, v.text) = ("ready", String::new(), String::new()));
            }
            if auto && view().state != "ready" && SystemTime::now() >= next {
                look(&app, true);
                next = SystemTime::now() + if view().state == "soon" { LOOK_SOON } else { LOOK_EVERY };
            }
            let quiet = auto && view().state == "ready" && !way.asks() && idle(&app);
            quiet_since = if quiet { quiet_since.or_else(|| Some(SystemTime::now())) } else { None };
            let wait = std::env::var("STEAM_FAN_RELEASES").map_or(QUIET, |_| Duration::from_secs(4));
            if quiet_since.and_then(|t| t.elapsed().ok()).is_some_and(|q| q >= wait) {
                let tried = up::ready(&way).map_or(0, |r| r.tries);
                if tried < up::TRIES {
                    if let Err(e) = restart(&app, true) {
                        eprintln!("Steam-Fan: the update didn't go in: {e}");
                    }
                }
                quiet_since = None;
            }
            std::thread::sleep(Duration::from_secs(if quiet_since.is_some() { 2 } else { 15 }));
        }
    });
}

/// In the tray, nothing running or waiting, no game being played.
fn idle(app: &AppHandle) -> bool {
    let away = app.get_webview_window("main").is_some_and(|w| !w.is_visible().unwrap_or(true));
    away && busy(app).is_none()
}

fn busy(app: &AppHandle) -> Option<String> {
    if let Some(j) = app.state::<App>().jobs.list().iter().find(|j| !j.done) {
        return Some(format!("Steam-Fan is still working ({})", j.title));
    }
    up::in_the_way()
}

/// Is there a newer one? Then get it ready (`get`), or only say so.
fn look(app: &AppHandle, get: bool) {
    if WORKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let way = up::way();
    let done = (|| -> anyhow::Result<()> {
        // downloaded earlier: no need to ask
        let waits = up::ready(&way);
        if let Some(r) = waits.as_ref().filter(|r| r.tries < up::TRIES) {
            show(app, |v| {
                (v.state, v.version, v.page, v.asks, v.text) = ("ready", r.version.clone(), r.page.clone(), way.asks(), String::new());
            });
            return Ok(());
        }
        show(app, |v| (v.state, v.text) = ("looking", String::new()));
        let Some(n) = up::look(&way)? else {
            show(app, |v| (v.state, v.version, v.text) = ("newest", String::new(), String::new()));
            return Ok(());
        };
        *FOUND.lock().unwrap() = Some(n.clone());
        let state = match (&way, &n.file) {
            (Way::ByHand(_), _) => "by-hand",
            (_, None) => "soon",
            _ => "found",
        };
        show(app, |v| {
            (v.state, v.version, v.page, v.asks) = (state, n.version.clone(), n.page.clone(), way.asks());
            v.text = if let Way::ByHand(why) = &way { why.to_string() } else { String::new() };
        });
        if waits.is_some_and(|r| r.version == n.version) {
            anyhow::bail!("it was put in {} times and didn't stay. Get it by hand", up::TRIES);
        }
        if state != "found" || !get {
            return Ok(());
        }
        show(app, |v| (v.state, v.fraction) = ("loading", Some(0.0)));
        let app2 = app.clone();
        up::prepare(&way, &n, &transfer::Cancel::default(), &mut |p| {
            let f = p.fraction();
            show(&app2, |v| v.fraction = Some(f));
        })?;
        show(app, |v| (v.state, v.fraction) = ("ready", None));
        Ok(())
    })();
    if let Err(e) = done {
        show(app, |v| (v.state, v.fraction, v.text) = ("failed", None, format!("{e:#}")));
    }
    WORKING.store(false, Ordering::SeqCst);
}

fn restart(app: &AppHandle, hidden: bool) -> Result<(), String> {
    if let Some(b) = busy(app) {
        return Err(format!("{b}: the update goes in after that"));
    }
    let way = up::way();
    let r = up::ready(&way);
    if r.is_none() && !up::replaced(&way) {
        show(app, |v| v.state = "");
        return Err("there's no update to put in: look for it again".into());
    }
    if let Err(e) = new_start(&way, r.as_ref(), hidden) {
        let text = format!("{e:#}");
        show(app, |v| (v.state, v.text) = ("failed", text.clone()));
        return Err(text);
    }
    app.exit(0);
    Ok(())
}

// ---------------------------------------------------------------- the window's commands

#[tauri::command]
pub fn app_update(app: State<'_, App>) -> View {
    View { auto: app.cfg.lock().unwrap().auto_update, ..view() }
}

/// Look now. With `get`, what's found is downloaded too.
#[tauri::command]
pub async fn app_update_look(app: AppHandle, get: bool) -> View {
    let a = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || look(&a, get)).await;
    app_update(app.state())
}

#[tauri::command]
pub async fn app_update_restart(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || restart(&app, false)).await.map_err(|e| e.to_string())?
}

/// By itself, or only when asked. Kept at once, apart from the page's Save.
#[tauri::command]
pub fn app_update_auto(app: AppHandle, on: bool) -> Result<(), String> {
    let state = app.state::<App>();
    {
        let mut cfg = state.cfg.lock().unwrap();
        // only this setting: others changed on the page wait for Save
        let mut saved = Config::load().map_err(|e| format!("{e:#}"))?;
        saved.auto_update = on;
        saved.save().map_err(|e| format!("{e:#}"))?;
        cfg.auto_update = on;
    }
    show(&app, |_| {});
    Ok(())
}
