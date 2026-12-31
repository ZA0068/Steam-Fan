//! Talking to the Steam app on this PC through its files.
//!
//! Steam has no official way for other programs to add games while it runs,
//! so the library (`shortcuts.vdf`) and Proton choices (`config.vdf`) are edited
//! while Steam is closed. The app checks that first.

use crate::config::Config;
use crate::vdf::{self, BMap, BValue, TBlock, TValue};
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- manifests

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Manifest {
    pub appid: u32,
    pub name: String,
    pub installdir: String,
    pub buildid: String,
    pub size: u64,
}

pub fn read_manifest(path: &Path) -> Option<Manifest> {
    let t = vdf::text_load(&fs::read_to_string(path).ok()?).ok()?;
    let a = t.block("AppState")?;
    Some(Manifest {
        appid: a.str("appid")?.parse().ok()?,
        name: a.str("name").unwrap_or("").to_string(),
        installdir: a.str("installdir").unwrap_or("").to_string(),
        buildid: a.str("buildid").unwrap_or("").to_string(),
        size: a.str("SizeOnDisk").and_then(|s| s.parse().ok()).unwrap_or(0),
    })
}

// ---------------------------------------------------------------- the Steam app

/// Is the Steam app running?
pub fn running() -> bool {
    // tests work on a made-up Steam folder: a real Steam on the same PC has nothing to do with it
    if cfg!(test) {
        return false;
    }
    crate::platform::steam_running()
}

/// Steam library folders (each has a `steamapps/` folder).
pub fn libraries(steam_root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let lf = steam_root.join("steamapps/libraryfolders.vdf");
    if let Some(t) = fs::read_to_string(lf).ok().and_then(|s| vdf::text_load(&s).ok()) {
        if let Some(b) = t.block("libraryfolders") {
            for (_, v) in &b.0 {
                if let TValue::Block(f) = v {
                    if let Some(p) = f.str("path") {
                        out.push(PathBuf::from(p));
                    }
                }
            }
        }
    }
    if out.is_empty() {
        out.push(steam_root.to_path_buf());
    }
    out.dedup();
    out
}

/// The installed copy of a Steam game, if any: (library, manifest).
pub fn installed(steam_root: &Path, appid: u32) -> Option<(PathBuf, Manifest)> {
    libraries(steam_root).into_iter().find_map(|lib| {
        let m = read_manifest(&lib.join(format!("steamapps/appmanifest_{appid}.acf")))?;
        Some((lib, m))
    })
}

/// Is Steam installed in this folder?
pub fn found(steam_root: &Path) -> bool {
    ["steam.exe", "steamapps", "userdata", "config"].iter().any(|p| steam_root.join(p).exists())
}

/// A Steam account that signed in on this PC.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Account {
    /// The 64-bit Steam id, as Steam's own pages give it.
    pub id: u64,
    pub name: String,
}

/// 64-bit ids are this plus the account's number, which its folder in `userdata` is called.
const FIRST_ID: u64 = 76_561_197_960_265_728;

/// The account that signed in to Steam last on this PC: every PC has its own.
pub fn account(steam_root: &Path) -> Option<Account> {
    let t = vdf::text_load(&fs::read_to_string(steam_root.join("config/loginusers.vdf")).ok()?).ok()?;
    let users = t.block("users")?.0.iter().filter_map(|(id, v)| match v {
        TValue::Block(b) => Some((id.parse::<u64>().ok().filter(|i| *i > FIRST_ID)?, b)),
        _ => None,
    });
    let (id, b) = users.max_by_key(|(_, b)| (b.str("MostRecent") == Some("1"), b.str("timestamp").and_then(|t| t.parse::<u64>().ok())))?;
    let name = b.str("PersonaName").filter(|n| !n.is_empty()).or_else(|| b.str("AccountName")).unwrap_or("").to_string();
    Some(Account { id, name })
}

/// The config folder of the Steam user who logged in last.
pub fn user_config_dir(steam_root: &Path) -> Result<PathBuf> {
    let ud = steam_root.join("userdata");
    if !found(steam_root) {
        bail!(
            "Steam wasn't found on this PC (looked in {}). Install Steam and sign in with your own account; if it's \
             installed somewhere else, put its folder into Settings > This PC > Steam folder",
            steam_root.display()
        );
    }
    // several accounts on this PC: the one that uses Steam now
    if let Some(dir) = account(steam_root).map(|a| ud.join((a.id - FIRST_ID).to_string())).filter(|d| d.is_dir()) {
        let p = dir.join("config");
        fs::create_dir_all(&p)?;
        return Ok(p);
    }
    let best = fs::read_dir(&ud)
        .context(NOBODY)?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.chars().all(|c| c.is_ascii_digit()) && n != "0"
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .context(NOBODY)?;
    let p = best.path().join("config");
    fs::create_dir_all(&p)?;
    Ok(p)
}

const NOBODY: &str = "nobody has signed in to Steam on this PC yet: open Steam, sign in with your own account, then try again";

/// Steam's id for a non-Steam shortcut.
pub fn shortcut_appid(exe: &str, name: &str) -> u32 {
    crc32fast::hash(format!("{exe}{name}").as_bytes()) | 0x8000_0000
}

/// `steam://rungameid/<id>` starts a shortcut in a running Steam.
pub fn run_url(appid: u32) -> String {
    format!("steam://rungameid/{}", ((appid as u64) << 32) | 0x0200_0000)
}

// ---------------------------------------------------------------- shortcuts

/// A library entry Steam-Fan wants to exist.
#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    /// The game id, written into the launch options so the entry can be found again.
    pub id: String,
    pub name: String,
    pub exe: String,
    pub start_dir: String,
    pub launch_options: String,
    pub tag: String,
    pub icon: String,
    /// Run through Proton.
    pub proton: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct SyncReport {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub removed: Vec<String>,
    pub proton: String,
}

impl SyncReport {
    pub fn summary(&self) -> String {
        format!("{} added, {} updated, {} removed", self.added.len(), self.updated.len(), self.removed.len())
    }
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.updated.is_empty() && self.removed.is_empty()
    }
}

/// Find the game id in an entry's launch options, also for entries made by the old scripts.
pub fn id_from_launch(opts: &str) -> Option<String> {
    if opts.contains(" launch ") || opts.starts_with("launch ") {
        // "<steam-fan>" launch "<kind>:<path>" ..., or launch "<kind>:<path>"
        if let Some(id) = first_quoted_after(&format!(" {opts}"), " launch") {
            if id.split_once(':').and_then(|(k, _)| crate::Kind::from_prefix(k)).is_some_and(|k| k != crate::Kind::Steam) {
                return Some(id);
            }
        }
    }
    if opts.contains("fan-fetch") {
        // made by the old fan-sync script: "fan-fetch" "<rel>" %command%
        return first_quoted_after(opts, "fan-fetch\"")
            .or_else(|| first_quoted_after(opts, "fan-fetch"))
            .map(|r| format!("fan:{r}"));
    }
    None
}

/// The text of the first `"..."` after `marker`, with `\"` unescaped.
fn first_quoted_after(opts: &str, marker: &str) -> Option<String> {
    let i = opts.find(marker)? + marker.len();
    let start = opts[i..].find('"')? + i + 1;
    let mut out = String::new();
    let mut chars = opts[start..].chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(chars.next()?),
            '"' => return Some(out),
            c => out.push(c),
        }
    }
    None
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
}

/// Launch options that send Play through Steam-Fan. `wraps_command`: the entry's program is the
/// game, and Steam-Fan starts it (`%command%`). Otherwise the entry's program is Steam-Fan
/// itself, and Steam puts these after it: only the arguments (with Steam-Fan's path again, Steam
/// ran `steam-fan "steam-fan" launch …`, which did nothing).
pub fn launch_options(bin: &Path, id: &str, wraps_command: bool) -> String {
    if wraps_command {
        format!("{} launch {} %command%", quote(&bin.to_string_lossy()), quote(id))
    } else {
        format!("launch {}", quote(id))
    }
}

fn backup(path: &Path, stamp: &str) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let orig = PathBuf::from(format!("{}.bak-original", path.display()));
    if !orig.exists() {
        fs::copy(path, &orig)?;
    }
    let mut dest = PathBuf::from(format!("{}.bak-{stamp}", path.display()));
    let mut n = 2;
    while dest.exists() {
        dest = PathBuf::from(format!("{}.bak-{stamp}-{n}", path.display()));
        n += 1;
    }
    fs::copy(path, dest)?;
    Ok(())
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    fs::write(&tmp, data)?;
    fs::rename(tmp, path)?;
    Ok(())
}

/// Bring Steam's library in line with `wanted`.
///
/// Only entries Steam-Fan made (or the old scripts made) are changed. With
/// `prune`, those whose game is no longer wanted are removed; pass `false`
/// unless `wanted` is the complete list from a full shelf read.
pub fn sync_shortcuts(cfg: &Config, wanted: &[Wanted], prune: bool, dry_run: bool) -> Result<SyncReport> {
    sync_shortcuts_renamed(cfg, wanted, &std::collections::HashMap::new(), prune, dry_run)
}

/// Like `sync_shortcuts`, but entries for games that were moved or renamed
/// (old id -> new id) are kept and updated, so Steam keeps their play time and artwork.
pub fn sync_shortcuts_renamed(
    cfg: &Config,
    wanted: &[Wanted],
    renames: &std::collections::HashMap<String, String>,
    prune: bool,
    dry_run: bool,
) -> Result<SyncReport> {
    if !dry_run && running() {
        bail!("Steam is running. Quit Steam (Steam > Exit) first, then try again.");
    }
    let root = cfg.steam_root();
    let cfgdir = user_config_dir(&root)?;
    let sc_path = cfgdir.join("shortcuts.vdf");
    let cv_path = root.join("config/config.vdf");

    let mut shortcuts = match fs::read(&sc_path) {
        Ok(b) if !b.is_empty() => vdf::binary_load(&b).context("cannot read shortcuts.vdf")?,
        _ => BMap::default(),
    };
    let mut config = match fs::read_to_string(&cv_path) {
        Ok(s) => vdf::text_load(&s).context("cannot read config.vdf")?,
        Err(_) => TBlock::default(),
    };

    let compat = config.path_mut(&["InstallConfigStore", "Software", "Valve", "Steam", "CompatToolMapping"]);
    let tool = if !cfg.proton.is_empty() {
        cfg.proton.clone()
    } else {
        compat.block("0").and_then(|b| b.str("name")).filter(|s| !s.is_empty()).unwrap_or("proton_experimental").to_string()
    };

    let entries: Vec<BMap> = shortcuts
        .map("shortcuts")
        .map(|m| m.0.iter().filter_map(|(_, v)| if let BValue::Map(e) = v { Some(e.clone()) } else { None }).collect())
        .unwrap_or_default();
    let mut entries = entries;
    let mut report = SyncReport { proton: tool.clone(), ..Default::default() };

    let ours = |e: &BMap| id_from_launch(e.str("LaunchOptions")).map(|id| renames.get(&id).cloned().unwrap_or(id));
    for w in wanted {
        let idx = entries.iter().position(|e| ours(e).as_deref() == Some(w.id.as_str()));
        let fields = [
            ("AppName", w.name.as_str()),
            ("Exe", &quote(&w.exe)),
            ("StartDir", &quote(&w.start_dir)),
            ("LaunchOptions", w.launch_options.as_str()),
        ];
        let e = match idx {
            Some(i) => {
                let e = &mut entries[i];
                let mut changed = false;
                for (k, v) in fields {
                    if e.str(k) != v {
                        e.set(k, BValue::Str(v.to_string()));
                        changed = true;
                    }
                }
                if !w.icon.is_empty() && e.str("icon") != w.icon {
                    e.set("icon", BValue::Str(w.icon.clone()));
                    changed = true;
                }
                if changed {
                    report.updated.push(w.id.clone());
                }
                e
            }
            None => {
                let exe_q = quote(&w.exe);
                let appid = shortcut_appid(&exe_q, &w.name);
                let mut e = BMap::default();
                e.set("appid", BValue::I32(appid as i32));
                for (k, v) in fields {
                    e.set(k, BValue::Str(v.to_string()));
                }
                e.set("icon", BValue::Str(w.icon.clone()));
                e.set("ShortcutPath", BValue::Str(String::new()));
                for k in ["IsHidden", "OpenVR", "Devkit", "DevkitOverrideAppID", "LastPlayTime"] {
                    e.set(k, BValue::I32(0));
                }
                e.set("AllowDesktopConfig", BValue::I32(1));
                e.set("AllowOverlay", BValue::I32(1));
                e.set("DevkitGameID", BValue::Str(String::new()));
                e.set("FlatpakAppID", BValue::Str(String::new()));
                e.map_mut("tags").set("0", BValue::Str(w.tag.clone()));
                entries.push(e);
                report.added.push(w.id.clone());
                entries.last_mut().unwrap()
            }
        };
        let key = (e.i32("appid").unwrap_or(0) as u32).to_string();
        compat.remove(&key);
        if w.proton {
            let b = compat.block_mut(&key);
            b.0 = vec![
                ("name".into(), TValue::Str(tool.clone())),
                ("config".into(), TValue::Str(String::new())),
                ("priority".into(), TValue::Str("250".into())),
            ];
        }
    }

    // the very same game twice: the first (the older entry, with the play time) stays. Only by the
    // id it has itself: versions have entries of their own, which `renames` counts to their game
    let mut seen = std::collections::HashSet::new();
    entries.retain(|e| match id_from_launch(e.str("LaunchOptions")) {
        Some(id) if wanted.iter().any(|w| w.id == id) && !seen.insert(id.clone()) => {
            compat.remove(&(e.i32("appid").unwrap_or(0) as u32).to_string());
            report.removed.push(id);
            false
        }
        _ => true,
    });
    if prune {
        let keep: std::collections::HashSet<&str> = wanted.iter().map(|w| w.id.as_str()).collect();
        entries.retain(|e| match ours(e) {
            Some(id) if !keep.contains(id.as_str()) => {
                compat.remove(&(e.i32("appid").unwrap_or(0) as u32).to_string());
                report.removed.push(id);
                false
            }
            _ => true,
        });
    }

    if dry_run || report.is_empty() {
        return Ok(report);
    }
    let stamp = crate::now_stamp();
    backup(&sc_path, &stamp)?;
    backup(&cv_path, &stamp)?;
    let list = shortcuts.map_mut("shortcuts");
    list.0 = entries.into_iter().enumerate().map(|(i, e)| (i.to_string(), BValue::Map(e))).collect();
    write_atomic(&sc_path, &vdf::binary_dump(&shortcuts))?;
    write_atomic(&cv_path, vdf::text_dump(&config).as_bytes())?;
    Ok(report)
}

/// Steam's non-Steam games on this PC.
fn entries(cfg: &Config) -> Vec<BMap> {
    let read = || {
        let b = fs::read(user_config_dir(&cfg.steam_root()).ok()?.join("shortcuts.vdf")).ok()?;
        let sc = vdf::binary_load(&b).ok()?;
        Some(sc.map("shortcuts")?.0.iter().filter_map(|(_, v)| if let BValue::Map(e) = v { Some(e.clone()) } else { None }).collect())
    };
    read().unwrap_or_default()
}

/// The shortcut ids Steam-Fan made, by game id (to start a game from the app).
pub fn shortcut_ids(cfg: &Config) -> std::collections::HashMap<String, u32> {
    entries(cfg).iter().filter_map(|e| Some((id_from_launch(e.str("LaunchOptions"))?, e.i32("appid").unwrap_or(0) as u32))).collect()
}

/// Can Windows start this entry? It starts nothing whose "Start in" folder isn't there (up to
/// 0.6.0 that was the game's folder, which only comes with the first Play), or whose program is
/// gone (Steam-Fan was installed somewhere else since). Updating Steam's library puts it right.
pub fn can_start(cfg: &Config, appid: u32) -> bool {
    let there = |e: &BMap, k: &str| Path::new(e.str(k).trim_matches('"')).exists();
    entries(cfg).iter().filter(|e| e.i32("appid").unwrap_or(0) as u32 == appid).all(|e| there(e, "StartDir") && there(e, "Exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_from_launch_options() {
        let bin = Path::new("/home/zain/.local/bin/steam-fan");
        let o = launch_options(bin, "fan:Super Mario Bros/Super \"63\"", true);
        assert_eq!(id_from_launch(&o).unwrap(), "fan:Super Mario Bros/Super \"63\"");
        let old = r#""/home/zain/.local/bin/fan-fetch" "Super Mario Bros/Super Mario 63" %command%"#;
        assert_eq!(id_from_launch(old).unwrap(), "fan:Super Mario Bros/Super Mario 63");
        assert_eq!(id_from_launch("-novid"), None);
        // the program is Steam-Fan itself (emulator games): the arguments only
        let o = launch_options(bin, "rom:Switch/Super Mario 3D World + Bowsers Fury", false);
        assert_eq!(o, r#"launch "rom:Switch/Super Mario 3D World + Bowsers Fury""#);
        assert_eq!(id_from_launch(&o).unwrap(), "rom:Switch/Super Mario 3D World + Bowsers Fury");
        // made before: still recognized (and rewritten by the next sync)
        let before = r#""/home/zain/.local/bin/steam-fan" launch "rom:wii/ssbb.iso""#;
        assert_eq!(id_from_launch(before).unwrap(), "rom:wii/ssbb.iso");
    }

    /// Every kind of game is known again at the next update: updated, not added once more. One
    /// that's in there twice stays once, the older entry.
    #[test]
    fn a_game_is_in_steam_once() {
        let t = tempfile::tempdir().unwrap();
        let cfg = Config { steam_root: t.path().to_string_lossy().into(), ..Default::default() };
        let dir = t.path().join("userdata/1/config");
        fs::create_dir_all(&dir).unwrap();
        let bin = Path::new("/bin/steam-fan");
        let ids = ["fan:Sonic/World", "nonsteam:Demos/Rog", "recomp:Mario/3D World", "rom:wii/ssbb.iso"];
        let want: Vec<Wanted> = ids
            .iter()
            .map(|id| Wanted {
                id: id.to_string(),
                name: id.to_string(),
                exe: "/x".into(),
                start_dir: "/".into(),
                launch_options: launch_options(bin, id, !id.starts_with("rom:")),
                tag: String::new(),
                icon: String::new(),
                proton: false,
            })
            .collect();
        let mut list = BMap::default();
        for (n, w) in want.iter().chain([&want[2]]).enumerate() {
            let mut e = BMap::default();
            e.set("appid", BValue::I32(n as i32 + 1));
            for (k, v) in [("AppName", w.name.clone()), ("Exe", quote(&w.exe)), ("StartDir", quote(&w.start_dir)), ("LaunchOptions", w.launch_options.clone())] {
                e.set(k, BValue::Str(v));
            }
            list.set(&n.to_string(), BValue::Map(e));
        }
        let mut all = BMap::default();
        *all.map_mut("shortcuts") = list;
        fs::write(dir.join("shortcuts.vdf"), vdf::binary_dump(&all)).unwrap();
        // (a dry run: the same work, without the question whether Steam is closed)
        let r = sync_shortcuts(&cfg, &want, true, true).unwrap();
        assert_eq!((r.added.len(), r.updated.len(), r.removed), (0, 0, vec![ids[2].to_string()]));
        // to start it from the window, its pictures: found too
        assert_eq!(shortcut_ids(&cfg).len(), 4);
        // versions with entries of their own (they count to their game, `renames`) all stay
        let mut list = all.map("shortcuts").unwrap().clone();
        let mut renames = std::collections::HashMap::new();
        for (n, v) in ["fan:Sonic/World/v1", "fan:Sonic/World/v2"].iter().enumerate() {
            let mut e = BMap::default();
            e.set("appid", BValue::I32(n as i32 + 10));
            e.set("LaunchOptions", BValue::Str(launch_options(bin, v, true)));
            list.set(&format!("{}", n + 5), BValue::Map(e));
            renames.insert(v.to_string(), ids[0].to_string());
        }
        *all.map_mut("shortcuts") = list;
        fs::write(dir.join("shortcuts.vdf"), vdf::binary_dump(&all)).unwrap();
        let r = sync_shortcuts_renamed(&cfg, &want, &renames, true, true).unwrap();
        assert_eq!((r.added.len(), r.updated.len(), r.removed), (0, 0, vec![ids[2].to_string()]));
    }

    /// Every PC has its own Steam: its account is found, and where nobody signed in (or Steam
    /// isn't installed) it says so.
    #[test]
    fn this_pcs_own_steam() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Steam");
        let no = || format!("{:#}", user_config_dir(&root).unwrap_err());
        assert!(!found(&root) && no().contains("wasn't found"), "{}", no());
        fs::create_dir_all(root.join("config")).unwrap();
        assert!(found(&root) && no().contains("nobody has signed in"), "{}", no());
        fs::create_dir_all(root.join("userdata/0")).unwrap();
        assert!(no().contains("nobody has signed in"));
        assert_eq!(account(&root), None);

        // two accounts share the PC: the one signed in now, whichever folder was written last
        fs::create_dir_all(root.join("userdata/11")).unwrap();
        fs::create_dir_all(root.join("userdata/22")).unwrap();
        let users = |recent: [&str; 2]| {
            let one = |n: u64, name: &str, r: &str, at: u32| format!("\"{}\"\n{{\n\"AccountName\" \"x\"\n\"PersonaName\" \"{name}\"\n{r}\n\"timestamp\" \"{at}\"\n}}\n", FIRST_ID + n);
            fs::write(root.join("config/loginusers.vdf"), format!("\"users\"\n{{\n{}{}}}\n", one(11, "Anna", recent[0], 200), one(22, "Bo", recent[1], 100))).unwrap();
        };
        users(["\"MostRecent\" \"0\"", "\"MostRecent\" \"1\""]);
        assert_eq!(account(&root).unwrap(), Account { id: FIRST_ID + 22, name: "Bo".into() });
        assert_eq!(user_config_dir(&root).unwrap(), root.join("userdata/22/config"));
        // Steam doesn't always say which: the later one
        users(["", ""]);
        assert_eq!(account(&root).unwrap().name, "Anna");
        assert_eq!(user_config_dir(&root).unwrap(), root.join("userdata/11/config"));
    }

    /// An entry whose folder or program isn't there needs Steam's library updated first.
    #[test]
    fn entries_windows_refuses() {
        let t = tempfile::tempdir().unwrap();
        let s = |p: &str| t.path().join(p).to_string_lossy().into_owned();
        let cfg = Config { steam_root: s("steam"), ..Default::default() };
        fs::create_dir_all(t.path().join("steam/userdata/1/config")).unwrap();
        fs::write(t.path().join("steam-fan.exe"), "").unwrap();
        let put = |exe: &str, dir: &str| {
            let mut e = BMap::default();
            e.set("appid", BValue::I32(5));
            for (k, v) in [("Exe", quote(&s(exe))), ("StartDir", quote(&s(dir))), ("LaunchOptions", "launch \"fan:a\"".into())] {
                e.set(k, BValue::Str(v));
            }
            let mut all = BMap::default();
            all.map_mut("shortcuts").set("0", BValue::Map(e));
            fs::write(t.path().join("steam/userdata/1/config/shortcuts.vdf"), vdf::binary_dump(&all)).unwrap();
        };
        put("steam-fan.exe", "games/not here yet");
        assert_eq!(shortcut_ids(&cfg)["fan:a"], 5);
        assert!(!can_start(&cfg, 5));
        put("old/steam-fan.exe", "steam");
        assert!(!can_start(&cfg, 5));
        put("steam-fan.exe", "steam");
        assert!(can_start(&cfg, 5));
    }

    #[test]
    fn appid_matches_python() {
        // value from the old fan-sync (crc32 of exe+name | 0x80000000)
        let exe = "\"/x/a.exe\"";
        assert_eq!(shortcut_appid(exe, "A"), crc32fast::hash(b"\"/x/a.exe\"A") | 0x8000_0000);
        assert_eq!(run_url(0x8000_0001), format!("steam://rungameid/{}", (0x8000_0001u64 << 32) | 0x0200_0000));
    }
}
