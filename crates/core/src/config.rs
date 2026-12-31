//! Settings, kept in `~/.config/steam-fan/config.toml`.
//!
//! The shelf is just a folder. Usually it is the NAS share mounted on the PC
//! (`/mnt/nas-games`), but any folder works, for example an external disk or a
//! folder on the desktop. The box is this PC.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// Expand a leading `~/`.
pub fn expand(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        home().join(rest)
    } else if p == "~" {
        home()
    } else {
        PathBuf::from(p)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// The shelf: where every game is stored. NAS mount or any local folder.
    pub shelf: String,
    /// Where fan games are copied on this PC when you press Play.
    pub fan_local: String,
    /// Where other non-Steam games (demos, indie games) are copied.
    pub nonsteam_local: String,
    /// Where recomps (console games made into PC programs) are copied.
    pub recomp_local: String,
    /// Where emulator games are copied.
    pub rom_local: String,
    /// Steam's own folder.
    pub steam_root: String,
    /// Proton version for Windows games. Empty: the one Steam uses for all games.
    pub proton: String,
    /// Optional: lets the app list every game you own, to show which ones aren't archived yet.
    pub steam_api_key: String,
    pub steam_id: String,
    /// How each emulator system on the shelf is played.
    pub emulators: Vec<Emulator>,
    /// Steam-Fan-Server addresses, tried in order (e.g. the Tailscale name, then the home
    /// address). Empty: the shelf is the folder above, not a server.
    pub servers: Vec<String>,
    /// macOS (or Linux without Steam): the Wine that starts Windows games, e.g.
    /// `["wine64"]`. Empty: CrossOver's if installed (bottle "Steam-Fan"), else `wine`.
    pub wine: Vec<String>,
    /// Linux: extra settings for Windows games, `NAME=value` each, e.g. `PROTON_ENABLE_WAYLAND=1`.
    pub windows_env: Vec<String>,
    /// Linux: start Windows games inside gamescope (its own small screen: the game always gets
    /// focus and shows its picture; helps on Plasma/GNOME Wayland with NVIDIA).
    pub gamescope: bool,
    /// Steam-Fan gets and puts in its own new versions by itself (see `app_update`).
    pub auto_update: bool,
}

/// One system folder in `roms/` and the emulator that plays it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Emulator {
    /// Folder name under `roms/`, e.g. `wii`. Matched without regard to case.
    pub system: String,
    /// An emulator Steam-Fan knows (`cemu`, `dolphin`…): kept on the shelf, set up portable,
    /// its saves, states and settings synced. Empty: `command` below, as it is.
    pub uses: String,
    /// Subfolder holding the games, e.g. `GAMES`. Empty: games sit directly in the system folder.
    pub games_dir: String,
    /// File types the emulator starts. The first matching file in a game folder is used.
    pub extensions: Vec<String>,
    /// Command line. `{rom}` becomes the file to start, `{dir}` the game folder.
    pub command: Vec<String>,
    /// The emulator's save folders on this PC. Backed up to the shelf after you play.
    pub save_dirs: Vec<String>,
    /// Game folders whose name contains one of these are not games (updates, DLC, tools).
    pub skip: Vec<String>,
}

impl Default for Emulator {
    fn default() -> Self {
        Emulator {
            system: String::new(),
            uses: String::new(),
            games_dir: "GAMES".into(),
            extensions: vec![],
            command: vec![],
            save_dirs: vec![],
            skip: vec!["(UPDATE DATA)".into(), "(DLC)".into(), "Tools".into()],
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            shelf: "/mnt/nas-games".into(),
            fan_local: "~/Games/NonSteam".into(),
            nonsteam_local: "~/Games/NonSteam/Non-Steam Games".into(),
            recomp_local: "~/Games/Recomps".into(),
            rom_local: "~/Games/Emulation".into(),
            steam_root: crate::platform::default_steam_root(),
            proton: String::new(),
            steam_api_key: String::new(),
            steam_id: String::new(),
            emulators: default_emulators(),
            servers: vec![],
            wine: vec![],
            windows_env: vec![],
            gamescope: false,
            auto_update: true,
        }
    }
}

pub fn default_emulators() -> Vec<Emulator> {
    let e = |system: &str, ext: &[&str], cmd: &[&str], saves: &[&str]| Emulator {
        uses: crate::emulators::for_system(system).map(|d| d.id.to_string()).unwrap_or_default(),
        system: system.into(),
        extensions: ext.iter().map(|s| s.to_string()).collect(),
        command: cmd.iter().map(|s| s.to_string()).collect(),
        save_dirs: saves.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    vec![
        e(
            "wii",
            &["iso", "wbfs", "rvz", "gcz", "ciso", "wad", "dol", "elf"],
            &["dolphin-emu", "-b", "-e", "{rom}"],
            &["~/.local/share/dolphin-emu/Wii/title", "~/.local/share/dolphin-emu/GC"],
        ),
        e(
            "wiiu",
            &["rpx", "wud", "wux", "wua"],
            &["cemu", "-g", "{rom}"],
            &["~/.local/share/Cemu/mlc01/usr/save"],
        ),
        Emulator {
            games_dir: "Games".into(),
            ..e(
                "switch",
                &["nsp", "xci", "nca", "nro"],
                &["ryujinx", "{rom}"],
                &["~/.config/Ryujinx/bis/user/save"],
            )
        },
    ]
}

impl Config {
    pub fn path() -> PathBuf {
        dirs::config_dir().unwrap_or_else(|| home().join(".config")).join("steam-fan/config.toml")
    }

    pub fn load() -> Result<Config> {
        let p = Self::path();
        match std::fs::read_to_string(&p) {
            Ok(s) => {
                let mut c: Config = toml::from_str(&s).with_context(|| format!("{} has a mistake", p.display()))?;
                c.known_emulators();
                Ok(c)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", p.display())),
        }
    }

    /// Settings from before Steam-Fan knew emulators: a system still set to the command it was
    /// given then (`dolphin-emu`, `cemu`, `ryujinx`) uses the emulator Steam-Fan knows instead,
    /// kept on the shelf (that command is still used when the shelf has none and it's installed).
    fn known_emulators(&mut self) {
        let old = default_emulators();
        for e in self.emulators.iter_mut().filter(|e| e.uses.is_empty()) {
            let was_default = old.iter().any(|o| o.system.eq_ignore_ascii_case(&e.system) && o.command == e.command);
            if let (true, Some(d)) = (was_default, crate::emulators::for_system(&e.system)) {
                e.uses = d.id.to_string();
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        let p = Self::path();
        std::fs::create_dir_all(p.parent().unwrap())?;
        let tmp = p.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // the file may hold a Steam API key
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(tmp, p)?;
        Ok(())
    }

    pub fn shelf(&self) -> PathBuf {
        expand(&self.shelf)
    }
    pub fn steam_root(&self) -> PathBuf {
        expand(&self.steam_root)
    }
    pub fn emulator(&self, system: &str) -> Option<&Emulator> {
        self.emulators.iter().find(|e| e.system.eq_ignore_ascii_case(system))
    }

    /// Is the shelf there right now? A NAS that is off shows as an empty or missing folder.
    /// With a server: does it answer?
    pub fn shelf_online(&self) -> bool {
        if self.server_mode() {
            return crate::remote::active(self).is_some();
        }
        shelf_online(&self.shelf())
    }

    /// The shelf is Steam-Fan-Server, not a folder. When no server address answers but the
    /// shelf folder is mounted, the folder is used instead (the server keeps its files there too).
    pub fn server_mode(&self) -> bool {
        if self.servers.is_empty() {
            return false;
        }
        // (a folder would let a guest change what's in it)
        if self.guest() {
            return true;
        }
        crate::remote::active(self).is_some() || !shelf_online(&self.shelf())
    }

    /// Is this PC a guest of the server's shelf (paired with its guest code)? It downloads and
    /// plays games; it changes nothing there, and its saves stay on this PC.
    pub fn guest(&self) -> bool {
        !self.servers.is_empty() && crate::remote::guest_token()
    }

    /// Ask now whether the shelf is there (Update library, "Check now"), instead of using what
    /// was found out a while ago; waits a few seconds at most.
    pub fn recheck_shelf(&self) -> bool {
        if !self.servers.is_empty() {
            crate::remote::recheck(self);
        }
        let shelf = self.shelf();
        crate::reach::recheck(&folder_key(&shelf), std::time::Duration::from_secs(3), move || folder_answers(&shelf).then(String::new));
        self.shelf_online()
    }

    /// How the shelf is reached right now, in words.
    pub fn shelf_via(&self) -> String {
        if self.servers.is_empty() {
            return format!("folder {}", self.shelf().display());
        }
        match crate::remote::active(self) {
            Some(s) => format!("Steam-Fan-Server at {}{}", s.base, if self.guest() { ", as a guest" } else { "" }),
            None if self.guest() => "nothing: the server isn't answering".into(),
            None if shelf_online(&self.shelf()) => format!("folder {} (the server isn't answering)", self.shelf().display()),
            None => "nothing: the server isn't answering and the shelf folder isn't mounted".into(),
        }
    }

    /// Where game saves are kept: on the shelf, or (with a server) in this PC's copy of the
    /// server's save areas, kept in step with it.
    pub fn saves_root(&self) -> PathBuf {
        if self.server_mode() {
            data_dir().join("server-saves")
        } else {
            self.shelf().join("saves")
        }
    }
}

/// Is the shelf folder there (mounted, with something in it)? Remembered for a while, and asked
/// again in the background (see `reach`): a NAS that is off makes a look at its mount hang.
pub fn shelf_online(shelf: &Path) -> bool {
    let p = shelf.to_path_buf();
    crate::reach::ask(&folder_key(shelf), std::time::Duration::from_secs(2), move || folder_answers(&p).then(String::new)).is_some()
}

fn folder_key(shelf: &Path) -> String {
    format!("folder:{}", shelf.display())
}

/// Is there something in this folder, looked at now (a mount of a NAS that is off makes this wait).
pub fn folder_answers(shelf: &Path) -> bool {
    std::fs::read_dir(shelf).map(|mut d| d.next().is_some()).unwrap_or(false)
}

/// Where Steam-Fan keeps its database, icons and log on this PC.
pub fn data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| home().join(".local/share")).join("steam-fan")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_to_the_mounted_shelf_when_no_server_answers() {
        let t = tempfile::tempdir().unwrap();
        let mut c = Config { shelf: t.path().to_string_lossy().into(), ..Default::default() };
        c.servers = vec!["http://127.0.0.1:9".into()]; // nothing listens there
        crate::remote::forget();
        assert!(c.server_mode(), "no server and no shelf folder: still the server's (offline)");
        std::fs::create_dir_all(t.path().join("fangames")).unwrap();
        assert!(!c.server_mode(), "the shelf folder is there: use it");
        assert!(c.shelf_online());
        assert!(c.shelf_via().contains("isn't answering"), "{}", c.shelf_via());
        crate::remote::forget();
    }
    #[test]
    fn old_emulator_settings_use_the_known_emulators() {
        let mut c: Config = toml::from_str(
            r#"
[[emulators]]
system = "wii"
uses = ""
command = ["dolphin-emu", "-b", "-e", "{rom}"]
[[emulators]]
system = "Switch"
uses = ""
command = ["ryujinx", "{rom}"]
[[emulators]]
system = "wiiu"
uses = ""
command = ["/opt/my-cemu", "-g", "{rom}"]
"#,
        )
        .unwrap();
        c.known_emulators();
        let uses: Vec<&str> = c.emulators.iter().map(|e| e.uses.as_str()).collect();
        assert_eq!(uses, ["dolphin", "ryujinx", ""], "a command of one's own stays");
    }

    #[test]
    fn defaults_round_trip() {
        let c = Config::default();
        let s = toml::to_string_pretty(&c).unwrap();
        assert_eq!(toml::from_str::<Config>(&s).unwrap(), c);
        // a partial file still loads
        let c2: Config = toml::from_str("shelf = \"/data\"").unwrap();
        assert_eq!(c2.shelf, "/data");
        assert_eq!(c2.emulators.len(), 3);
    }
}

// ---------------------------------------------------------------- secrets

/// API keys live in `~/.config/steam-fan/secrets.env`, one `NAME=value` per line,
/// readable only by you. An environment variable with the same name wins, so a
/// key can also come from your shell or a systemd unit instead of a file.
///
/// Names: `STEAMGRIDDB_API_KEY`, `STEAM_API_KEY`, `STEAM_ID`.
pub mod secrets {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    pub const STEAMGRIDDB: &str = "STEAMGRIDDB_API_KEY";
    pub const STEAM_API: &str = "STEAM_API_KEY";
    pub const STEAM_ID: &str = "STEAM_ID";

    pub fn path() -> PathBuf {
        super::Config::path().with_file_name("secrets.env")
    }

    fn read_file() -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for line in std::fs::read_to_string(path()).unwrap_or_default().lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line.strip_prefix("export ").unwrap_or(line);
            if let Some((k, v)) = line.split_once('=') {
                let v = v.trim().trim_matches('"').trim_matches('\'');
                out.insert(k.trim().to_string(), v.to_string());
            }
        }
        out
    }

    /// The value from the environment, else from the file, else empty.
    pub fn get(name: &str) -> String {
        std::env::var(name).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| read_file().remove(name).unwrap_or_default())
    }

    /// Where a key currently comes from, for the settings page.
    pub fn source(name: &str) -> &'static str {
        if std::env::var(name).map_or(false, |v| !v.is_empty()) {
            "environment"
        } else if read_file().contains_key(name) {
            "secrets.env"
        } else {
            "not set"
        }
    }

    /// Store a key in the file (empty value removes it). The file is made readable only by you.
    pub fn set(name: &str, value: &str) -> anyhow::Result<()> {
        let mut all = read_file();
        if value.trim().is_empty() {
            all.remove(name);
        } else {
            all.insert(name.to_string(), value.trim().to_string());
        }
        let p = path();
        std::fs::create_dir_all(p.parent().unwrap())?;
        let mut text = String::from("# Steam-Fan API keys. Keep this file private.\n");
        for (k, v) in &all {
            text.push_str(&format!("{k}={v}\n"));
        }
        let tmp = p.with_extension("env.tmp");
        std::fs::write(&tmp, text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(tmp, p)?;
        Ok(())
    }

    /// `abcd…wxyz`, for showing that a key is set without showing it.
    pub fn masked(name: &str) -> String {
        let v = get(name);
        if v.len() <= 8 {
            return if v.is_empty() { String::new() } else { "••••".into() };
        }
        format!("{}…{}", &v[..4], &v[v.len() - 4..])
    }
}

impl Config {
    /// Steam Web API key: secrets file / environment first, then the old settings field.
    pub fn steam_api_key(&self) -> String {
        let s = secrets::get(secrets::STEAM_API);
        if s.is_empty() { self.steam_api_key.clone() } else { s }
    }
    pub fn steam_id(&self) -> String {
        let s = secrets::get(secrets::STEAM_ID);
        if s.is_empty() { self.steam_id.clone() } else { s }
    }
}
