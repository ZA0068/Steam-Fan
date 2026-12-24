//! Steam-Fan core: the shelf (NAS) holds every game, the box (this PC) plays
//! them, and Steam is the one launcher for all of them.

pub mod archive;
pub mod artwork;
pub mod config;
pub mod db;
pub mod gamebanana;
pub mod gamejolt;
pub mod github;
pub mod icons;
pub mod import;
pub mod integrity;
pub mod launch;
pub mod library;
pub mod own;
pub mod pending;
pub mod emulators;
pub mod platform;
pub mod reach;
pub mod remote;
pub mod saves;
pub mod shelf;
pub mod source;
pub mod steam;
pub mod system_files;
pub mod transfer;
pub mod trash;
pub mod vdf;
pub mod webapi;

pub use config::Config;
pub use db::Db;
pub use shelf::{Game, Kind, Platform};

/// `20261124-201500`, for backups and markers.
pub fn now_stamp() -> String {
    let out = std::process::Command::new("date").arg("+%Y%m%d-%H%M%S").output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        _ => format!(
            "{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
        ),
    }
}

/// A desktop notification, if `notify-send` is installed. Never fails.
pub fn notify(title: &str, body: &str) {
    platform::notify(title, body)
}

/// Tests that point XDG_* or HOME somewhere else hold this, so they don't run into each other.
#[cfg(test)]
pub(crate) fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}
