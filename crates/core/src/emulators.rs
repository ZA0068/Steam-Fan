//! Emulators kept on the shelf like games, set up to keep everything in their own folder
//! (portable), with their saves, save states and settings (controller layouts too) synced.
//!
//! On the shelf:
//!   `emulators/<id>/<os>/`        the emulator itself, one folder per system (linux, windows, macos)
//!   `emulators/<id>/data-<os>/`   its saves, save states and settings, the newest file wins
//! On this PC: `<emulator games folder>/Emulators/<id>/`, copied from the shelf when needed.
//!
//! Before an emulator game starts: the emulator comes from the shelf (only what changed), then
//! its newer data. After it closes: its newer data goes back. An emulator not on the shelf but
//! installed on this PC (a package) is used as it is, with its data kept in the same place.

use crate::config::{expand, Config};
use crate::transfer::{self, Cancel, Progress};
use anyhow::{bail, Context, Result};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// How an emulator is told to keep its things in its own folder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Portable {
    /// An AppImage: a folder `<file>.home` beside it becomes its home folder.
    AppImageHome,
    /// A file beside the program switches it to its own folder; `data` lists what it keeps there.
    File(&'static str),
    /// A folder beside the program holds everything.
    Dir(&'static str),
    /// It already keeps everything beside its program (`data` lists what).
    Already,
}

/// One download of an emulator for one system.
#[derive(Debug, Clone)]
pub struct Build {
    pub os: &'static str,
    /// where its releases are: GitHub `owner/repo`, or a Forgejo/Gitea site `host/owner/repo`
    /// (empty: from its web page by hand)
    pub repo: &'static str,
    /// words the file name has to have (lower case), and ones it mustn't
    pub want: &'static [&'static str],
    pub avoid: &'static [&'static str],
    /// the program inside, first match (`*.AppImage` matches any AppImage)
    pub program: &'static [&'static str],
    pub portable: Portable,
    /// with `File`/`Already`: the files and folders beside the program that are its data
    pub data: &'static [&'static str],
    /// a second line of test builds, newer and less tested: (its name, where its releases are)
    pub preview: Option<(&'static str, &'static str)>,
}

#[derive(Debug, Clone)]
pub struct Def {
    pub id: &'static str,
    pub name: &'static str,
    /// `roms/<system>` folders it plays when you pick it
    pub systems: &'static [&'static str],
    pub extensions: &'static [&'static str],
    /// where to get it by hand
    pub page: &'static str,
    pub builds: &'static [Build],
    /// commands it has when installed as a package on Linux
    pub installed: &'static [&'static str],
    /// for an installed one: how to point it at its data folder (`{data}`), if it can be
    pub data_arg: &'static [&'static str],
    /// what to start a game with (`{rom}`: the game file)
    pub args: &'static [&'static str],
}

const NOARCH: &[&str] = &["arm", "aarch64", "debug", "symbols", "pdb", ".zsync", ".sig", ".sha256", "source"];
/// The same, and builds for processors from before 2008 (slower on everything newer).
const NOARCH_OLD_CPU: &[&str] = &["arm", "aarch64", "debug", "symbols", "pdb", ".zsync", ".sig", ".sha256", "source", "sse2"];

pub const CATALOG: &[Def] = &[
    Def {
        id: "dolphin",
        name: "Dolphin",
        systems: &["wii", "gc", "gamecube", "ngc"],
        extensions: &["iso", "wbfs", "rvz", "gcz", "ciso", "wad", "dol", "elf"],
        page: "https://dolphin-emu.org/download/",
        builds: &[
            // Dolphin itself has no Linux download: an AppImage of each release, made by others
            Build { os: "linux", repo: "pkgforge-dev/Dolphin-emu-AppImage", want: &["appimage"], avoid: NOARCH, program: &["*.AppImage"], portable: Portable::AppImageHome, data: &[], preview: None },
            Build { os: "windows", repo: "", want: &[], avoid: &[], program: &["Dolphin.exe"], portable: Portable::File("portable.txt"), data: &["User"], preview: None },
        ],
        installed: &["dolphin-emu"],
        data_arg: &["-u", "{data}"],
        args: &["-b", "-e", "{rom}"],
    },
    Def {
        id: "cemu",
        name: "Cemu",
        systems: &["wiiu"],
        extensions: &["rpx", "wud", "wux", "wua"],
        page: "https://cemu.info/",
        builds: &[
            Build { os: "linux", repo: "cemu-project/Cemu", want: &["appimage"], avoid: NOARCH, program: &["*.AppImage"], portable: Portable::AppImageHome, data: &[], preview: None },
            Build { os: "windows", repo: "cemu-project/Cemu", want: &["windows", ".zip"], avoid: NOARCH, program: &["Cemu.exe"], portable: Portable::Dir("portable"), data: &[], preview: None },
        ],
        installed: &["cemu", "Cemu"],
        data_arg: &[],
        args: &["-f", "-g", "{rom}"],
    },
    Def {
        id: "ryujinx",
        name: "Ryujinx",
        systems: &["switch", "nsw"],
        extensions: &["nsp", "xci", "nca", "nro"],
        page: "https://ryujinx.app/",
        // released on its own site; "canary": a test build of nearly every change
        builds: &[
            Build {
                os: "linux",
                repo: "git.ryujinx.app/projects/Ryubing",
                want: &["appimage"],
                avoid: NOARCH,
                program: &["Ryujinx", "Ryujinx.sh", "*.AppImage"],
                portable: Portable::Dir("portable"),
                data: &[],
                preview: Some(("canary", "git.ryujinx.app/ryubing/canary")),
            },
            Build {
                os: "windows",
                repo: "git.ryujinx.app/projects/Ryubing",
                want: &["win_x64", ".zip"],
                avoid: NOARCH,
                program: &["Ryujinx.exe"],
                portable: Portable::Dir("portable"),
                data: &[],
                preview: Some(("canary", "git.ryujinx.app/ryubing/canary")),
            },
        ],
        installed: &["ryujinx", "Ryujinx"],
        data_arg: &["-r", "{data}"],
        args: &["--fullscreen", "{rom}"],
    },
    Def {
        id: "pcsx2",
        name: "PCSX2",
        systems: &["ps2"],
        extensions: &["iso", "chd", "cso", "gz", "bin", "elf"],
        page: "https://pcsx2.net/downloads",
        builds: &[
            Build { os: "linux", repo: "PCSX2/pcsx2", want: &["appimage"], avoid: NOARCH, program: &["*.AppImage"], portable: Portable::AppImageHome, data: &[], preview: None },
            Build {
                os: "windows",
                repo: "PCSX2/pcsx2",
                want: &["windows", ".7z"],
                avoid: NOARCH,
                program: &["pcsx2-qt.exe"],
                portable: Portable::File("portable.ini"),
                data: &["bios", "memcards", "sstates", "inis", "gamesettings", "inputprofiles", "covers", "cheats", "patches"],
                preview: None,
            },
        ],
        installed: &["pcsx2-qt", "pcsx2"],
        data_arg: &[],
        args: &["-fullscreen", "-batch", "--", "{rom}"],
    },
    Def {
        id: "duckstation",
        name: "DuckStation",
        systems: &["ps1", "psx", "playstation"],
        extensions: &["cue", "chd", "m3u", "pbp", "iso", "bin", "ecm", "mds"],
        page: "https://www.duckstation.org/",
        builds: &[
            Build { os: "linux", repo: "stenzek/duckstation", want: &["appimage"], avoid: NOARCH_OLD_CPU, program: &["*.AppImage"], portable: Portable::AppImageHome, data: &[], preview: None },
            Build {
                os: "windows",
                repo: "stenzek/duckstation",
                want: &["windows", "x64", ".zip"],
                avoid: NOARCH_OLD_CPU,
                program: &["duckstation-qt-x64-ReleaseLTCG.exe", "duckstation-qt*.exe"],
                portable: Portable::File("portable.txt"),
                data: &["bios", "memcards", "savestates", "settings.ini", "gamesettings", "inputprofiles", "covers", "cheats"],
                preview: None,
            },
        ],
        installed: &["duckstation-qt", "duckstation"],
        data_arg: &[],
        args: &["-batch", "-fullscreen", "--", "{rom}"],
    },
    Def {
        id: "ppsspp",
        name: "PPSSPP",
        systems: &["psp"],
        extensions: &["iso", "cso", "pbp", "chd", "elf"],
        page: "https://www.ppsspp.org/download/",
        builds: &[
            // its own AppImage since 1.20 (anylinux: runs on any distribution)
            Build { os: "linux", repo: "hrydgard/ppsspp", want: &["appimage"], avoid: NOARCH, program: &["*.AppImage"], portable: Portable::AppImageHome, data: &[], preview: None },
            Build {
                os: "windows",
                repo: "hrydgard/ppsspp",
                want: &["windows-x64", ".zip"],
                avoid: NOARCH,
                program: &["PPSSPPWindows64.exe"],
                portable: Portable::Already,
                data: &["memstick"],
                preview: None,
            },
        ],
        installed: &["PPSSPPSDL", "ppsspp", "PPSSPPQt"],
        data_arg: &[],
        args: &["--fullscreen", "{rom}"],
    },
    Def {
        id: "rpcs3",
        name: "RPCS3",
        systems: &["ps3"],
        extensions: &["bin", "iso", "self", "elf"],
        page: "https://rpcs3.net/download",
        builds: &[
            Build { os: "linux", repo: "RPCS3/rpcs3-binaries-linux", want: &["appimage"], avoid: NOARCH, program: &["*.AppImage"], portable: Portable::AppImageHome, data: &[], preview: None },
            Build {
                os: "windows",
                repo: "RPCS3/rpcs3-binaries-win",
                want: &["win64", ".7z"],
                avoid: NOARCH,
                program: &["rpcs3.exe"],
                portable: Portable::Already,
                data: &["dev_hdd0/home", "config", "input_configs"],
                preview: None,
            },
        ],
        installed: &["rpcs3"],
        data_arg: &[],
        args: &["--no-gui", "{rom}"],
    },
    Def {
        id: "mgba",
        name: "mGBA",
        systems: &["gba", "gb", "gbc"],
        extensions: &["gba", "gb", "gbc", "sgb", "zip"],
        page: "https://mgba.io/downloads.html",
        builds: &[
            Build { os: "linux", repo: "mgba-emu/mgba", want: &["appimage"], avoid: NOARCH, program: &["*.AppImage"], portable: Portable::AppImageHome, data: &[], preview: None },
            Build {
                os: "windows",
                repo: "mgba-emu/mgba",
                want: &["win64", ".7z"],
                avoid: &["installer", "debug", "arm"],
                program: &["mGBA.exe"],
                portable: Portable::File("portable.ini"),
                data: &["config.ini", "qt.ini", "nointro.dat", "cheats", "states"],
                preview: None,
            },
        ],
        installed: &["mgba-qt", "mgba"],
        data_arg: &[],
        args: &["-f", "{rom}"],
    },
    Def {
        id: "melonds",
        name: "melonDS",
        systems: &["nds", "ds"],
        extensions: &["nds", "dsi", "srl"],
        page: "https://melonds.kuribo64.net/downloads.php",
        builds: &[
            Build { os: "linux", repo: "melonDS-emu/melonDS", want: &["appimage"], avoid: NOARCH, program: &["*.AppImage"], portable: Portable::AppImageHome, data: &[], preview: None },
            Build {
                os: "windows",
                repo: "melonDS-emu/melonDS",
                want: &["windows", ".zip"],
                avoid: NOARCH,
                program: &["melonDS.exe"],
                portable: Portable::Already,
                data: &["melonDS.toml", "melonDS.ini"],
                preview: None,
            },
        ],
        installed: &["melonDS", "melonds"],
        data_arg: &[],
        args: &["-f", "{rom}"],
    },
    Def {
        id: "azahar",
        name: "Azahar",
        systems: &["3ds", "n3ds"],
        extensions: &["3ds", "cci", "cxi", "cia", "3dsx", "app"],
        page: "https://azahar-emu.org/",
        builds: &[
            Build { os: "linux", repo: "azahar-emu/azahar", want: &["appimage"], avoid: NOARCH, program: &["*.AppImage"], portable: Portable::AppImageHome, data: &[], preview: None },
            Build { os: "windows", repo: "azahar-emu/azahar", want: &["windows"], avoid: &["installer", "setup", "arm", "debug", "pdb"], program: &["azahar.exe", "azahar-qt.exe"], portable: Portable::Dir("user"), data: &[], preview: None },
        ],
        installed: &["azahar", "azahar-qt"],
        data_arg: &[],
        args: &["{rom}"],
    },
];

pub fn def(id: &str) -> Option<&'static Def> {
    CATALOG.iter().find(|d| d.id.eq_ignore_ascii_case(id))
}

/// The catalog's emulator for a system folder (`wiiu` → Cemu).
pub fn for_system(system: &str) -> Option<&'static Def> {
    CATALOG.iter().find(|d| d.systems.iter().any(|s| s.eq_ignore_ascii_case(system)))
}

/// This PC's system, as the shelf names it.
pub fn this_os() -> &'static str {
    if crate::platform::WINDOWS {
        "windows"
    } else if crate::platform::MACOS {
        "macos"
    } else {
        "linux"
    }
}

impl Def {
    pub fn build(&self, os: &str) -> Option<&'static Build> {
        let builds: &'static [Build] = self.builds;
        builds.iter().find(|b| b.os == os)
    }
}

/// The emulator's folder for one system on the shelf.
pub fn shelf_dir(cfg: &Config, id: &str, os: &str) -> PathBuf {
    cfg.shelf().join("emulators").join(id).join(os)
}

/// Its data on the shelf.
pub fn shelf_data(cfg: &Config, id: &str, os: &str) -> PathBuf {
    cfg.shelf().join("emulators").join(id).join(format!("data-{os}"))
}

/// The emulator on this PC.
pub fn local_dir(cfg: &Config, id: &str) -> PathBuf {
    expand(&cfg.rom_local).join("Emulators").join(id)
}

/// The id the server knows an emulator's files and data by.
pub fn remote_id(id: &str, os: &str) -> String {
    format!("emu:{id}:{os}")
}

/// Parse a server id back: (emulator, system, data?).
pub fn parse_remote_id(s: &str) -> Option<(&str, &str)> {
    let rest = s.strip_prefix("emu:")?;
    let (id, os) = rest.split_once(':')?;
    if def(id).is_none() || !["linux", "windows", "macos"].contains(&os) {
        return None;
    }
    Some((id, os))
}

/// Not worth syncing: caches (shaders!), logs, crash dumps. Nor Dolphin's virtual SD card, one file
/// of 128 MB or more that it makes itself and writes to when a Wii game starts: too big to be sent
/// after each play, and saves aren't on it. (What's in `WiiSDSync`, the folder for it, goes along.)
pub fn not_data(rel: &Path) -> bool {
    rel.components().any(|c| {
        let s = c.as_os_str().to_string_lossy().to_lowercase();
        s.contains("cache") || s.contains("shader") || s == "logs" || s == "log" || s.ends_with(".log") || s.contains("crash") || s == "dumps" || s == "wiisd.raw" || s == "sd.raw" || s.ends_with(".steam-fan-part")
    })
}

fn glob_match(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern.eq_ignore_ascii_case(name),
        Some((a, b)) => {
            let (n, a, b) = (name.to_lowercase(), a.to_lowercase(), b.to_lowercase());
            n.len() >= a.len() + b.len() && n.starts_with(&a) && n.ends_with(&b)
        }
    }
}

/// Every copy of the program in an emulator folder on this PC, top level and one folder down
/// (an update with a new file name leaves the old one beside it until it's cleared away).
fn programs_in(dir: &Path, b: &Build) -> Vec<PathBuf> {
    let look = |d: &Path| -> Vec<PathBuf> {
        let Ok(rd) = fs::read_dir(d) else { return vec![] };
        rd.flatten().filter(|e| e.path().is_file()).map(|e| e.path()).filter(|p| p.file_name().map_or(false, |n| b.program.iter().any(|g| glob_match(g, &n.to_string_lossy())))).collect()
    };
    let mut v = look(dir);
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            // its data, never a program's folder
            if e.path().is_dir() && !n.starts_with('.') && !n.ends_with(".home") && n != "data" {
                v.extend(look(&e.path()));
            }
        }
    }
    v
}

/// The program in an emulator folder (also one folder down, as some downloads have it).
pub fn find_program(dir: &Path, b: &Build) -> Option<PathBuf> {
    let look = |d: &Path| -> Option<PathBuf> {
        let names: Vec<String> = fs::read_dir(d).ok()?.flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        b.program.iter().find_map(|p| names.iter().find(|n| glob_match(p, n)).map(|n| d.join(n)))
    };
    look(dir).or_else(|| fs::read_dir(dir).ok()?.flatten().filter(|e| e.path().is_dir()).find_map(|e| look(&e.path())))
}

/// How an emulator keeps its things in its own folder. An AppImage can only be told one way: a
/// `<file>.home` folder beside it becomes its home folder (a folder beside the AppImage file
/// isn't beside the program inside it).
fn portable_of(program: &Path, b: &Build) -> Portable {
    if program.extension().map_or(false, |e| e.eq_ignore_ascii_case("appimage")) {
        Portable::AppImageHome
    } else {
        b.portable
    }
}

/// Where a portable emulator keeps its data, next to its program.
fn data_dirs(program: &Path, b: &Build) -> Vec<(PathBuf, String)> {
    let dir = program.parent().unwrap_or(Path::new("."));
    match portable_of(program, b) {
        Portable::AppImageHome => vec![(PathBuf::from(format!("{}.home", program.display())), String::new())],
        Portable::Dir(d) => vec![(dir.join(d), String::new())],
        Portable::File(_) | Portable::Already => b.data.iter().map(|d| (dir.join(d), d.to_string())).collect(),
    }
}

/// Set an emulator up to keep everything in its own folder.
pub fn make_portable(program: &Path, b: &Build) -> Result<()> {
    let dir = program.parent().unwrap_or(Path::new("."));
    match portable_of(program, b) {
        Portable::AppImageHome => {
            fs::create_dir_all(format!("{}.home", program.display()))?;
        }
        Portable::Dir(d) => fs::create_dir_all(dir.join(d))?,
        Portable::File(f) => {
            if !dir.join(f).exists() {
                fs::write(dir.join(f), "")?;
            }
        }
        Portable::Already => {}
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = fs::metadata(program) {
            let mut p = m.permissions();
            p.set_mode(p.mode() | 0o755);
            let _ = fs::set_permissions(program, p);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- versions

/// Lines of test builds a version can be from (`canary 1.4.14`).
const CHANNELS: &[&str] = &["canary", "nightly", "preview"];

/// The version in a download's file name: `Cemu-2.6-x86_64.AppImage` → 2.6,
/// `ryujinx-canary-1.4.14-x64.appimage` → canary 1.4.14, `dolphin-2609b-x64.appimage` → 2609b.
pub fn version_in_name(name: &str) -> Option<String> {
    let low = name.to_lowercase();
    let mut stem = low.as_str();
    for ext in [".appimage", ".tar.gz", ".tar.xz", ".zip", ".7z", ".exe", ".dmg"] {
        if let Some(s) = stem.strip_suffix(ext) {
            stem = s;
            break;
        }
    }
    let tokens: Vec<&str> = stem.split(['-', '_', ' ']).collect();
    let (i, v) = tokens.iter().enumerate().find_map(|(i, t)| {
        let t = t.strip_prefix('v').filter(|r| r.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(t);
        let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
        // 2.6, 1.4.14, 2609b; not the 64 of x86_64
        (digits > 0 && (t.contains('.') || digits >= 3)).then(|| (i, t.to_string()))
    })?;
    // a build number after it: 0.0.18-12817
    let v = match tokens.get(i + 1) {
        Some(n) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => format!("{v}-{n}"),
        _ => v,
    };
    Some(match CHANNELS.iter().find(|c| low.contains(*c)) {
        Some(c) => format!("{c} {v}"),
        None => v,
    })
}

/// A release's tag as a version: `v2.6` → 2.6; `2609b@2026-12-02_1796196889` → 2609b (the same
/// release packed again).
fn clean_tag(tag: &str) -> String {
    let t = tag.split('@').next().unwrap_or(tag).trim();
    t.strip_prefix('v').filter(|r| r.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(t).to_string()
}

/// The line of test builds a version is from (`canary 1.4.14` → canary). None: the releases.
pub fn channel_of(version: &str) -> Option<&'static str> {
    let first = version.split(' ').next()?;
    CHANNELS.iter().copied().find(|c| *c == first)
}

/// Whether `newest` is newer than `have` (versions as Steam-Fan writes them). None: `have`
/// has no version to compare (an emulator added by hand from a file without one in its name).
pub fn is_newer(newest: &str, have: &str) -> Option<bool> {
    let bare = |v: &str| clean_tag(v.rsplit(' ').next().unwrap_or(v));
    let (n, h) = (bare(newest), bare(have));
    let nums = |v: &str| -> Vec<u64> { v.split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).filter_map(|x| x.parse().ok()).collect() };
    let (nn, hn) = (nums(&n), nums(&h));
    if nn.is_empty() || hn.is_empty() {
        return None;
    }
    // 2609b after 2609
    Some(nn > hn || (nn == hn && n > h))
}

/// The version of the emulator in a folder, from its program's file name.
fn version_in_dir(dir: &Path, b: &Build) -> Option<String> {
    find_program(dir, b).and_then(|p| version_in_name(&p.file_name()?.to_string_lossy()))
}

/// The same, from the names of its files (what a server lists).
pub fn version_in_files(d: &Def, os: &str, files: &[String]) -> Option<String> {
    let b = d.build(os)?;
    files.iter().filter_map(|f| f.rsplit('/').next()).find(|n| b.program.iter().any(|g| glob_match(g, n))).and_then(version_in_name)
}

// ---------------------------------------------------------------- on the shelf

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct OnShelf {
    pub id: String,
    pub os: String,
    /// the release it came from (the tag), or "by hand"
    pub version: String,
    pub size: u64,
    /// A guest's own copy, on its PC (it goes before the shelf's).
    #[serde(default)]
    pub mine: bool,
    /// The version the shelf has, for a guest's own copy of it (empty: none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shelfs: String,
}

const VERSION_FILE: &str = ".steam-fan-emulator";
/// The version of an emulator added from a file without one in its name.
pub const BY_HAND: &str = "by hand";

/// Which emulators the shelf has, for which systems.
pub fn on_shelf(cfg: &Config) -> Vec<OnShelf> {
    let mut out = vec![];
    for d in CATALOG {
        for os in ["linux", "windows", "macos"] {
            let dir = shelf_dir(cfg, d.id, os);
            if dir.is_dir() && fs::read_dir(&dir).map_or(false, |mut r| r.next().is_some()) {
                out.push(OnShelf {
                    id: d.id.into(),
                    os: os.into(),
                    version: fs::read_to_string(dir.join(VERSION_FILE))
                        .map(|s| s.trim().to_string())
                        .ok()
                        .filter(|v| !v.is_empty() && v != BY_HAND)
                        .or_else(|| d.build(os).and_then(|b| version_in_dir(&dir, b)))
                        .unwrap_or_else(|| BY_HAND.into()),
                    size: transfer::dir_size(&dir),
                    mine: cfg.own,
                    shelfs: String::new(),
                });
            }
        }
    }
    out
}

/// A release to download: its file, where it is, and its version as Steam-Fan writes it.
#[derive(Debug, Clone)]
pub struct Release {
    pub file: String,
    pub url: String,
    pub size: u64,
    pub version: String,
}

/// Where a list of releases is: GitHub (`owner/repo`) or a Forgejo/Gitea site
/// (`host/owner/repo`), which answers the same way.
fn releases_url(repo: &str) -> String {
    match repo.split_once('/') {
        Some((host, rest)) if host.contains('.') => format!("https://{host}/api/v1/repos/{rest}/releases?limit=10"),
        _ => format!("https://api.github.com/repos/{repo}/releases?per_page=10"),
    }
}

/// The one release the site calls the latest.
fn latest_url(repo: &str) -> String {
    let u = releases_url(repo);
    format!("{}/latest", u.split('?').next().unwrap_or(&u))
}

/// The day a release came out ("2026-12-23").
fn day_of(rel: &serde_json::Value) -> String {
    rel.get("published_at").and_then(|d| d.as_str()).map(|d| d.chars().take(10).collect()).unwrap_or_default()
}

/// Whether a list of releases is what it should be: the newest first.
fn newest_first(all: &[serde_json::Value]) -> bool {
    let days: Vec<String> = all.iter().map(day_of).filter(|d| !d.is_empty()).collect();
    days.windows(2).all(|w| w[0] >= w[1])
}

/// The newest release of an emulator for one system. `channel`: its line of test builds
/// (Ryujinx's "canary") instead of its releases.
pub fn latest(d: &Def, os: &str, channel: Option<&str>) -> Result<Release> {
    let b = d.build(os).with_context(|| format!("there's no {} build of {} to download", os, d.name))?;
    let (repo, label) = match channel {
        None => (b.repo, None),
        Some(c) => match b.preview {
            Some((name, repo)) if name == c => (repo, Some(name)),
            _ => bail!("{} has no {c} builds", d.name),
        },
    };
    if repo.is_empty() {
        bail!("{} for {os} has no download Steam-Fan knows: download it from {} and use file…", d.name, d.page);
    }
    let mut all = release_list(&releases_url(repo))?.as_array().cloned().unwrap_or_default();
    if !newest_first(&all) {
        // RPCS3's builds: the first of the list is years old, and the newest may not be in it at
        // all. The site says itself which release is the latest
        all.sort_by(|a, b| day_of(b).cmp(&day_of(a)));
        match release_list(&latest_url(repo)) {
            Ok(l) => all.splice(0..0, l.as_array().cloned().unwrap_or_default()).for_each(drop),
            Err(e) if e.is::<Limited>() => return Err(e),
            Err(_) => {}
        }
    }
    let pick = |rel: &serde_json::Value| -> Option<Release> {
        let tag = rel.get("tag_name")?.as_str()?;
        // a rolling release ("latest"): its date is its version
        let date = day_of(rel);
        rel.get("assets")?.as_array()?.iter().find_map(|a| {
            let name = a.get("name")?.as_str()?;
            let low = name.to_lowercase();
            if b.want.iter().all(|w| low.contains(w)) && !b.avoid.iter().any(|w| low.contains(w)) {
                // a tag that isn't a version (a code hash, "latest"): the one in the file's name, or the date
                let v = Some(clean_tag(tag))
                    .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                    .or_else(|| version_in_name(name).map(|n| n.rsplit(' ').next().unwrap_or(&n).to_string()))
                    .unwrap_or_else(|| date.clone());
                Some(Release {
                    file: name.to_string(),
                    url: a.get("browser_download_url")?.as_str()?.to_string(),
                    size: a.get("size")?.as_u64().unwrap_or(0),
                    version: label.map_or(v.clone(), |l| format!("{l} {v}")),
                })
            } else {
                None
            }
        })
    };
    // a full release first, a preview build only if there's nothing else
    all.iter()
        .filter(|r| !r.get("prerelease").and_then(|p| p.as_bool()).unwrap_or(false) && !r.get("draft").and_then(|p| p.as_bool()).unwrap_or(false))
        .chain(all.iter())
        .find_map(pick)
        .with_context(|| format!("no {os} download of {} found ({repo}); download it from {} and use file…", d.name, d.page))
}

/// Does this Steam-Fan know where to download it (an emulator, for a system, of a line)?
pub fn latest_known(d: &Def, os: &str, channel: Option<&str>) -> bool {
    d.build(os).is_some_and(|b| match channel {
        None => !b.repo.is_empty(),
        Some(c) => b.preview.is_some_and(|(n, r)| n == c && !r.is_empty()),
    })
}

/// The site's lookups from this internet connection are used up for now (GitHub: 60 an hour
/// without a login).
#[derive(Debug)]
pub struct Limited {
    pub host: String,
    /// when it lets Steam-Fan ask again (seconds since 1970)
    pub until: u64,
}

impl std::fmt::Display for Limited {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mins = self.until.saturating_sub(now()).div_ceil(60).max(1);
        let what = if self.host == "api.github.com" { "GitHub's limit of 60 lookups an hour" } else { "the site's limit of lookups" };
        write!(f, "{what} from this internet connection is used up: it lets Steam-Fan ask again in {mins} minute{}", if mins == 1 { "" } else { "s" })
    }
}

impl std::error::Error for Limited {}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn lists_cache() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| crate::config::home().join(".cache")).join("steam-fan/release-lists.json")
}

/// One read-and-write of the kept lists at a time (lookups run side by side).
static LISTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A project's releases (newest first), with only what Steam-Fan uses. The last answer is kept:
/// when the site's limit of lookups is used up (GitHub: 60 an hour without a login), an answer
/// from the last day stands in, so Get still works (the downloads themselves aren't limited).
fn release_list(url: &str) -> Result<serde_json::Value> {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Kept {
        etag: String,
        list: serde_json::Value,
        #[serde(default)]
        at: u64,
    }
    let path = lists_cache();
    let read = || -> HashMap<String, Kept> { fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() };
    let kept = {
        let _one = LISTS.lock().unwrap_or_else(|e| e.into_inner());
        read().remove(url)
    };
    let mut req = ureq::get(url).set("User-Agent", "steam-fan").set("Accept", "application/vnd.github+json").timeout(std::time::Duration::from_secs(20));
    if let Some(k) = kept.as_ref().filter(|k| !k.etag.is_empty()) {
        req = req.set("If-None-Match", &k.etag);
    }
    let r = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(403 | 429, r)) if r.header("x-ratelimit-remaining") == Some("0") || r.header("retry-after").is_some() => {
            let until = r
                .header("x-ratelimit-reset")
                .and_then(|v| v.parse().ok())
                .or_else(|| r.header("retry-after").and_then(|v| v.parse::<u64>().ok()).map(|s| now() + s))
                .unwrap_or(now() + 3600);
            if let Some(k) = kept.filter(|k| now().saturating_sub(k.at) < CHECK_EVERY) {
                return Ok(k.list);
            }
            let host = url.split("//").nth(1).unwrap_or(url).split('/').next().unwrap_or("").to_string();
            return Err(Limited { host, until }.into());
        }
        Err(e) => return Err(crate::source::net_error(url, e)),
    };
    // unchanged since the kept answer (saves the download; GitHub still counts it)
    if r.status() == 304 {
        if let Some(k) = kept {
            let list = k.list.clone();
            keep_list(&path, url, Kept { at: now(), ..k });
            return Ok(list);
        }
    }
    let etag = r.header("ETag").unwrap_or("").to_string();
    let full: serde_json::Value = r.into_json()?;
    let pick = |v: &serde_json::Value, keys: &[&str]| serde_json::Value::Object(keys.iter().filter_map(|k| Some((k.to_string(), v.get(*k)?.clone()))).collect());
    // the latest release alone is a list of one
    let full = if full.is_object() { serde_json::Value::Array(vec![full]) } else { full };
    let list = serde_json::Value::Array(
        full.as_array()
            .map(|rs| {
                rs.iter()
                    .map(|r| {
                        let mut o = pick(r, &["tag_name", "published_at", "prerelease", "draft"]);
                        let assets = r.get("assets").and_then(|a| a.as_array()).map(|a| a.iter().map(|a| pick(a, &["name", "browser_download_url", "size"])).collect()).unwrap_or_default();
                        o["assets"] = serde_json::Value::Array(assets);
                        o
                    })
                    .collect()
            })
            .unwrap_or_default(),
    );
    keep_list(&path, url, Kept { etag, list: list.clone(), at: now() });
    Ok(list)
}

fn keep_list(path: &Path, url: &str, k: impl serde::Serialize) {
    let _one = LISTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut all: HashMap<String, serde_json::Value> = fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.insert(url.to_string(), serde_json::to_value(k).unwrap_or_default());
    let _ = fs::create_dir_all(path.parent().unwrap());
    // whole or not at all: another Steam-Fan may be reading it
    let tmp = path.with_extension(format!("json.{}", std::process::id()));
    if fs::write(&tmp, serde_json::to_vec(&all).unwrap_or_default()).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

/// Download the newest release (or test build) to this PC. Returns the file and its version.
pub fn download_latest(d: &Def, os: &str, channel: Option<&str>, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<(PathBuf, String)> {
    status(&format!("looking for the newest {} for {os}", d.name));
    let r = latest(d, os, channel)?;
    status(&format!("downloading {} {}", d.name, r.version));
    // under the file's real name: the type decides how it's put on the shelf
    let file = crate::source::fetch_program(&r.url, &r.file, d.page, cancel, cb)?;
    Ok((file, r.version))
}

/// Put an emulator on the shelf from a downloaded file (an AppImage, or an archive) or a folder.
/// Another emulator's file or folder, by its name (`pcsx2-v2.8.2….appimage` picked for PPSSPP).
/// None: it's this emulator's, or the name doesn't say.
pub fn someone_elses(d: &Def, name: &str) -> Option<&'static Def> {
    let squash = |s: &str| s.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>();
    let n = squash(name);
    let names = |e: &Def| n.contains(e.id) || n.contains(&squash(e.name));
    if names(d) {
        return None;
    }
    CATALOG.iter().find(|e| e.id != d.id && names(e))
}

fn not_someone_elses(d: &Def, name: &str) -> Result<()> {
    match someone_elses(d, name) {
        Some(e) => bail!("{name} is {}, not {}: pick {}'s file (from {})", e.name, d.name, d.name, d.page.replace("https://", "")),
        None => Ok(()),
    }
}

pub fn place(cfg: &Config, d: &Def, os: &str, source: &Path, version: &str, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    not_someone_elses(d, &source.file_name().unwrap_or_default().to_string_lossy())?;
    let b = d.build(os).cloned().unwrap_or(Build { os: "linux", repo: "", want: &[], avoid: &[], program: &["*.AppImage"], portable: Portable::AppImageHome, data: &[], preview: None });
    let dst = shelf_dir(cfg, d.id, os);
    let tmp = dst.with_file_name(format!(".{os}.new"));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp)?;
    let low = source.to_string_lossy().to_lowercase();
    if source.is_dir() {
        transfer::copy_tree(source, &tmp, &|_| false, cancel, cb)?;
    } else if low.ends_with(".appimage") || low.ends_with(".exe") {
        let name = source.file_name().unwrap();
        fs::copy(source, tmp.join(name))?;
    } else if crate::import::is_archive(source) || low.ends_with(".tar.gz") || low.ends_with(".tar.xz") || low.ends_with(".tgz") {
        let unpacked = crate::import::unpack_with(source, cancel, &mut *cb)?;
        transfer::copy_tree(&unpacked, &tmp, &|_| false, cancel, cb)?;
    } else {
        bail!("{} isn't an emulator download (an AppImage, an archive or a folder)", source.display());
    }
    let Some(program) = find_program(&tmp, &b) else {
        let _ = fs::remove_dir_all(&tmp);
        bail!("{} isn't in it (looked for {})", d.name, b.program.join(", "));
    };
    // a folder or archive with a name that doesn't say: the program inside does
    if let Err(e) = not_someone_elses(d, &program.file_name().unwrap_or_default().to_string_lossy()) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    make_portable(&program, &b)?;
    let version = match version {
        BY_HAND => version_in_name(&program.file_name().unwrap_or_default().to_string_lossy())
            .or_else(|| version_in_name(&source.file_name().unwrap_or_default().to_string_lossy()))
            .unwrap_or_else(|| BY_HAND.into()),
        v => v.to_string(),
    };
    fs::write(tmp.join(VERSION_FILE), &version)?;
    // swap: the old one goes only when the new one is complete
    let old = dst.with_file_name(format!(".{os}.old"));
    let _ = fs::remove_dir_all(&old);
    if dst.exists() {
        fs::rename(&dst, &old)?;
    }
    fs::rename(&tmp, &dst)?;
    let _ = fs::remove_dir_all(&old);
    if cfg.own {
        // the next start takes all of it, whatever its files' dates (see `prepare`)
        let _ = fs::remove_file(local_dir(cfg, d.id).join(VERSION_FILE));
    }
    Ok(dst)
}

/// A guest uses the shelf's again in place of its own copy. The next start gets it, and this PC's
/// settings and saves go along (`drop_replaced`).
pub fn use_shelfs(cfg: &Config, d: &Def) -> Result<String> {
    let own = shelf_dir(&cfg.mine(), d.id, this_os());
    if !cfg.guest() || !own.is_dir() {
        bail!("this PC has no {} of its own", d.name);
    }
    fs::remove_dir_all(&own).with_context(|| format!("cannot remove {}", own.display()))?;
    Ok(format!("{} comes from the shelf again, the next time you play", d.name))
}

/// Download the newest release of an emulator for a system onto the shelf (`channel`: its test builds).
pub fn get(cfg: &Config, d: &Def, os: &str, channel: Option<&str>, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let (named, version) = download_latest(d, os, channel, cancel, status, cb)?;
    status(&format!("putting {} {}", d.name, cfg.put_where()));
    let r = place(cfg, d, os, &named, &version, cancel, cb);
    let _ = fs::remove_file(&named);
    crate::source::downloads_dir_clean();
    r?;
    Ok(format!("{} {version} for {os} is {}", d.name, cfg.put_where()))
}

// ---------------------------------------------------------------- newer releases

/// What's newest for an emulator on the shelf.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Newest {
    pub id: String,
    pub os: String,
    /// the version on the shelf
    pub have: String,
    /// the newest of the same line (releases, or the test builds the shelf has); empty: unknown
    pub newest: String,
    /// None: can't tell (the shelf's has no version)
    pub newer: Option<bool>,
    /// why it couldn't be looked up (only when nothing is known)
    pub error: String,
    /// the site's limit of lookups is used up: it's asked again at this time (seconds since 1970)
    #[serde(default)]
    pub retry_at: u64,
    #[serde(default)]
    pub limited: bool,
}

/// Looked up at most this often: releases come every few weeks.
const CHECK_EVERY: u64 = 86400;

fn newest_cache() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| crate::config::home().join(".cache")).join("steam-fan/emulator-releases.json")
}

/// The newest release of each emulator on the shelf, of the same line as the shelf's (a canary
/// build is compared with canary builds). Asked at most once a day, `again`: now.
pub fn newest(on: &[OnShelf], again: bool) -> Vec<Newest> {
    #[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
    struct Seen {
        at: u64,
        version: String,
        error: String,
        /// the newest release's file size
        #[serde(default)]
        size: u64,
        /// not before this: the site's limit is used up
        #[serde(default)]
        retry: u64,
        #[serde(default)]
        limited: bool,
        /// how it was looked up (`HOW`): an answer found another way is asked again
        #[serde(default)]
        how: u32,
    }
    // 1: lists that aren't in date order (RPCS3: 0.0.18 was called the newest)
    const HOW: u32 = 1;
    let path = newest_cache();
    let mut cache: HashMap<String, Seen> = fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let now = now();
    // (key, emulator, system, line) of the ones that have somewhere to look
    let wanted: Vec<(String, &'static Def, String, Option<&'static str>)> = on
        .iter()
        .filter_map(|s| {
            let d = def(&s.id)?;
            let b = d.build(&s.os)?;
            let channel = channel_of(&s.version);
            let repo = match channel {
                None => b.repo,
                Some(c) => b.preview.filter(|(n, _)| *n == c).map_or("", |(_, r)| r),
            };
            (!repo.is_empty()).then(|| (format!("{}:{}:{}", s.id, s.os, channel.unwrap_or("")), d, s.os.clone(), channel))
        })
        .collect();
    let stale = |k: &str| match cache.get(k) {
        // the site said when it answers again: asking sooner only gets a no
        Some(c) if now < c.retry => false,
        _ if again => true,
        None => true,
        Some(c) if c.how != HOW => true,
        // a lookup that failed is tried again within the hour
        Some(c) => now.saturating_sub(c.at) >= if c.error.is_empty() { CHECK_EVERY } else { 3600 },
    };
    let todo: Vec<_> = wanted.iter().filter(|(k, ..)| stale(k)).collect();
    // each site at the same time: a site that doesn't answer doesn't hold up the others
    let found: Vec<(String, Seen)> = std::thread::scope(|sc| {
        let hs: Vec<_> = todo
            .iter()
            .map(|(k, d, os, ch)| {
                let before = cache.get(k.as_str()).cloned().unwrap_or_default();
                sc.spawn(move || {
                    let seen = match latest(d, os, *ch) {
                        Ok(r) => Seen { at: now, version: r.version, size: r.size, how: HOW, ..Default::default() },
                        // what was found before still counts
                        Err(e) => {
                            let lim = e.downcast_ref::<Limited>();
                            Seen { at: now, error: format!("{e:#}"), retry: lim.map_or(0, |l| l.until), limited: lim.is_some(), how: HOW, ..before }
                        }
                    };
                    (k.clone(), seen)
                })
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let changed = !found.is_empty();
    cache.extend(found);
    if changed {
        let _ = fs::create_dir_all(path.parent().unwrap());
        let _ = fs::write(&path, serde_json::to_vec(&cache).unwrap_or_default());
    }
    on.iter()
        .filter_map(|s| {
            let channel = channel_of(&s.version);
            let c = cache.get(&format!("{}:{}:{}", s.id, s.os, channel.unwrap_or("")))?;
            if !wanted.iter().any(|(k, ..)| k == &format!("{}:{}:{}", s.id, s.os, channel.unwrap_or(""))) {
                return None;
            }
            // added without a version in its name, but the very file of the newest release
            let same_file = s.version == BY_HAND && c.size > 0 && s.size >= c.size && s.size - c.size < 1 << 20;
            let known = !c.version.is_empty();
            Some(Newest {
                id: s.id.clone(),
                os: s.os.clone(),
                have: if same_file { c.version.clone() } else { s.version.clone() },
                newest: c.version.clone(),
                newer: if !known {
                    None
                } else if same_file {
                    Some(false)
                } else {
                    is_newer(&c.version, &s.version)
                },
                error: if known { String::new() } else { c.error.clone() },
                retry_at: c.retry,
                limited: !known && c.limited,
            })
        })
        .collect()
}

// ---------------------------------------------------------------- playing

/// The emulator ready to start on this PC: its command (without the game) and its data folders.
pub struct Ready {
    pub command: Vec<String>,
    /// (folder on this PC, its name inside the synced data) — empty: nothing to sync
    pub data: Vec<(PathBuf, String)>,
}

/// Bring the emulator from the shelf (only changed files) and set it up. Falls back to one
/// installed on this PC as a package.
pub fn prepare(cfg: &Config, d: &Def, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<Ready> {
    let os = this_os();
    let local = local_dir(cfg, d.id);
    // one a guest got itself goes before the shelf's
    let mine = cfg.guest().then(|| shelf_dir(&cfg.mine(), d.id, os)).filter(|p| p.is_dir());
    if let Some(b) = d.build(os) {
        if let Some(src) = mine {
            let version = |d: &Path| fs::read_to_string(d.join(VERSION_FILE)).ok();
            if version(&src) == version(&local) {
                transfer::copy_newer(&src, &local, &|_| false)?;
            } else {
                // another one was here (the shelf's): all of it, whatever its files' dates
                status(&format!("setting {} up", d.name));
                transfer::copy_tree(&src, &local, &|_| false, cancel, cb)?;
            }
            let top = fs::read_dir(&src)?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            drop_replaced(&local, b, &top)?;
        } else if cfg.shelf_online() {
            // from the shelf (or the server)
            // what the shelf has at the top of the emulator's folder
            let mut shelf_top: Option<HashSet<String>> = None;
            if cfg.server_mode() {
                if crate::remote::emulator_present(cfg, &remote_id(d.id, os)).unwrap_or(false) {
                    status(&format!("getting {} from the server", d.name));
                    let files = crate::remote::download_tree(cfg, &remote_id(d.id, os), &local, cancel, cb)?;
                    shelf_top = Some(files.iter().filter_map(|f| f.split('/').next()).map(str::to_string).collect());
                }
            } else {
                let src = shelf_dir(cfg, d.id, os);
                if src.is_dir() {
                    status(&format!("getting {} from the shelf", d.name));
                    transfer::copy_newer(&src, &local, &|_| false)?;
                    shelf_top = Some(fs::read_dir(&src)?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect());
                }
            }
            if let Some(top) = shelf_top {
                drop_replaced(&local, b, &top)?;
            }
        }
        if let Some(program) = find_program(&local, b) {
            make_portable(&program, b)?;
            let data = data_dirs(&program, b);
            return Ok(Ready { command: vec![program.to_string_lossy().into_owned()], data });
        }
    }
    // installed as a package
    if let Some(cmd) = d.installed.iter().find(|c| which(c)) {
        let mut command = vec![cmd.to_string()];
        let mut data = vec![];
        if !d.data_arg.is_empty() {
            let dir = local.join("data");
            fs::create_dir_all(&dir)?;
            command.extend(d.data_arg.iter().map(|a| a.replace("{data}", &dir.to_string_lossy())));
            data.push((dir, String::new()));
        }
        return Ok(Ready { command, data });
    }
    bail!("{} isn't {}on this PC: Settings → Emulators → Get {} (or install it)", d.name, if cfg.guest() { "" } else { "on the shelf or " }, d.name)
}

/// After an update came from the shelf: a program the shelf doesn't have any more (the new one
/// came with a new file name) goes from this PC, and its data (settings, saves, keys) moves to
/// the new one's, the newer file winning where both have one.
fn drop_replaced(local: &Path, b: &Build, shelf_top: &HashSet<String>) -> Result<()> {
    let top_of = |p: &Path| p.strip_prefix(local).ok().and_then(|r| r.components().next()).map(|c| c.as_os_str().to_string_lossy().into_owned());
    let (old, current): (Vec<PathBuf>, Vec<PathBuf>) = programs_in(local, b).into_iter().partition(|p| top_of(p).map_or(false, |t| !shelf_top.contains(&t)));
    // nothing from the shelf: leave everything as it is
    let Some(new) = current.first() else { return Ok(()) };
    for p in &old {
        for ((from, _), (to, _)) in data_dirs(p, b).into_iter().zip(data_dirs(new, b)) {
            if from == to || !from.exists() {
                continue;
            }
            if !to.exists() {
                fs::rename(&from, &to)?;
            } else if from.is_dir() {
                transfer::copy_newer(&from, &to, &|_| false)?;
                fs::remove_dir_all(&from)?;
            } else {
                if transfer::secs(&fs::metadata(&from)?) > transfer::secs(&fs::metadata(&to)?) {
                    fs::copy(&from, &to)?;
                }
                fs::remove_file(&from)?;
            }
        }
        // the old program, or the folder it came in
        if let Some(t) = top_of(p) {
            let t = local.join(t);
            if t.is_dir() {
                fs::remove_dir_all(&t)?;
            } else {
                let _ = fs::remove_file(&t);
            }
        }
    }
    Ok(())
}

fn which(cmd: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&path).any(|d| {
        let p = d.join(cmd);
        p.is_file() || (crate::platform::WINDOWS && p.with_extension("exe").is_file())
    })
}

/// The one folder Ryujinx's AppImage keeps its things in, in its home folder: `Ryujinx`.
///
/// Left to itself it takes `.config/Ryujinx` when there's a `.config` folder, and `Ryujinx` when
/// there isn't (.NET only names folders that exist). The first run makes no `.config`; the sound
/// system or a file window makes one later, and the next start finds a new, empty folder: no
/// keys, no firmware, no saves. So Steam-Fan names the folder each time.
///
/// Where the other one is the one in use (it has the keys, or the saves), its files come over.
fn ryujinx_folder(home: &Path) -> Result<PathBuf> {
    let (main, other) = (home.join("Ryujinx"), home.join(".config/Ryujinx"));
    let worth = |d: &Path| (d.join("system/prod.keys").is_file(), fs::read_dir(d.join("bis/user/save")).map_or(false, |mut r| r.next().is_some()));
    if other.is_dir() && worth(&other) > worth(&main) {
        // over what's here, whichever is newer: a list of saves with nothing in it can be the newer one
        transfer::copy_tree(&other, &main, &not_data, &Cancel::default(), &mut |_| {})?;
    }
    fs::create_dir_all(&main)?;
    Ok(main)
}

/// The emulator's own data folder on this PC (saves, settings, its list of updates).
pub fn data_folder(d: &Def, ready: &Ready) -> Option<PathBuf> {
    let (dir, _) = ready.data.first()?;
    if d.id == "ryujinx" && dir.extension().is_some_and(|e| e == "home") {
        return ryujinx_folder(dir).ok();
    }
    Some(dir.clone())
}

/// The same, only looking: nothing is copied or made. None: the emulator isn't on this PC.
pub fn data_here(cfg: &Config, d: &Def) -> Option<PathBuf> {
    let b = d.build(this_os())?;
    let (dir, _) = data_dirs(&find_program(&local_dir(cfg, d.id), b)?, b).into_iter().next()?;
    Some(if d.id == "ryujinx" && dir.extension().is_some_and(|e| e == "home") { dir.join("Ryujinx") } else { dir })
}

/// This PC's copy of an emulator with its data, for syncing outside a game. None: it isn't here.
pub fn here(cfg: &Config, d: &Def) -> Option<Ready> {
    let b = d.build(this_os())?;
    let data = data_dirs(&find_program(&local_dir(cfg, d.id), b)?, b);
    Some(Ready { command: vec![], data })
}

/// A file of the synced data that isn't on the shelf any more (`rel`: its path in there) goes
/// from this PC too, or it would be sent again.
pub(crate) fn forget(cfg: &Config, d: &Def, ready: &Ready, rel: &str) {
    if !Path::new(rel).components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return;
    }
    let _ = fs::remove_file(local_dir(cfg, d.id).join(".data-mirror").join(rel));
    for (dir, name) in &ready.data {
        if let Ok(r) = Path::new(rel).strip_prefix(name) {
            let _ = fs::remove_file(dir.join(r));
        }
    }
}

/// An AppImage with a home folder of its own keeps its things in there only when nothing says
/// another place for them.
pub fn own_home(c: &mut std::process::Command, ready: &Ready) {
    if ready.data.iter().any(|(p, _)| p.extension().is_some_and(|e| e == "home")) {
        for v in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"] {
            c.env_remove(v);
        }
    }
}

/// The command to start a game with an emulator (after `pull_data`: it looks at what's there).
pub fn command(d: &Def, ready: &Ready, rom: &Path) -> Vec<String> {
    let mut c = ready.command.clone();
    if d.id == "ryujinx" {
        if let Some((home, _)) = ready.data.iter().find(|(p, _)| p.extension().map_or(false, |e| e == "home")) {
            if let Ok(dir) = ryujinx_folder(home) {
                c.extend(["-r".to_string(), dir.to_string_lossy().into_owned()]);
            }
        }
    }
    c.extend(d.args.iter().map(|a| a.replace("{rom}", &rom.to_string_lossy())));
    c
}

/// Before playing: newer saves, states and settings from the shelf. (A guest gets only what games
/// need to start, `system_files`: the server sends it nothing else. Its own are on its PC.)
pub fn pull_data(cfg: &Config, d: &Def, ready: &Ready) -> Result<u64> {
    let os = this_os();
    let mut n = 0;
    if cfg.guest() {
        n += pull_data(&cfg.mine(), d, ready)?;
        if !cfg.shelf_online() {
            return Ok(n);
        }
    }
    if cfg.server_mode() {
        let local = local_dir(cfg, d.id).join(".data-mirror");
        n += crate::remote::pull_tree(cfg, &remote_id(d.id, os), &local)?;
        for (dir, name) in &ready.data {
            n += transfer::copy_newer(&local.join(name), dir, &not_data)?;
        }
    } else {
        let src = shelf_data(cfg, d.id, os);
        for (dir, name) in &ready.data {
            n += transfer::copy_newer(&src.join(name), dir, &not_data)?;
        }
    }
    Ok(n)
}

/// After playing: newer saves, states and settings to the shelf. (A guest's stay on its PC. Of its
/// saves alone there's a second copy there, and of the ones before them: `save_history`.)
pub fn push_data(cfg: &Config, d: &Def, ready: &Ready) -> Result<u64> {
    if cfg.guest() {
        return push_data(&cfg.mine(), d, ready);
    }
    let os = this_os();
    let mut n = 0;
    if cfg.server_mode() {
        let local = local_dir(cfg, d.id).join(".data-mirror");
        for (dir, name) in &ready.data {
            transfer::copy_newer(dir, &local.join(name), &not_data)?;
        }
        n += crate::remote::push_tree(cfg, &remote_id(d.id, os), &local)?;
    } else {
        if !cfg.shelf_online() {
            bail!("the shelf isn't reachable");
        }
        let dst = shelf_data(cfg, d.id, os);
        for (dir, name) in &ready.data {
            crate::save_history::before_emulator(cfg, d.id, os, dir, name);
            let skip = |rel: &Path| not_data(rel) || (cfg.own && !crate::save_history::emulator_save(d.id, &Path::new(name).join(rel)));
            n += transfer::copy_newer(dir, &dst.join(name), &skip)?;
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dolphins_sd_card_isnt_a_save() {
        let no = |p: &str| not_data(Path::new(p));
        assert!(no(".local/share/dolphin-emu/Load/WiiSD.raw") && no("User/Wii/sd.raw"));
        assert!(!no(".local/share/dolphin-emu/Load/WiiSDSync/projectm/a.pac"));
        assert!(!no(".local/share/dolphin-emu/Wii/title/00010000/52534250/data/collect.vff") && !no("User/GC/USA/Card A/01-GALE-Smash.gci"));
    }

    #[test]
    fn catalog_is_sound() {
        for d in CATALOG {
            assert!(!d.systems.is_empty() && !d.args.is_empty(), "{}", d.id);
            assert!(d.args.iter().any(|a| a.contains("{rom}")), "{}", d.id);
            for b in d.builds {
                assert!(["linux", "windows", "macos"].contains(&b.os));
                assert!(!b.program.is_empty());
            }
        }
        assert_eq!(for_system("WiiU").unwrap().id, "cemu");
        assert!(def("dolphin").unwrap().build("linux").is_some(), "a Dolphin AppImage can be kept on the shelf");
        assert_eq!(parse_remote_id("emu:cemu:linux"), Some(("cemu", "linux")));
        assert_eq!(parse_remote_id("emu:nope:linux"), None);
        assert_eq!(parse_remote_id("emu:cemu:../x"), None);
    }

    #[test]
    fn places_and_finds_a_portable_emulator() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let cfg = Config { shelf: t.path().join("shelf").to_string_lossy().into(), rom_local: t.path().join("pc").to_string_lossy().into(), ..Default::default() };
        fs::create_dir_all(cfg.shelf().join("roms")).unwrap();
        // a "download": an archive-like folder with the program one level down
        let src = t.path().join("dl/Cemu_2.6");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("Cemu-2.6-x86_64.AppImage"), b"#!/bin/sh\n").unwrap();
        let d = def("cemu").unwrap();
        place(&cfg, d, "linux", &t.path().join("dl"), "v2.6", &Cancel::default(), &mut |_| {}).unwrap();
        let on = on_shelf(&cfg);
        assert_eq!((on[0].id.as_str(), on[0].os.as_str(), on[0].version.as_str()), ("cemu", "linux", "v2.6"));
        // shelf → this PC, set up portable, data synced both ways
        if this_os() == "linux" {
            let ready = prepare(&cfg, d, &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
            assert!(ready.command[0].ends_with(".AppImage"));
            let (home, _) = &ready.data[0];
            assert!(home.to_string_lossy().ends_with(".AppImage.home") && home.is_dir());
            fs::create_dir_all(home.join(".local/share/Cemu/mlc01/usr/save")).unwrap();
            fs::write(home.join(".local/share/Cemu/mlc01/usr/save/game.sav"), b"save").unwrap();
            fs::create_dir_all(home.join(".cache/Cemu/shaderCache")).unwrap();
            fs::write(home.join(".cache/Cemu/shaderCache/x.bin"), b"big").unwrap();
            assert_eq!(push_data(&cfg, d, &ready).unwrap(), 1, "the save, not the shader cache");
            assert!(shelf_data(&cfg, "cemu", "linux").join(".local/share/Cemu/mlc01/usr/save/game.sav").is_file());
            let cmd = command(d, &ready, Path::new("/games/x.wua"));
            assert_eq!(&cmd[1..], &["-f", "-g", "/games/x.wua"]);
        }
    }

    /// Where each download is now (run with `cargo test -- --ignored`: it asks the sites).
    #[test]
    #[ignore]
    fn the_downloads_are_where_steam_fan_looks() {
        let all = [("cemu", "linux", None), ("dolphin", "linux", None), ("ryujinx", "linux", None), ("ryujinx", "linux", Some("canary")), ("ryujinx", "windows", None), ("duckstation", "linux", None), ("duckstation", "windows", None), ("pcsx2", "linux", None), ("rpcs3", "linux", None), ("rpcs3", "windows", None), ("ppsspp", "linux", None), ("ppsspp", "windows", None), ("mgba", "linux", None), ("melonds", "linux", None), ("azahar", "linux", None)];
        // every site at once; what went wrong with each is said, not only the first
        let bad: Vec<String> = std::thread::scope(|sc| {
            let hs: Vec<_> = all.iter().map(|&(id, os, ch)| (id, os, ch, sc.spawn(move || latest(def(id).unwrap(), os, ch)))).collect();
            hs.into_iter()
                .filter_map(|(id, os, ch, h)| {
                    let r = match h.join().unwrap() {
                        Ok(r) => r,
                        Err(e) => return Some(format!("{id} {os} {ch:?}: {e:#}")),
                    };
                    println!("{id} {os} {ch:?}: {} {} ({} MB)", r.version, r.file, r.size >> 20);
                    let ok = r.size > 1 << 20
                        && r.url.starts_with("https://")
                        && !r.file.contains("arm")
                        && !r.file.contains("zsync")
                        && !r.file.to_lowercase().contains("sse2")
                        // a version to compare, of its own emulator, and not one from years ago
                        && r.version.chars().any(|c| c.is_ascii_digit())
                        && someone_elses(def(id).unwrap(), &r.file).is_none()
                        && (id != "rpcs3" || is_newer(&r.version, "0.0.43") == Some(true));
                    (!ok).then(|| format!("{id} {os} {ch:?}: {r:?}"))
                })
                .collect()
        });
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// Several at once, as when Get is pressed for one emulator after another, and Ryujinx's site,
    /// which shows browsers a "not a bot" page (run with `cargo test -- --ignored`: it downloads).
    #[test]
    #[ignore]
    fn downloads_at_the_same_time_each_arrive() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_CACHE_HOME", t.path());
        let got: Vec<(PathBuf, String)> = std::thread::scope(|sc| {
            let hs: Vec<_> = [("ryujinx", Some("canary")), ("duckstation", None), ("mgba", None)]
                .into_iter()
                .map(|(id, ch)| sc.spawn(move || {
                    let r = download_latest(def(id).unwrap(), "linux", ch, &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap_or_else(|e| panic!("{id}: {e:#}"));
                    // still there when all are done: nobody emptied another's folder
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    assert!(r.0.is_file(), "{id}: {} is gone", r.0.display());
                    let head = fs::read(&r.0).unwrap()[..4].to_vec();
                    assert_eq!(head, b"\x7fELF", "{id}: an AppImage, not a web page");
                    crate::source::downloads_dir_clean();
                    assert!(!r.0.exists(), "{id}: its own download is cleared");
                    r
                }))
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for (f, v) in &got {
            println!("{v}: {}", f.file_name().unwrap().to_string_lossy());
        }
        std::env::remove_var("XDG_CACHE_HOME");
    }

    /// GitHub's limit used up: the answer from the last day stands in; an older one doesn't.
    #[test]
    fn a_used_up_limit_falls_back_to_the_last_answer() {
        use std::io::{BufRead, BufReader, Write};
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_CACHE_HOME", t.path());
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/repos/a/b/releases", l.local_addr().unwrap());
        let reset = now() + 600;
        std::thread::spawn(move || {
            let list = r#"[{"tag_name":"v2.6","prerelease":false,"draft":false,"body":"long notes","assets":[{"name":"Cemu-2.6-x86_64.AppImage","browser_download_url":"https://x/c","size":5,"uploader":{}}]}]"#;
            for (i, s) in l.incoming().enumerate() {
                let mut s = s.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                while r.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let answer = if i == 0 {
                    format!("HTTP/1.1 200 OK\r\nETag: \"e1\"\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{list}", list.len())
                } else {
                    format!("HTTP/1.1 403 Forbidden\r\nx-ratelimit-remaining: 0\r\nx-ratelimit-reset: {reset}\r\nContent-Length: 2\r\n\r\n{{}}")
                };
                s.write_all(answer.as_bytes()).unwrap();
            }
        });
        let first = release_list(&url).unwrap();
        assert_eq!(first[0]["tag_name"], "v2.6");
        assert!(first[0].get("body").is_none() && first[0]["assets"][0].get("uploader").is_none(), "only what's used is kept");
        assert_eq!(release_list(&url).unwrap(), first, "used up: today's answer stands in");
        // a day later
        let path = lists_cache();
        let mut kept: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        kept[&url]["at"] = serde_json::json!(now() - CHECK_EVERY - 1);
        fs::write(&path, kept.to_string()).unwrap();
        let e = release_list(&url).unwrap_err();
        let lim = e.downcast_ref::<Limited>().expect("says the limit is used up");
        assert_eq!(lim.until, reset);
        assert!(e.to_string().contains("in 10 minutes"), "{e}");
        std::env::remove_var("XDG_CACHE_HOME");
    }

    #[test]
    fn another_emulators_file_is_refused() {
        let ppsspp = def("ppsspp").unwrap();
        assert_eq!(someone_elses(ppsspp, "pcsx2-v2.8.2-linux-appimage-x64-Qt.appimage").map(|e| e.id), Some("pcsx2"));
        assert!(someone_elses(ppsspp, "PPSSPP-v2.0.1-anylinux-x86_64.AppImage").is_none());
        assert!(someone_elses(ppsspp, "psp-emulator.AppImage").is_none(), "a name that doesn't say");
        assert!(someone_elses(def("melonds").unwrap(), "melonDS-1.1-appimage-x86_64.zip").is_none());
        assert!(someone_elses(def("dolphin").unwrap(), "Dolphin_Emulator-2609b-anylinux-x86_64.AppImage").is_none());
        assert!(someone_elses(def("duckstation").unwrap(), "DuckStation-x64.AppImage").is_none());
        // the downloads Steam-Fan gets, and the programs in them, are their own emulator's
        for (id, f) in [
            ("cemu", "Cemu-2.6-x86_64.AppImage"),
            ("cemu", "Cemu.exe"),
            ("dolphin", "Dolphin_Emulator-2609b-anylinux-x86_64.AppImage"),
            ("ryujinx", "ryujinx-canary-1.4.17-x64.AppImage"),
            ("ryujinx", "ryujinx-1.4.0-win_x64.zip"),
            ("duckstation", "duckstation-windows-x64-release.zip"),
            ("duckstation", "duckstation-qt-x64-ReleaseLTCG.exe"),
            ("pcsx2", "pcsx2-v2.9.248-linux-appimage-x64-Qt.AppImage"),
            ("rpcs3", "rpcs3-v0.0.18-12817-fff0c96b_linux64.AppImage"),
            ("mgba", "mGBA-0.10.5-appimage-x64.appimage"),
            ("melonds", "melonDS-1.1-appimage-x86_64.zip"),
            ("azahar", "azahar.AppImage"),
            ("ppsspp", "PPSSPP-v2.0.1-Windows-x64.zip"),
            ("ppsspp", "PPSSPPWindows64.exe"),
        ] {
            assert!(someone_elses(def(id).unwrap(), f).is_none(), "{id}: {f}");
        }
        let cfg = Config::default();
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("pcsx2-v2.8.2-linux-appimage-x64-Qt.appimage");
        fs::write(&f, "x").unwrap();
        let e = place(&cfg, ppsspp, "linux", &f, BY_HAND, &Cancel::default(), &mut |_| {}).unwrap_err();
        assert!(e.to_string().contains("is PCSX2, not PPSSPP"), "{e}");
    }

    #[test]
    fn versions_from_names_and_tags() {
        assert_eq!(version_in_name("Cemu-2.6-x86_64.AppImage").as_deref(), Some("2.6"));
        assert_eq!(version_in_name("ryujinx-canary-1.4.14-x64.appimage").as_deref(), Some("canary 1.4.14"));
        assert_eq!(version_in_name("dolphin-2609b-x64.appimage").as_deref(), Some("2609b"));
        assert_eq!(version_in_name("Dolphin_Emulator-2609b-anylinux-x86_64.AppImage").as_deref(), Some("2609b"));
        assert_eq!(version_in_name("ryujinx-1.4.0-win_x64.zip").as_deref(), Some("1.4.0"));
        assert_eq!(version_in_name("pcsx2-v2.2.0-linux-appimage-x64-Qt.AppImage").as_deref(), Some("2.2.0"));
        assert_eq!(version_in_name("Ryujinx.AppImage"), None);
        assert_eq!(version_in_name("rpcs3-v0.0.18-12817-fff0c96b_linux64.AppImage").as_deref(), Some("0.0.18-12817"), "with its build number");
        assert_eq!(is_newer("0.0.18-12900", "0.0.18-12817"), Some(true));
        assert_eq!(is_newer("2026-12-18", "2026-12-18"), Some(false), "a rolling release by its date");
        assert_eq!(clean_tag("v2.6"), "2.6");
        assert_eq!(clean_tag("2609b@2026-12-02_1796196889"), "2609b", "the same release packed again");
        assert_eq!(channel_of("canary 1.4.14"), Some("canary"));
        assert_eq!(channel_of("1.4.0"), None);
        assert_eq!(channel_of(BY_HAND), None);
        assert_eq!(is_newer("canary 1.4.17", "canary 1.4.14"), Some(true));
        assert_eq!(is_newer("2.6", "v2.6"), Some(false));
        assert_eq!(is_newer("2609b", "2609b"), Some(false));
        assert_eq!(is_newer("2609b", "2609"), Some(true));
        assert_eq!(is_newer("2612", "2609b"), Some(true));
        assert_eq!(is_newer("1.4.0", "1.3.3"), Some(true));
        assert_eq!(is_newer("1.3.3", "1.4.0"), Some(false));
        assert_eq!(is_newer("2.6.1", "2.6"), Some(true));
        assert_eq!(is_newer("2.6", BY_HAND), None, "no version to compare");
        assert_eq!(releases_url("cemu-project/Cemu"), "https://api.github.com/repos/cemu-project/Cemu/releases?per_page=10");
        assert_eq!(releases_url("git.ryujinx.app/ryubing/canary"), "https://git.ryujinx.app/api/v1/repos/ryubing/canary/releases?limit=10");
    }

    #[test]
    fn an_update_replaces_the_old_program_and_keeps_its_data() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let cfg = Config { shelf: t.path().join("shelf").to_string_lossy().into(), rom_local: t.path().join("pc").to_string_lossy().into(), ..Default::default() };
        fs::create_dir_all(cfg.shelf().join("roms")).unwrap();
        let d = def("ryujinx").unwrap();
        // added by hand: the version comes from the name
        let dl = t.path().join("dl");
        fs::create_dir_all(&dl).unwrap();
        let old = dl.join("ryujinx-canary-1.4.14-x64.appimage");
        fs::write(&old, b"#!/bin/sh\n").unwrap();
        place(&cfg, d, "linux", &old, BY_HAND, &Cancel::default(), &mut |_| {}).unwrap();
        assert_eq!(on_shelf(&cfg)[0].version, "canary 1.4.14");
        if this_os() != "linux" {
            return;
        }
        // played once: its keys and settings in its home folder on this PC
        let ready = prepare(&cfg, d, &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        let home = &ready.data[0].0;
        fs::create_dir_all(home.join(".config/Ryujinx/system")).unwrap();
        fs::write(home.join(".config/Ryujinx/system/prod.keys"), b"keys").unwrap();
        // an update with another file name replaces it on the shelf
        let new = dl.join("ryujinx-canary-1.4.17-x64.AppImage");
        fs::write(&new, b"#!/bin/sh\n").unwrap();
        place(&cfg, d, "linux", &new, "canary 1.4.17", &Cancel::default(), &mut |_| {}).unwrap();
        assert_eq!(on_shelf(&cfg)[0].version, "canary 1.4.17");
        let ready = prepare(&cfg, d, &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        assert!(ready.command[0].ends_with("ryujinx-canary-1.4.17-x64.AppImage"), "{:?}", ready.command);
        let local = local_dir(&cfg, "ryujinx");
        assert!(!local.join("ryujinx-canary-1.4.14-x64.appimage").exists(), "the old one is gone");
        assert!(!local.join("ryujinx-canary-1.4.14-x64.appimage.home").exists());
        assert_eq!(fs::read(ready.data[0].0.join(".config/Ryujinx/system/prod.keys")).unwrap(), b"keys", "its keys moved along");
    }

    #[test]
    fn ryujinx_always_gets_the_folder_with_the_keys() {
        let t = tempfile::tempdir().unwrap();
        let d = def("ryujinx").unwrap();
        let home = t.path().join("ryujinx-canary-1.4.18-x64.AppImage.home");
        let ready = Ready { command: vec!["ryujinx.AppImage".into()], data: vec![(home.clone(), String::new())] };
        let write = |rel: &str, text: &str| {
            let p = home.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let main = home.join("Ryujinx");
        let index = "bis/system/save/8000000000000000/0/imkvdb.arc";
        // the first run: the folder is there before Ryujinx looks for it
        let cmd = command(d, &ready, Path::new("/g/x.nsp"));
        assert_eq!(cmd[1..], ["-r".to_string(), main.to_string_lossy().into_owned(), "--fullscreen".into(), "/g/x.nsp".into()]);
        assert!(main.is_dir());
        // keys and saves there; a later run made an empty one in .config, with a newer, empty list of saves
        write("Ryujinx/system/prod.keys", "keys");
        write("Ryujinx/bis/user/save/0000000000000001/0/GameData.bin", "save");
        write(&format!("Ryujinx/{index}"), "two saves");
        write(&format!(".config/Ryujinx/{index}"), "no");
        write(".config/Ryujinx/Config.json", "new");
        command(d, &ready, Path::new("/g/x.nsp"));
        assert_eq!(fs::read_to_string(main.join(index)).unwrap(), "two saves", "the empty list doesn't replace the real one");
        assert!(!main.join("Config.json").exists());
        // a PC that has only used the one in .config: everything comes over
        fs::remove_dir_all(&home).unwrap();
        write("Ryujinx/Config.json", "empty");
        write(".config/Ryujinx/system/prod.keys", "keys");
        write(".config/Ryujinx/Config.json", "mine");
        write(&format!(".config/Ryujinx/{index}"), "three saves");
        command(d, &ready, Path::new("/g/x.nsp"));
        assert_eq!(fs::read_to_string(main.join("system/prod.keys")).unwrap(), "keys");
        assert_eq!(fs::read_to_string(main.join("Config.json")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(main.join(index)).unwrap(), "three saves");
        assert!(home.join(".config/Ryujinx/system/prod.keys").is_file(), "nothing is taken away");
        // shown only (not started): no folder named
        assert_eq!(command(d, &Ready { command: vec!["x".into()], data: vec![] }, Path::new("/g/x.nsp")).len(), 3);
    }

    #[test]
    fn a_list_that_isnt_newest_first_is_noticed() {
        let l = |days: &[&str]| days.iter().map(|d| serde_json::json!({ "published_at": format!("{d}T10:00:00Z") })).collect::<Vec<_>>();
        assert!(newest_first(&l(&["2026-12-23", "2026-12-23", "2026-10-01"])));
        assert!(newest_first(&[]));
        // RPCS3's, as GitHub gives it
        assert!(!newest_first(&l(&["2021-09-24", "2025-09-19", "2020-10-08"])));
        assert_eq!(latest_url("RPCS3/rpcs3-binaries-linux"), "https://api.github.com/repos/RPCS3/rpcs3-binaries-linux/releases/latest");
        assert_eq!(latest_url("git.ryujinx.app/ryubing/canary"), "https://git.ryujinx.app/api/v1/repos/ryubing/canary/releases/latest");
        assert_eq!(is_newer("0.0.44-20783", "0.0.18-12817"), Some(true));
    }

    #[test]
    fn an_appimage_keeps_its_things_in_its_home_folder() {
        let t = tempfile::tempdir().unwrap();
        // Ryujinx's builds say "a portable folder", which an AppImage never sees
        let b = def("ryujinx").unwrap().build("linux").unwrap();
        let app = t.path().join("ryujinx-canary-1.4.14-x64.appimage");
        fs::write(&app, b"").unwrap();
        make_portable(&app, b).unwrap();
        let home = t.path().join("ryujinx-canary-1.4.14-x64.appimage.home");
        assert!(home.is_dir());
        assert_eq!(data_dirs(&app, b), vec![(home, String::new())]);
        // the program unpacked from an archive: its portable folder
        let exe = t.path().join("Ryujinx");
        fs::write(&exe, b"").unwrap();
        assert_eq!(data_dirs(&exe, b), vec![(t.path().join("portable"), String::new())]);
    }
}
