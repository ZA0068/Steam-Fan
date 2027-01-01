//! What differs between Linux, Windows and macOS, in one place: where Steam lives, whether it
//! runs, quitting and starting it, which programs run, opening a folder, notifications, and how
//! a game starts when Steam doesn't hand over a command (Windows, macOS).
//!
//! | | Linux | Windows | macOS |
//! |---|---|---|---|
//! | Steam | `~/.local/share/Steam` | registry `SteamPath` | `~/Library/Application Support/Steam` |
//! | Windows games | Proton, through Steam (`%command%`) | run directly | Wine or CrossOver |
//! | Steam entry runs | the game, wrapped by `steam-fan launch` | `steam-fan launch` | `steam-fan launch` |

use crate::config::{expand, Config};
use crate::shelf::Platform;
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const LINUX: bool = cfg!(target_os = "linux");
pub const WINDOWS: bool = cfg!(target_os = "windows");
pub const MACOS: bool = cfg!(target_os = "macos");

/// A program's file name on this system: `steam-fan` or `steam-fan.exe`.
pub fn exe_name(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// Where Steam is installed, as the settings' default.
pub fn default_steam_root() -> String {
    #[cfg(target_os = "windows")]
    {
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        if let Ok(k) = winreg::RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Valve\\Steam") {
            if let Ok(p) = k.get_value::<String, _>("SteamPath") {
                return p.replace('/', "\\");
            }
        }
        // installed, but this Windows user hasn't opened it yet
        if let Ok(k) = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey("SOFTWARE\\WOW6432Node\\Valve\\Steam") {
            if let Ok(p) = k.get_value::<String, _>("InstallPath") {
                return p;
            }
        }
        return "C:\\Program Files (x86)\\Steam".into();
    }
    #[cfg(target_os = "macos")]
    {
        return "~/Library/Application Support/Steam".into();
    }
    #[allow(unreachable_code)]
    "~/.local/share/Steam".into()
}

/// A running program.
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub cwd: Option<PathBuf>,
    pub cmd: String,
}

/// The programs running right now.
pub fn processes() -> Vec<Proc> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_cwd(UpdateKind::Always).with_cmd(UpdateKind::Always),
    );
    sys.processes()
        .iter()
        .map(|(pid, p)| Proc {
            pid: pid.as_u32(),
            name: p.name().to_string_lossy().into_owned(),
            cwd: p.cwd().map(Path::to_path_buf),
            cmd: p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" "),
        })
        .collect()
}

/// Is this process still there?
pub fn alive(pid: u32) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let pid = Pid::from_u32(pid);
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    // (ended, but its parent hasn't noticed: gone)
    sys.process(pid).is_some_and(|p| p.status() != sysinfo::ProcessStatus::Zombie)
}

/// Is the Steam app running? Only the programs' names are read (the window asks every few
/// seconds); on Linux straight from /proc, a few milliseconds.
pub fn steam_running() -> bool {
    #[cfg(target_os = "linux")]
    if let Ok(rd) = std::fs::read_dir("/proc") {
        return rd.flatten().any(|e| {
            e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())
                && std::fs::read_to_string(e.path().join("comm")).map_or(false, |c| matches!(c.trim_end().to_lowercase().as_str(), "steam" | "steamwebhelper"))
        });
    }
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    sys.processes().values().any(|p| {
        let n = p.name().to_string_lossy().to_lowercase();
        matches!(n.as_str(), "steam" | "steam.exe" | "steamwebhelper" | "steamwebhelper.exe" | "steam_osx")
    })
}

/// Is a program running from (or with a file in) this folder? Shells and Steam-Fan itself don't count.
pub fn running_in(dir: &Path) -> bool {
    let me = std::process::id();
    let plain = dir.to_string_lossy().into_owned();
    // a Windows game under Proton sees the folder as Z:\home\...
    let wine = format!("Z:{}", plain.replace('/', "\\")).to_lowercase();
    processes().iter().filter(|p| p.pid != me).any(|p| {
        let n = p.name.to_lowercase();
        let n = n.trim_end_matches(".exe");
        if matches!(n, "bash" | "zsh" | "sh" | "fish" | "dash" | "python3" | "steam-fan" | "steam-fan-app" | "cmd" | "powershell" | "explorer") {
            return false;
        }
        p.cwd.as_deref().map_or(false, |c| c.starts_with(dir)) || p.cmd.contains(&plain) || (LINUX && p.cmd.to_lowercase().contains(&wine))
    })
}

fn steam_exe(cfg: &Config) -> PathBuf {
    cfg.steam_root().join("steam.exe")
}

/// Ask Steam to quit.
pub fn quit_steam(cfg: &Config) {
    let _ = cfg;
    if WINDOWS {
        let _ = Command::new(steam_exe(cfg)).arg("-shutdown").spawn();
    } else if MACOS {
        let _ = Command::new("osascript").args(["-e", "quit app \"Steam\""]).spawn();
    } else {
        let _ = Command::new("steam").arg("-shutdown").spawn();
    }
}

/// How Steam-Fan starts Steam on Linux: closing Steam's window quits Steam, instead of hiding
/// it in the tray (where it keeps running, and Steam's library can't be updated). A
/// STEAM_FRAME_FORCE_CLOSE set by hand wins.
pub fn steam_env(c: &mut Command) -> &mut Command {
    if std::env::var_os("STEAM_FRAME_FORCE_CLOSE").is_none() {
        c.env("STEAM_FRAME_FORCE_CLOSE", "1");
    }
    c
}

/// Start Steam, detached from Steam-Fan; with a `steam://` address it does what that says once
/// it's up (start a game).
pub fn start_steam(cfg: &Config, url: Option<&str>) {
    if WINDOWS {
        let _ = Command::new(steam_exe(cfg)).args(url).spawn();
    } else if MACOS {
        let _ = Command::new("open").args(["-a", "Steam"]).args(url).spawn();
    } else if steam_env(Command::new("setsid").args(["-f", "steam"]).args(url)).spawn().is_err() {
        let _ = steam_env(Command::new("steam").args(url)).spawn();
    }
}

/// Start a program on its own: it keeps running when Steam-Fan ends, and on Windows no black
/// console window opens for it.
pub fn start_apart(program: &Path, args: &[&str]) -> std::io::Result<()> {
    let mut c = Command::new(program);
    c.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    let mut child = c.spawn()?;
    // (noticed when it ends: it would stay in the list of programs otherwise)
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Have Steam do what a `steam://` address says (start a game). On Windows Steam's own program is
/// asked: the address may belong to nothing there, and then nothing would happen.
pub fn ask_steam(cfg: &Config, url: &str) -> Result<()> {
    if !WINDOWS {
        open(url);
        return Ok(());
    }
    let exe = steam_exe(cfg);
    match Command::new(&exe).arg(url).spawn() {
        Ok(_) => Ok(()),
        Err(_) if !exe.is_file() => bail!("Steam wasn't found on this PC (looked for {}). Install Steam and sign in with your own account", exe.display()),
        Err(e) => bail!("Steam didn't start: {e}"),
    }
}

/// Why Windows games (Proton) can't get a graphics card right now, with the fix; None when one
/// can be used (or it can't be told). Proton gives games Direct3D through Vulkan (DXVK): with no
/// graphics card that has a working Vulkan driver, a 3D game stops with "a D3D11-compatible GPU
/// is required", or seems to hang behind its error box.
pub fn graphics_problem(cfg: &Config) -> Option<String> {
    if !LINUX {
        return None;
    }
    // set up by hand (another Vulkan driver, or Direct3D through OpenGL): not second-guessed
    let by_hand = ["VK_ICD_FILENAMES", "VK_DRIVER_FILES", "PROTON_USE_WINED3D"];
    if by_hand.iter().any(|k| std::env::var_os(k).is_some()) || cfg.windows_env.iter().any(|kv| by_hand.iter().any(|k| kv.trim_start().starts_with(k))) {
        return None;
    }
    graphics_problem_in(Path::new("/"), &home())
}

fn home() -> PathBuf {
    crate::config::home()
}

/// `graphics_problem`, with the system's folders under `root` (tests use a made-up one).
fn graphics_problem_in(root: &Path, home: &Path) -> Option<String> {
    let at = |p: &str| root.join(p.trim_start_matches('/'));
    // the graphics cards: PCI devices of class 0x03xxxx, by maker
    let mut cards = vec![];
    for e in std::fs::read_dir(at("/sys/bus/pci/devices")).ok()?.flatten() {
        let read = |f: &str| std::fs::read_to_string(e.path().join(f)).unwrap_or_default().trim().to_lowercase();
        if read("class").starts_with("0x03") {
            cards.push(read("vendor"));
        }
    }
    if cards.is_empty() {
        return None;
    }
    // the Vulkan drivers installed (their files say which maker's cards they drive)
    let mut icds: Vec<String> = vec![];
    for d in ["/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d", "/usr/local/share/vulkan/icd.d"].iter().map(|d| at(d)).chain([home.join(".local/share/vulkan/icd.d")]) {
        if let Ok(rd) = std::fs::read_dir(d) {
            icds.extend(rd.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()));
        }
    }
    let has = |w: &[&str]| icds.iter().any(|i| w.iter().any(|x| i.contains(x)));
    let loaded = |m: &str| at(&format!("/sys/module/{m}")).exists();
    const NVIDIA: &str = "0x10de";
    const INTEL: &str = "0x8086";
    const AMD: &str = "0x1002";
    let usable = cards.iter().any(|v| match v.as_str() {
        NVIDIA => (has(&["nvidia"]) && loaded("nvidia")) || (has(&["nouveau"]) && loaded("nouveau")),
        INTEL => has(&["intel"]),
        AMD => has(&["radeon", "amd"]),
        _ => true, // a maker this doesn't know: assume it works
    });
    if usable {
        return None;
    }
    let kernel = std::fs::read_to_string(at("/proc/sys/kernel/osrelease")).unwrap_or_default().trim().to_string();
    let pacman = at("/usr/bin/pacman").exists();
    let mut why = vec!["No graphics card can be used for 3D: Windows games get Direct3D through Vulkan, and no Vulkan driver works right now.".to_string()];
    let mut fix = vec![];
    // updated since it started: the running kernel's drivers are gone, a restart starts the new one
    let replaced = !kernel.is_empty() && at("/usr/lib/modules").is_dir() && !at(&format!("/usr/lib/modules/{kernel}")).exists();
    if replaced {
        why.push(format!("The system was updated since this PC started: the kernel it runs ({kernel}) has been replaced, so its graphics driver can't be loaded."));
        fix.push("Restart the PC (after the update has finished).".into());
    } else if cards.iter().any(|v| v == NVIDIA) && has(&["nvidia"]) && !loaded("nvidia") {
        // which kernels have the NVIDIA driver built
        let mut built: Vec<String> = std::fs::read_dir(at("/usr/lib/modules"))
            .map(|rd| rd.flatten().filter(|k| has_module(&k.path(), "nvidia")).map(|k| k.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        built.sort();
        if !built.contains(&kernel) {
            why.push(format!("The NVIDIA driver isn't built for the kernel this PC started with ({kernel}){}.", if built.is_empty() { String::new() } else { format!(", only for {}", built.join(", ")) }));
            if !built.is_empty() {
                fix.push(format!("Restart and pick {} in the boot menu, or", built.join(" or ")));
            }
            let dkms = std::fs::read_dir(at("/var/lib/dkms/nvidia")).ok().and_then(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|v| v.chars().next().map_or(false, |c| c.is_ascii_digit())));
            match dkms {
                Some(v) => fix.push(format!("build it for this kernel, then restart:  sudo dkms install nvidia/{v} -k {kernel}")),
                None => fix.push(format!("install the NVIDIA driver for this kernel ({kernel}), then restart")),
            }
        } else {
            why.push("The NVIDIA driver is installed but not loaded.".into());
            fix.push("Restart, or load it now:  sudo modprobe nvidia".into());
        }
    }
    if cards.iter().any(|v| v == INTEL) && !has(&["intel"]) {
        why.push("The Intel graphics has no Vulkan driver.".into());
        fix.push(if pacman { "For the Intel graphics (slower, but works):  sudo pacman -S vulkan-intel lib32-vulkan-intel".into() } else { "For the Intel graphics (slower, but works): install Mesa's Vulkan driver for Intel (vulkan-intel), 64- and 32-bit".into() });
    }
    if cards.iter().any(|v| v == AMD) && !has(&["radeon", "amd"]) {
        why.push("The AMD graphics has no Vulkan driver.".into());
        fix.push(if pacman { "sudo pacman -S vulkan-radeon lib32-vulkan-radeon".into() } else { "install Mesa's Vulkan driver for AMD (vulkan-radeon), 64- and 32-bit".into() });
    }
    let mut msg = why.join("\n");
    if !fix.is_empty() {
        msg.push_str("\n\nTo fix it:\n");
        msg.push_str(&fix.iter().map(|f| format!("  • {f}")).collect::<Vec<_>>().join("\n"));
    }
    Some(msg)
}

/// Is there a kernel module of this name (nvidia.ko, .ko.zst…) in a kernel's module folder?
/// Looked for where drivers from outside the kernel go (DKMS, packages), then in modules.dep:
/// the kernel's own thousands of modules aren't walked.
fn has_module(kernel_dir: &Path, name: &str) -> bool {
    fn find(dir: &Path, name: &str) -> bool {
        let Ok(rd) = std::fs::read_dir(dir) else { return false };
        rd.flatten().any(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            if e.file_type().map_or(false, |t| t.is_dir()) {
                find(&e.path(), name)
            } else {
                n == format!("{name}.ko") || n.starts_with(&format!("{name}.ko."))
            }
        })
    }
    ["updates", "extramodules", "extra", "misc", "kernel/drivers/video"].iter().any(|d| find(&kernel_dir.join(d), name))
        || std::fs::read_to_string(kernel_dir.join("modules.dep")).map_or(false, |t| t.lines().any(|l| {
            let file = l.split(':').next().unwrap_or("").rsplit('/').next().unwrap_or("");
            file == format!("{name}.ko") || file.starts_with(&format!("{name}.ko."))
        }))
}

/// Open a folder or web address with what the system uses for it.
pub fn open(target: &str) {
    let prog = if WINDOWS { "explorer" } else if MACOS { "open" } else { "xdg-open" };
    let _ = Command::new(prog).arg(target).spawn();
}

/// A desktop notification (best effort; nothing on Windows yet).
pub fn notify(title: &str, body: &str) {
    use std::process::Stdio;
    // tests don't pop up on the desktop
    if cfg!(test) {
        return;
    }
    if MACOS {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("display notification \"{}\" with title \"{}\"", esc(body), esc(title));
        let _ = Command::new("osascript").args(["-e", &script]).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    } else if LINUX {
        let _ = Command::new("notify-send")
            .args(["-a", "Steam-Fan", "-i", "steam", title, body])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// Wine on this Mac: CrossOver if it's installed (in a "Steam-Fan" bottle), else `wine`
/// (Homebrew's wine-stable or Gcenx's builds). The settings can name another.
pub fn wine(cfg: &Config) -> Vec<String> {
    if !cfg.wine.is_empty() {
        return cfg.wine.iter().map(|a| expand(a).to_string_lossy().into_owned()).collect();
    }
    let crossover = "/Applications/CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine";
    if MACOS && Path::new(crossover).exists() {
        return vec![crossover.into(), "--bottle".into(), "Steam-Fan".into()];
    }
    vec!["wine".into()]
}

/// The command that starts a game's program when Steam doesn't pass one: on Windows the
/// program itself, on macOS a Windows program through Wine. On Linux Steam passes Proton's
/// command (`%command%`), unless the settings name a Wine to use instead.
pub fn game_command(cfg: &Config, exe: &Path, platform: Platform) -> Result<Vec<String>> {
    let exe_s = exe.to_string_lossy().into_owned();
    match platform {
        Platform::Windows if WINDOWS => Ok(vec![exe_s]),
        Platform::Windows if MACOS || !cfg.wine.is_empty() => {
            let mut c = wine(cfg);
            c.push(exe_s);
            Ok(c)
        }
        Platform::Windows => bail!(
            "on Linux, Windows games start through Steam with Proton: press Play in Steam \
             (or name a Wine in Steam-Fan's settings to start them without Steam)"
        ),
        Platform::Linux if LINUX => Ok(vec![exe_s]),
        Platform::Mac if MACOS => Ok(mac_command(exe, &crate::config::data_dir().join("mac-apps"))),
        Platform::Mac => bail!("it's a Mac's program: {}", crate::programs::NONE_YET),
        Platform::Linux => bail!("it doesn't run on this computer: {}", crate::programs::NONE_YET),
        _ => Ok(vec![exe_s]),
    }
}

/// A Mac's program starts as it is. A disk image (`.dmg`) is opened first and the game in it copied
/// to `apps`, as one drags it to Applications; once, until the image is a newer one.
fn mac_command(program: &Path, apps: &Path) -> Vec<String> {
    const OPEN: &str = r#"
set -e
if [ ! -d "$2" ] || [ "$1" -nt "$2" ]; then
  m=$(mktemp -d)
  hdiutil attach -nobrowse -readonly -mountpoint "$m" "$1" >/dev/null
  trap 'hdiutil detach "$m" >/dev/null' EXIT
  for a in "$m"/*.app; do app=$a; break; done
  [ -d "$app" ] || { echo "there is no program in $1" >&2; exit 1; }
  rm -rf "$2.part"
  ditto "$app" "$2.part"
  rm -rf "$2"
  mv "$2.part" "$2"
  touch "$2"
  hdiutil detach "$m" >/dev/null
  trap - EXIT
fi
exec open -W -n "$2"
"#;
    let exe = program.to_string_lossy().into_owned();
    if !program.extension().is_some_and(|x| x.eq_ignore_ascii_case("dmg")) {
        return vec![exe];
    }
    let name = program.file_stem().unwrap_or_default().to_string_lossy();
    // (two games' images can be called the same)
    let app = apps.join(format!("{name} {:08x}.app", crc32fast::hash(exe.as_bytes())));
    vec!["/bin/sh".into(), "-c".into(), format!("mkdir -p {}\n{OPEN}", shell_quote(&apps.to_string_lossy())), "steam-fan".into(), exe, app.to_string_lossy().into_owned()]
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// A program or a script may be run: the server's lists don't say which files were. (Its own
/// tools too: a recomp brings a compiler and Python along.)
pub fn runnable(p: &Path) {
    #[cfg(unix)]
    {
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        let mut b = [0u8; 4];
        let n = std::fs::File::open(p).and_then(|mut f| f.read(&mut b)).unwrap_or(0);
        if b[..n].starts_with(b"\x7fELF") || b[..n].starts_with(b"#!") || crate::shelf::is_mac(p) {
            if let Ok(m) = std::fs::metadata(p) {
                if m.permissions().mode() & 0o111 == 0 {
                    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(m.permissions().mode() | 0o755));
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = p;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game in a disk image is copied out once, then started (with stand-ins for a Mac's tools).
    #[cfg(unix)]
    #[test]
    fn a_macs_disk_image_is_opened_once() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let (bin, log, apps) = (t.path().join("bin"), t.path().join("log"), t.path().join("my 'apps'"));
        std::fs::create_dir_all(&bin).unwrap();
        let tool = |name: &str, text: &str| {
            let p = bin.join(name);
            std::fs::write(&p, format!("#!/bin/sh\necho {name} >> '{}'\n{text}\n", log.display())).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        tool("hdiutil", r#"[ "$1" = attach ] || exit 0; mkdir -p "$5/Dash.app/Contents"; echo game > "$5/Dash.app/Contents/game""#);
        tool("ditto", r#"cp -r "$1" "$2""#);
        tool("open", r#"cat "$3/Contents/game""#);
        let image = t.path().join("Dash 1.0.dmg");
        std::fs::write(&image, "image").unwrap();
        let start = || {
            let c = mac_command(&image, &apps);
            let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
            let o = Command::new(&c[0]).args(&c[1..]).env("PATH", path).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&o.stdout), "game\n", "{}", String::from_utf8_lossy(&o.stderr));
        };
        start();
        start();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "hdiutil\nditto\nhdiutil\nopen\nopen\n");
        // a program starts as it is
        assert_eq!(mac_command(Path::new("/g/Dash.app/Contents/MacOS/dash"), &apps), ["/g/Dash.app/Contents/MacOS/dash"]);
    }

    /// This PC as it was: an RTX 2060 whose driver is built for the zen kernel only, started
    /// with the Arch kernel, and Intel graphics without a Vulkan driver.
    #[test]
    fn says_why_no_graphics_card_can_be_used() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        let w = |p: &str, text: &str| {
            let p = r.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        w("sys/bus/pci/devices/0000:00:02.0/class", "0x030000\n");
        w("sys/bus/pci/devices/0000:00:02.0/vendor", "0x8086\n");
        w("sys/bus/pci/devices/0000:01:00.0/class", "0x030000\n");
        w("sys/bus/pci/devices/0000:01:00.0/vendor", "0x10de\n");
        w("sys/bus/pci/devices/0000:01:00.1/class", "0x040300\n"); // its sound part
        w("sys/bus/pci/devices/0000:01:00.1/vendor", "0x10de\n");
        w("usr/share/vulkan/icd.d/nvidia_icd.json", "{}");
        w("proc/sys/kernel/osrelease", "7.3.6-arch1-2\n");
        w("usr/lib/modules/7.3.6-zen1-2-zen/updates/dkms/nvidia.ko.zst", "");
        w("usr/lib/modules/7.3.6-arch1-2/updates/dkms/gpu_unlock.ko.zst", "");
        std::fs::create_dir_all(r.join("var/lib/dkms/nvidia/620.85.02")).unwrap();
        w("usr/bin/pacman", "");
        let home = r.join("home");
        let msg = graphics_problem_in(r, &home).expect("nothing can draw 3D");
        assert!(msg.contains("isn't built for the kernel this PC started with (7.3.6-arch1-2), only for 7.3.6-zen1-2-zen"), "{msg}");
        assert!(msg.contains("sudo dkms install nvidia/620.85.02 -k 7.3.6-arch1-2"), "{msg}");
        assert!(msg.contains("pick 7.3.6-zen1-2-zen in the boot menu"), "{msg}");
        assert!(msg.contains("sudo pacman -S vulkan-intel lib32-vulkan-intel"), "{msg}");
        // started with the zen kernel: the driver is there once loaded
        std::fs::create_dir_all(r.join("sys/module/nvidia")).unwrap();
        assert_eq!(graphics_problem_in(r, &home), None);
        // or the Intel graphics has its Vulkan driver
        std::fs::remove_dir_all(r.join("sys/module/nvidia")).unwrap();
        w("usr/share/vulkan/icd.d/intel_icd.x86_64.json", "{}");
        assert_eq!(graphics_problem_in(r, &home), None);
        // a PC this can't read: no warning
        assert_eq!(graphics_problem_in(&r.join("nothing"), &home), None);
        // updated since it started (the running kernel's folder is gone): restart
        std::fs::remove_file(r.join("usr/share/vulkan/icd.d/intel_icd.x86_64.json")).unwrap();
        std::fs::remove_dir_all(r.join("usr/lib/modules/7.3.6-arch1-2")).unwrap();
        let msg = graphics_problem_in(r, &home).unwrap();
        assert!(msg.contains("updated since this PC started") && msg.contains("Restart the PC"), "{msg}");
    }

    #[test]
    fn this_system() {
        assert!(LINUX || WINDOWS || MACOS);
        assert!(exe_name("steam-fan").starts_with("steam-fan"));
        assert!(!default_steam_root().is_empty());
        // this test program itself is running
        assert!(processes().iter().any(|p| p.pid == std::process::id()));
    }

    #[test]
    fn commands_per_system() {
        let cfg = Config::default();
        let exe = Path::new("/games/Sonic/sonic.exe");
        let c = game_command(&cfg, exe, Platform::Windows);
        if LINUX {
            assert!(c.is_err(), "Linux uses Proton through Steam");
            let mut w = Config::default();
            w.wine = vec!["wine64".into()];
            assert_eq!(game_command(&w, exe, Platform::Windows).unwrap(), ["wine64", "/games/Sonic/sonic.exe"]);
        } else if MACOS {
            assert_eq!(c.unwrap().last().unwrap(), "/games/Sonic/sonic.exe");
        } else {
            assert_eq!(c.unwrap(), ["/games/Sonic/sonic.exe"]);
        }
    }
}
