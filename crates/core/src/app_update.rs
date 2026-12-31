//! Steam-Fan keeps itself up to date: it asks GitHub for the newest release of its own project,
//! downloads the file for the way it's installed here, checks it against GitHub's checksum and
//! gets it ready. Putting it in takes a moment and needs a new start, so that happens when
//! nothing is in the way: at the next start, when the window's button is pressed, or while
//! Steam-Fan sits in the tray with nothing to do (the app decides, see its `updates.rs`).
//!
//! How it's put in depends on what's here (`Way`):
//! - a folder with the programs (install.sh: `~/.local/bin`): `…_linux_x86_64.zip`, the programs
//!   are swapped one by one; a game that's running keeps its old one until it ends;
//! - an AppImage: the file is swapped;
//! - Windows, from `-setup.exe`: the new setup runs by itself (for this user, no questions) and
//!   starts Steam-Fan again; from the `.msi`: Windows asks for permission, so only on request;
//! - a Mac: the app in the `.dmg` takes the old one's place;
//! - a `.deb` or `.rpm`: the system's own, which needs the administrator: only said.
//!
//! Before a program is swapped, the new one is started once with `--version`: a release that
//! doesn't run on this PC (or isn't what it says) never replaces one that does.

use crate::config::data_dir;
use crate::github::Asset;
use crate::transfer::{Cancel, Progress};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// This Steam-Fan's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://api.github.com/repos/ZA0068/Steam-Fan/releases/latest";
/// Where a release's files are. Nothing else is downloaded.
const FILES: &str = "https://github.com/ZA0068/Steam-Fan/releases/download/";
/// Where to get it by hand.
pub const PAGE: &str = "https://github.com/ZA0068/Steam-Fan/releases/latest";
/// The programs in a folder of them. The server program is there for Settings > Update server.
const PROGRAMS: [&str; 3] = ["steam-fan", "steam-fan-server", "steam-fan-app"];
/// Tried this often by itself; then it's left to the person.
pub const TRIES: u32 = 2;

/// How Steam-Fan is installed here.
#[derive(Debug, Clone, PartialEq)]
pub enum Way {
    /// The programs in a folder of this user's.
    Programs(PathBuf),
    AppImage(PathBuf),
    /// Windows, `-setup.exe`: the folder it's in.
    Setup(PathBuf),
    /// Windows, `.msi`.
    Msi(PathBuf),
    /// `Steam-Fan.app`.
    Bundle(PathBuf),
    /// Can't be changed from here (a system package, a build in progress): why.
    ByHand(&'static str),
}

impl Way {
    /// What gets replaced: a prepared update is only for this.
    fn target(&self) -> String {
        match self {
            Way::Programs(p) | Way::AppImage(p) | Way::Setup(p) | Way::Msi(p) | Way::Bundle(p) => p.to_string_lossy().into_owned(),
            Way::ByHand(_) => String::new(),
        }
    }

    /// The end of the release file for it.
    fn file(&self) -> Option<&'static str> {
        let arm = std::env::consts::ARCH == "aarch64";
        match self {
            Way::Programs(_) if !arm => Some("_linux_x86_64.zip"),
            Way::AppImage(_) if !arm => Some("_amd64.AppImage"),
            Way::Setup(_) if !arm => Some("_x64-setup.exe"),
            Way::Msi(_) if !arm => Some("_x64_en-US.msi"),
            Way::Bundle(_) if arm => Some("_aarch64.dmg"),
            _ => None,
        }
    }

    /// The system asks for permission first: never by itself.
    pub fn asks(&self) -> bool {
        matches!(self, Way::Msi(_))
    }
}

pub fn way() -> Way {
    let Ok(exe) = std::env::current_exe() else { return Way::ByHand("Steam-Fan can't tell where it's installed") };
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    way_of(&exe, var("APPIMAGE"), var("APPDIR"))
}

fn way_of(exe: &Path, image: Option<PathBuf>, image_dir: Option<PathBuf>) -> Way {
    // (a program that was swapped while it runs is `… (deleted)`: only its folder counts)
    let Some(dir) = exe.parent() else { return Way::ByHand("Steam-Fan can't tell where it's installed") };
    // An AppImage's variables are handed on to whatever is started from it: they're
    // Steam-Fan's own only if this program is inside.
    if let (Some(image), Some(inside)) = (image, image_dir) {
        if exe.starts_with(&inside) {
            return if can_write(image.parent().unwrap_or(&image)) { Way::AppImage(image) } else { Way::ByHand("its AppImage is in a folder that can't be written to") };
        }
    }
    if let Some(app) = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")) {
        return if can_write(app.parent().unwrap_or(app)) { Way::Bundle(app.to_path_buf()) } else { Way::ByHand("Steam-Fan.app is in a folder that can't be written to: move it to Applications") };
    }
    let building = dir.file_name().is_some_and(|n| n == "release" || n == "debug") && dir.components().any(|c| c.as_os_str() == "target");
    if building {
        return Way::ByHand("this one was built from its code and isn't installed");
    }
    if cfg!(windows) {
        return if dir.join("uninstall.exe").is_file() { Way::Setup(dir.to_path_buf()) } else { Way::Msi(dir.to_path_buf()) };
    }
    if can_write(dir) { Way::Programs(dir.to_path_buf()) } else { Way::ByHand("it was installed as a system package") }
}

fn can_write(dir: &Path) -> bool {
    let p = dir.join(format!(".steam-fan-{}", std::process::id()));
    let ok = fs::write(&p, "").is_ok();
    let _ = fs::remove_file(&p);
    ok
}

/// `0.10.2` → [0, 10, 2]. None: not such a version (a test release's name).
fn numbers(v: &str) -> Option<Vec<u64>> {
    let n: Option<Vec<u64>> = v.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok()).collect();
    n.filter(|n| n.len() == 3)
}

fn newer(a: &str, than: &str) -> bool {
    matches!((numbers(a), numbers(than)), (Some(a), Some(b)) if a > b)
}

/// A newer release than this Steam-Fan.
#[derive(Debug, Clone, PartialEq)]
pub struct New {
    pub version: String,
    /// What's new in it.
    pub page: String,
    /// The file for this PC. None: not there yet (GitHub builds the systems one after the other),
    /// or none can be used here (`Way::ByHand`).
    pub file: Option<Asset>,
}

/// Tests ask a server on this PC instead of GitHub (`STEAM_FAN_RELEASES`); no other address is taken.
fn asked_at() -> (String, String) {
    match std::env::var("STEAM_FAN_RELEASES") {
        Ok(u) if u.starts_with("http://127.0.0.1:") => (format!("{u}/latest"), format!("{u}/")),
        _ => (RELEASES.into(), FILES.into()),
    }
}

/// Ask for the newest release. None: this is the newest.
pub fn look(way: &Way) -> Result<Option<New>> {
    let (url, files) = asked_at();
    let r = ureq::get(&url)
        .set("User-Agent", concat!("Steam-Fan/", env!("CARGO_PKG_VERSION")))
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20))
        .call();
    let r = match r {
        Ok(r) => r,
        Err(ureq::Error::Status(403 | 429, _)) => bail!("GitHub is limiting requests right now; try again in an hour"),
        Err(e) => return Err(crate::source::net_error(&url, e)),
    };
    newest(&r.into_json().context("GitHub's answer isn't JSON")?, way, VERSION, &files)
}

fn newest(release: &Value, way: &Way, here: &str, files: &str) -> Result<Option<New>> {
    let text = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let tag = text(release, "tag_name");
    if !newer(&tag, here) {
        return Ok(None);
    }
    let file = way.file().and_then(|end| {
        release.get("assets")?.as_array()?.iter().find_map(|a| {
            let (name, url) = (text(a, "name"), text(a, "browser_download_url"));
            // (while GitHub is still receiving a file it's in the list already)
            let there = a.get("state").and_then(|s| s.as_str()).map_or(true, |s| s == "uploaded");
            let sha256 = a.get("digest").and_then(|d| d.as_str()?.strip_prefix("sha256:")).map(str::to_lowercase)?;
            (there && name.ends_with(end) && !name.contains(['/', '\\']) && url.starts_with(files)).then(|| Asset {
                name,
                url,
                size: a.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
                tag: tag.clone(),
                sha256: Some(sha256),
            })
        })
    });
    let page = text(release, "html_url");
    let page = if page.starts_with("https://github.com/ZA0068/Steam-Fan/") { page } else { PAGE.to_string() };
    Ok(Some(New { version: tag.trim_start_matches('v').to_string(), page, file }))
}

// ---------------------------------------------------------------- getting it ready

fn dir() -> PathBuf {
    data_dir().join("update")
}

/// A downloaded and checked update, waiting to be put in (`update/ready.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Ready {
    pub version: String,
    pub page: String,
    /// What it replaces (`Way::target`).
    target: String,
    /// The downloaded file in `update/`, and its checksum.
    file: String,
    sha256: String,
    /// How often it was put in; it still being here means that didn't work.
    #[serde(default)]
    pub tries: u32,
}

impl Ready {
    fn note(&self) -> Result<()> {
        let p = dir().join("ready.json");
        let part = p.with_extension("part");
        fs::write(&part, serde_json::to_vec(self)?)?;
        fs::rename(&part, &p)?;
        Ok(())
    }
}

/// The update that waits to be put in here, if there is one.
pub fn ready(way: &Way) -> Option<Ready> {
    let r: Ready = serde_json::from_slice(&fs::read(dir().join("ready.json")).ok()?).ok()?;
    (newer(&r.version, VERSION) && r.target == way.target() && dir().join(&r.file).is_file()).then_some(r)
}

/// One Steam-Fan at a time gets an update ready or puts one in (the window, the terminal).
fn alone() -> Result<fs::File> {
    fs::create_dir_all(dir())?;
    let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(data_dir().join("update.lock"))?;
    if f.try_lock().is_err() {
        bail!("Steam-Fan is being updated already");
    }
    Ok(f)
}

fn empty(d: &Path) -> Result<()> {
    if d.exists() {
        fs::remove_dir_all(d).with_context(|| format!("cannot empty {}", d.display()))?;
    }
    fs::create_dir_all(d)?;
    Ok(())
}

/// Download a release's file, check it, unpack it and see that it runs here. Nothing that's
/// installed is touched.
pub fn prepare(way: &Way, new: &New, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Ready> {
    let _one = alone()?;
    if let Some(r) = ready(way).filter(|r| r.version == new.version) {
        return Ok(r);
    }
    let a = new.file.as_ref().with_context(|| format!("Steam-Fan {} has no file for this PC yet", new.version))?;
    let sum = a.sha256.clone().context("GitHub gave no checksum for it")?;
    empty(&dir())?;
    let got = crate::source::fetch_or(&a.url, &format!("Get it from {PAGE}"), cancel, cb)?;
    let file = dir().join(&a.name);
    let moved = fs::rename(&got, &file).or_else(|_| fs::copy(&got, &file).map(|_| ()));
    crate::source::downloads_dir_clean();
    moved?;
    if crate::integrity::hash_file(&file, cancel, &mut |_| {})? != sum {
        let _ = fs::remove_file(&file);
        bail!("{} didn't arrive whole: it doesn't match GitHub's checksum", a.name);
    }
    if let Err(e) = unpack(way, &file, &new.version) {
        let _ = fs::remove_dir_all(dir());
        return Err(e);
    }
    let r = Ready { version: new.version.clone(), page: new.page.clone(), target: way.target(), file: a.name.clone(), sha256: sum, tries: 0 };
    r.note()?;
    Ok(r)
}

/// Where the programs or the app are, unpacked.
fn unpacked() -> PathBuf {
    dir().join("new")
}

fn unpack(way: &Way, file: &Path, version: &str) -> Result<()> {
    match way {
        Way::Programs(_) => {
            let new = unpacked();
            fs::create_dir_all(&new)?;
            let mut z = zip::ZipArchive::new(fs::File::open(file)?).context("the update isn't a zip")?;
            for name in PROGRAMS {
                // only these, by name: whatever else is in it stays there
                let Ok(mut from) = z.by_name(name) else { continue };
                let to = new.join(name);
                std::io::copy(&mut from, &mut fs::File::create(&to)?)?;
                runnable(&to)?;
            }
            says_its(&new.join("steam-fan"), version)?;
            says_its(&new.join("steam-fan-app"), version)
        }
        Way::AppImage(_) => {
            runnable(file)?;
            says_its(file, version)
        }
        Way::Bundle(_) => {
            let at = dir().join("disk");
            fs::create_dir_all(&at)?;
            let (new, from) = (unpacked(), at.join("Steam-Fan.app"));
            tool(Command::new("hdiutil").args(["attach", "-nobrowse", "-readonly", "-mountpoint"]).arg(&at).arg(file))?;
            let copied = tool(Command::new("ditto").arg(&from).arg(new.join("Steam-Fan.app")));
            let _ = tool(Command::new("hdiutil").arg("detach").arg(&at));
            copied?;
            says_its(&new.join("Steam-Fan.app/Contents/MacOS/steam-fan-app"), version)
        }
        // a setup checks and unpacks itself
        Way::Setup(_) | Way::Msi(_) => Ok(()),
        Way::ByHand(why) => bail!("{why}"),
    }
}

fn tool(c: &mut Command) -> Result<()> {
    let name = c.get_program().to_string_lossy().into_owned();
    let out = c.stdin(Stdio::null()).output().with_context(|| format!("cannot start {name}"))?;
    if !out.status.success() {
        bail!("{name}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

fn runnable(p: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o755))?;
    }
    let _ = p;
    Ok(())
}

/// Start a program that was just written. (Another thread starting something at that moment
/// still holds the file open for a blink: "text file busy".)
fn start(c: &mut Command) -> std::io::Result<std::process::Child> {
    let mut n = 0;
    loop {
        match c.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && n < 20 => {
                n += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            r => return r,
        }
    }
}

/// The new program runs on this PC, and is the version it should be (`--version`).
fn says_its(program: &Path, version: &str) -> Result<()> {
    let name = program.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if !program.is_file() {
        bail!("the update has no {name} in it");
    }
    let mut c = Command::new(program);
    c.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for v in ["APPIMAGE", "APPDIR", "ARGV0"] {
        c.env_remove(v);
    }
    let mut child = start(&mut c).with_context(|| format!("the new {name} doesn't start on this PC"))?;
    let t0 = Instant::now();
    while child.try_wait()?.is_none() {
        if t0.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("the new {name} doesn't answer on this PC");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let out = child.wait_with_output()?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        bail!("the new {name} doesn't run on this PC: {}", why.lines().last().unwrap_or("it stopped right away"));
    }
    if said.split_whitespace().last() != Some(version) {
        bail!("the release says {version}, but its {name} says {said:?}");
    }
    Ok(())
}

// ---------------------------------------------------------------- putting it in

/// What stands in the way of a new start now. (A game that runs is watched by a Steam-Fan of its
/// own, which backs up its saves at the end. On Windows its file can't be replaced meanwhile.)
pub fn in_the_way() -> Option<String> {
    if let Some(g) = crate::into_steam::playing() {
        return Some(format!("{g} is being played"));
    }
    let me = std::process::id();
    let other = cfg!(windows) && crate::platform::processes().iter().any(|p| p.pid != me && p.name.eq_ignore_ascii_case("steam-fan.exe"));
    other.then(|| "Steam-Fan is busy with a game".to_string())
}

/// Another Steam-Fan was put in this one's place while it runs (install.sh, `steam-fan
/// self-update`): a new start is all it takes. Not while it's still being written.
pub fn replaced(way: &Way) -> bool {
    let Way::Programs(d) = way else { return false };
    let gone = fs::read_link("/proc/self/exe").is_ok_and(|p| p.to_string_lossy().ends_with(" (deleted)"));
    gone && settled(&d.join("steam-fan-app"))
}

fn settled(p: &Path) -> bool {
    let at = fs::metadata(p).and_then(|m| m.modified()).ok();
    at.and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(60))
}

/// Put the update in. Some: it's in, start that (with the arguments). None: a setup does it and
/// starts Steam-Fan itself; this one has to end now.
pub fn put_in(way: &Way, r: &Ready, args: &[String]) -> Result<Option<Command>> {
    let _one = alone()?;
    let file = dir().join(&r.file);
    if crate::integrity::hash_file(&file, &Cancel::default(), &mut |_| {})? != r.sha256 {
        let _ = fs::remove_dir_all(dir());
        bail!("the downloaded update was changed on this PC: it's downloaded again");
    }
    // counted first: one that breaks halfway isn't tried forever
    Ready { tries: r.tries + 1, ..r.clone() }.note()?;
    fs::write(data_dir().join("updated-from"), VERSION)?;
    match way {
        Way::Programs(to) => swap_programs(&unpacked(), to)?,
        Way::AppImage(to) => swap_file(&file, to)?,
        Way::Bundle(to) => swap_app(&unpacked().join("Steam-Fan.app"), to)?,
        Way::Setup(_) => {
            // /P: only shows how far it is, /S: nothing at all; /R: starts Steam-Fan after it
            let quiet = args.iter().any(|a| a == HIDDEN);
            let mut c = Command::new(&file);
            c.args([if quiet { "/S" } else { "/P" }, "/UPDATE", "/R"]);
            if quiet {
                c.args(["/ARGS", HIDDEN]);
            }
            start(&mut c).context("the setup doesn't start")?;
            return Ok(None);
        }
        Way::Msi(_) => {
            Command::new("msiexec").arg("/i").arg(&file).args(["/passive", "/norestart", "AUTOLAUNCHAPP=True"]).spawn().context("the setup doesn't start")?;
            return Ok(None);
        }
        Way::ByHand(why) => bail!("{why}"),
    }
    let _ = fs::remove_dir_all(dir());
    Ok(Some(start_command(way, args)))
}

/// Started without its window: it was in the tray, and goes back there.
pub const HIDDEN: &str = "--hidden";
/// Followed by a process: wait until that has ended (the Steam-Fan this one comes after).
pub const AFTER: &str = "--after";

/// How the Steam-Fan installed here is started.
pub fn start_command(way: &Way, args: &[String]) -> Command {
    let mut c = match way {
        Way::Programs(d) => Command::new(d.join("steam-fan-app")),
        Way::AppImage(p) => Command::new(p),
        Way::Bundle(p) => {
            let mut c = Command::new("open");
            c.arg("-n").arg(p).arg("--args");
            c
        }
        Way::Setup(d) | Way::Msi(d) => Command::new(d.join("steam-fan-app.exe")),
        Way::ByHand(_) => Command::new(std::env::current_exe().unwrap_or_else(|_| "steam-fan-app".into())),
    };
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c
}

/// Start it (this Steam-Fan ends right after).
pub fn start_new(c: &mut Command) -> Result<()> {
    start(c).map(|_| ()).context("the new Steam-Fan doesn't start: open it from the menu")
}

/// A new file right beside the old one: taking its place is then one step.
fn beside(to: &Path) -> PathBuf {
    to.with_file_name(format!(".{}.new", to.file_name().unwrap_or_default().to_string_lossy()))
}

fn stage(from: &Path, to: &Path) -> Result<PathBuf> {
    let part = beside(to);
    let done = fs::copy(from, &part).and_then(|_| fs::File::open(&part)?.sync_all()).map_err(anyhow::Error::from).and_then(|_| runnable(&part));
    if let Err(e) = done {
        let _ = fs::remove_file(&part);
        return Err(e).with_context(|| format!("cannot write to {}", to.parent().unwrap_or(to).display()));
    }
    Ok(part)
}

fn swap_file(from: &Path, to: &Path) -> Result<()> {
    let part = stage(from, to)?;
    fs::rename(&part, to).with_context(|| format!("cannot replace {}", to.display()))
}

/// All of them are written first (that's what can go wrong: no room), then they take their places.
fn swap_programs(from: &Path, to: &Path) -> Result<()> {
    let mut parts: Vec<(PathBuf, PathBuf)> = vec![];
    for name in PROGRAMS.iter().filter(|n| from.join(n).is_file()) {
        match stage(&from.join(name), &to.join(name)) {
            Ok(p) => parts.push((p, to.join(name))),
            Err(e) => {
                for (p, _) in &parts {
                    let _ = fs::remove_file(p);
                }
                return Err(e);
            }
        }
    }
    for (part, to) in &parts {
        fs::rename(part, to).with_context(|| format!("cannot replace {}", to.display()))?;
    }
    Ok(())
}

fn swap_app(from: &Path, to: &Path) -> Result<()> {
    let (new, old) = (beside(to), to.with_file_name(".Steam-Fan.app.old"));
    for p in [&new, &old] {
        if p.exists() {
            fs::remove_dir_all(p)?;
        }
    }
    tool(Command::new("ditto").arg(from).arg(&new))?;
    fs::rename(to, &old).with_context(|| format!("cannot replace {}", to.display()))?;
    if let Err(e) = fs::rename(&new, to) {
        // the old one back in its place
        let _ = fs::rename(&old, to);
        return Err(e).with_context(|| format!("cannot replace {}", to.display()));
    }
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

/// The version before, once, at the first start after an update. What the update left is cleared away.
pub fn just_updated() -> Option<String> {
    let p = data_dir().join("updated-from");
    let was = fs::read_to_string(&p).ok()?;
    if !newer(VERSION, &was) {
        return None;
    }
    let _ = fs::remove_file(&p);
    let _ = fs::remove_dir_all(dir());
    Some(was)
}

#[cfg(test)]
mod tests;
