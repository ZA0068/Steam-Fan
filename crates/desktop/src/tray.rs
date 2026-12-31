//! Steam-Fan's tray icon, there while Steam-Fan runs: Show Steam-Fan, the work going on (how
//! far each job is), the games played lately (click one to play it), Quit. Closing the window keeps Steam-Fan here, as Steam does; Quit
//! ends it. Started again, the window already running comes forward (see `one`).

use crate::jobs::JobView;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use steam_fan_core::{library, transfer, Db, Game};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};

const RECENT: usize = 5;
const ID: &str = "main";

/// The games the menu shows now, and when the library last changed when it was made.
static SHOWN: Mutex<Vec<String>> = Mutex::new(Vec::new());
static SEEN: Mutex<Option<SystemTime>> = Mutex::new(None);

/// The work going on, as the menu shows it: the running jobs (id, its line), how many wait.
#[derive(Clone, PartialEq)]
struct Work {
    running: Vec<(u64, String)>,
    waiting: usize,
}
static WORK: Mutex<Work> = Mutex::new(Work { running: Vec::new(), waiting: 0 });
/// Those lines in the menu now: their text changes without a new menu.
static LINES: Mutex<Vec<MenuItem<Wry>>> = Mutex::new(Vec::new());
static TOLD: Mutex<Option<Instant>> = Mutex::new(None);

/// A job's line: `Adding Sonic Battle HD V3 · 39% · 4.8 MB/s · about 12 min`.
fn line(j: &JobView) -> String {
    let how_far = match j.fraction {
        Some(f) => {
            let mut s = format!(" · {}%", (f * 100.0).round() as u32);
            if let Some(v) = j.speed.filter(|v| *v > 0) {
                s += &format!(" · {}", transfer::per_second(v));
            }
            if let Some(t) = j.time_left {
                s += &format!(" · {}", transfer::time_text(t));
            }
            s
        }
        None if !j.status.is_empty() => format!(" · {}", j.status),
        None => String::new(),
    };
    let cut = |t: String, most: usize| if t.chars().count() > most { t.chars().take(most.saturating_sub(1)).collect::<String>() + "…" } else { t };
    // a long title is cut, not how far it is
    let t = cut(cut(j.title.clone(), 70usize.saturating_sub(how_far.chars().count()).max(24)) + &how_far, 70);
    // `&` marks a shortcut letter in menus: `&&` shows one
    t.replace('&', "&&")
}

fn waiting_line(n: usize) -> String {
    format!("{n} waiting in line")
}

/// The tray follows the jobs: a line for each running one, how many wait, and the same in the
/// icon's tooltip. A new menu only when a job starts or ends; the percentages change in place,
/// at most once a second.
pub fn jobs(app: &AppHandle, list: &[JobView], force: bool) {
    let Some(tray) = app.tray_by_id(ID) else { return };
    let now = Work {
        running: list.iter().filter(|j| !j.done && !j.waiting).map(|j| (j.id, line(j))).collect(),
        waiting: list.iter().filter(|j| !j.done && j.waiting).count(),
    };
    let same_shape;
    {
        let mut work = WORK.lock().unwrap();
        if *work == now {
            return;
        }
        same_shape = work.running.iter().map(|r| r.0).eq(now.running.iter().map(|r| r.0)) && (work.waiting > 0) == (now.waiting > 0);
        if same_shape && !force {
            let mut told = TOLD.lock().unwrap();
            if told.map_or(false, |t| t.elapsed() < Duration::from_secs(1)) {
                return;
            }
            *told = Some(Instant::now());
        }
        *work = now.clone();
    }
    let tip = match (now.running.as_slice(), now.waiting) {
        ([], 0) => "Steam-Fan".to_string(),
        ([(_, one)], 0) => format!("Steam-Fan · {}", one.replace("&&", "&")),
        (r, w) => format!("Steam-Fan · {} running{}", r.len(), if w > 0 { format!(" · {w} waiting") } else { String::new() }),
    };
    let _ = tray.set_tooltip(Some(tip));
    if same_shape {
        let texts = now.running.iter().map(|r| r.1.clone()).chain((now.waiting > 0).then(|| waiting_line(now.waiting)));
        // copied out first: changing a line waits for the menu's thread, which may want the list
        let lines = LINES.lock().unwrap().clone();
        for (item, text) in lines.iter().zip(texts) {
            let _ = item.set_text(text);
        }
    } else if let Ok(m) = menu(app, &recent()) {
        let _ = tray.set_menu(Some(m));
    }
}

pub fn start(app: &AppHandle) {
    // Linux: the tray needs libayatana-appindicator (or libappindicator), and the tray library
    // panics without it. Steam-Fan then just has no tray icon.
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build(app))) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => eprintln!("Steam-Fan: no tray icon: {e}"),
        Err(_) => eprintln!("Steam-Fan: no tray icon (install libayatana-appindicator for one)"),
    }
}

fn build(app: &AppHandle) -> tauri::Result<()> {
    *SEEN.lock().unwrap() = changed_at();
    let games = recent();
    let menu = menu(app, &games)?;
    *SHOWN.lock().unwrap() = games.iter().map(|g| g.id.clone()).collect();
    // big enough to stay sharp on a 2x screen
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/64x64.png"))?;
    TrayIconBuilder::with_id(ID)
        .icon(icon)
        .tooltip("Steam-Fan")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, e| clicked(app, e.id().as_ref()))
        .build(app)?;
    Ok(())
}

/// Is the icon there (it isn't without the tray library on Linux)? Closing the window then only hides it.
pub fn present(app: &AppHandle) -> bool {
    app.tray_by_id(ID).is_some()
}

/// The window back in front (from the tray, or Steam-Fan started again).
pub fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// The window closed: Steam-Fan stays in the tray. Said once, the first time.
pub fn hidden(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    let told = steam_fan_core::config::data_dir().join("told-tray");
    if !told.exists() {
        let _ = std::fs::write(&told, "");
        steam_fan_core::notify("Steam-Fan is still running", "It's in the tray: click its icon to open it again, or to quit.");
    }
}

/// One Steam-Fan: started again (from the menu, while it's in the tray), the one already
/// running comes forward instead of a second window and a second tray icon. The running one
/// listens on a port of this PC only, one the system picks free, written in its data folder.
pub mod one {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::time::Duration;

    const ASK: &[u8] = b"steam-fan show\n";

    fn port_file() -> std::path::PathBuf {
        steam_fan_core::config::data_dir().join("app.port")
    }

    /// Is Steam-Fan already running? Then it was asked to come forward.
    pub fn already_running() -> bool {
        let Some(port) = std::fs::read_to_string(port_file()).ok().and_then(|p| p.trim().parse::<u16>().ok()) else { return false };
        let Ok(mut s) = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_millis(500)) else { return false };
        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
        let mut ok = [0u8; 2];
        // anything else on that port (the file left from before a restart) doesn't answer "ok"
        s.write_all(ASK).is_ok() && s.read_exact(&mut ok).is_ok() && &ok == b"ok"
    }

    /// Listen for a second start, and bring the window forward when one comes.
    pub fn listen(app: tauri::AppHandle) {
        serve(move || super::show(&app));
    }

    fn serve(come_forward: impl Fn() + Send + 'static) {
        let Ok(l) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) else { return };
        let Ok(addr) = l.local_addr() else { return };
        let _ = std::fs::create_dir_all(steam_fan_core::config::data_dir());
        let _ = std::fs::write(port_file(), addr.port().to_string());
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                if BufReader::new(&s).read_line(&mut line).is_ok() && line.as_bytes() == ASK {
                    let _ = s.write_all(b"ok");
                    come_forward();
                }
            }
        });
    }

    #[cfg(test)]
    pub fn serve_for_test(come_forward: impl Fn() + Send + 'static) {
        serve(come_forward)
    }

    /// Steam-Fan quits: nothing to come forward any more.
    pub fn forget() {
        let _ = std::fs::remove_file(port_file());
    }
}

/// A new menu when other games were played. Cheap enough to call often: unless the library
/// file changed since the last look, nothing is read.
pub fn refresh(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(ID) else { return };
    let at = changed_at();
    {
        let mut seen = SEEN.lock().unwrap();
        if at.is_some() && *seen == at {
            return;
        }
        *seen = at;
    }
    let games = recent();
    let ids: Vec<String> = games.iter().map(|g| g.id.clone()).collect();
    {
        let mut shown = SHOWN.lock().unwrap();
        if *shown == ids {
            return;
        }
        *shown = ids;
    }
    if let Ok(m) = menu(app, &games) {
        let _ = tray.set_menu(Some(m));
    }
}

/// When the library was last written to (a game started writes "started" into it).
fn changed_at() -> Option<SystemTime> {
    let db = steam_fan_core::config::data_dir().join("library.db");
    let wal = db.with_extension("db-wal");
    [db, wal].iter().filter_map(|p| p.metadata().and_then(|m| m.modified()).ok()).max()
}

fn recent() -> Vec<Game> {
    Db::open_default().map(|db| library::recently_played(&db, RECENT)).unwrap_or_default()
}

fn menu(app: &AppHandle, games: &[Game]) -> tauri::Result<Menu<Wry>> {
    let m = Menu::new(app)?;
    m.append(&MenuItem::with_id(app, "show", "Show Steam-Fan", true, None::<&str>)?)?;
    m.append(&PredefinedMenuItem::separator(app)?)?;
    // the work going on: how far each job is (a click opens the window)
    let work = WORK.lock().unwrap().clone();
    let mut lines = vec![];
    if !work.running.is_empty() || work.waiting > 0 {
        m.append(&MenuItem::with_id(app, "working", "Working on", false, None::<&str>)?)?;
        for (id, text) in &work.running {
            let item = MenuItem::with_id(app, format!("job:{id}"), text, true, None::<&str>)?;
            m.append(&item)?;
            lines.push(item);
        }
        if work.waiting > 0 {
            let item = MenuItem::with_id(app, "line", waiting_line(work.waiting), true, None::<&str>)?;
            m.append(&item)?;
            lines.push(item);
        }
        m.append(&PredefinedMenuItem::separator(app)?)?;
    }
    *LINES.lock().unwrap() = lines;
    if games.is_empty() {
        m.append(&MenuItem::with_id(app, "none", "No games played yet", false, None::<&str>)?)?;
    } else {
        m.append(&MenuItem::with_id(app, "recent", "Played lately", false, None::<&str>)?)?;
        for g in games {
            // the version Play starts, by its own name (`Sonic Boll Deluxe` in `Sonic Boll (Series)`);
            // `&` marks a shortcut letter in menus: `&&` shows one
            m.append(&MenuItem::with_id(app, format!("play:{}", g.id), g.version_name().replace('&', "&&"), true, None::<&str>)?)?;
        }
    }
    m.append(&PredefinedMenuItem::separator(app)?)?;
    m.append(&MenuItem::with_id(app, "quit", "Quit Steam-Fan", true, None::<&str>)?)?;
    Ok(m)
}

fn clicked(app: &AppHandle, id: &str) {
    match id {
        "show" | "line" => show(app),
        _ if id.starts_with("job:") => show(app),
        "quit" => app.exit(0),
        _ => {
            if let Some(game) = id.strip_prefix("play:") {
                // off the menu's thread: finding the game in Steam reads its library
                let (app, game) = (app.clone(), game.to_string());
                std::thread::spawn(move || {
                    match crate::play(app.clone(), game, None) {
                        Ok(true) => {}
                        Ok(false) => {
                            show(&app);
                            steam_fan_core::notify("Steam-Fan: not in Steam yet", "Press Play on the game's page: it's added to Steam and started");
                        }
                        Err(e) => steam_fan_core::notify("Steam-Fan: can't play", &e),
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::one;
    use crate::jobs::JobView;

    #[test]
    fn a_jobs_line_in_the_menu() {
        let j = JobView { title: "Adding Mario & Luigi".into(), fraction: Some(0.394), ..Default::default() };
        assert_eq!(super::line(&j), "Adding Mario && Luigi · 39%", "how far, and & shown as itself");
        let j = JobView { speed: Some(4_812_345), time_left: Some(700), ..j };
        assert_eq!(super::line(&j), "Adding Mario && Luigi · 39% · 4.8 MB/s · about 12 min");
        let j = JobView { title: "x".repeat(100), ..j };
        assert!(super::line(&j).ends_with("x… · 39% · 4.8 MB/s · about 12 min") && super::line(&j).chars().count() == 70, "{}", super::line(&j));
        let j = JobView { title: "Reading the shelf".into(), status: "looking for the shelf".into(), ..Default::default() };
        assert_eq!(super::line(&j), "Reading the shelf · looking for the shelf");
        let j = JobView { title: "x".repeat(100), ..Default::default() };
        assert_eq!(super::line(&j).chars().count(), 70, "a long one is cut");
    }
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn a_second_start_brings_the_first_forward() {
        let t = std::env::temp_dir().join(format!("steam-fan-one-{}", std::process::id()));
        std::env::set_var("XDG_DATA_HOME", &t);
        let dir = steam_fan_core::config::data_dir();
        assert!(dir.starts_with(&t), "{}", dir.display());
        assert!(!one::already_running(), "nothing runs yet");
        // a port file left from before a restart, pointing at nothing: not running
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app.port"), "1").unwrap();
        assert!(!one::already_running());
        // something else on the port: it doesn't answer "ok"
        let other = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        std::fs::write(dir.join("app.port"), other.local_addr().unwrap().port().to_string()).unwrap();
        std::thread::spawn(move || {
            for s in other.incoming().flatten() {
                drop(s);
            }
        });
        assert!(!one::already_running());
        // the first Steam-Fan listens; a second start finds it, and it comes forward
        let shown = Arc::new(AtomicUsize::new(0));
        let n = shown.clone();
        one::serve_for_test(move || {
            n.fetch_add(1, Ordering::SeqCst);
        });
        assert!(one::already_running());
        assert!(one::already_running());
        // (it answers first, and comes forward right after)
        for _ in 0..200 {
            if shown.load(Ordering::SeqCst) == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(shown.load(Ordering::SeqCst), 2);
        one::forget();
        assert!(!dir.join("app.port").exists());
        let _ = std::fs::remove_dir_all(&t);
    }
}
