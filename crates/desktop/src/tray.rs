//! Steam-Fan's tray icon, there while Steam-Fan runs: Show Steam-Fan, the games played lately
//! (click one to play it), Quit. Closing the window keeps Steam-Fan here, as Steam does; Quit
//! ends it. Started again, the window already running comes forward (see `one`).

use std::sync::Mutex;
use std::time::SystemTime;
use steam_fan_core::{library, Db, Game};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};

const RECENT: usize = 5;
const ID: &str = "main";

/// The games the menu shows now, and when the library last changed when it was made.
static SHOWN: Mutex<Vec<String>> = Mutex::new(Vec::new());
static SEEN: Mutex<Option<SystemTime>> = Mutex::new(None);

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
        "show" => show(app),
        "quit" => app.exit(0),
        _ => {
            if let Some(game) = id.strip_prefix("play:") {
                // off the menu's thread: finding the game in Steam reads its library
                let (app, game) = (app.clone(), game.to_string());
                std::thread::spawn(move || {
                    if let Err(e) = crate::play(app, game) {
                        steam_fan_core::notify("Steam-Fan: can't play", &e);
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::one;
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
        assert_eq!(shown.load(Ordering::SeqCst), 2);
        one::forget();
        assert!(!dir.join("app.port").exists());
        let _ = std::fs::remove_dir_all(&t);
    }
}
