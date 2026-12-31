//! Files from your own console that some emulators need before games start: Switch keys and
//! firmware (Ryujinx), a PS2 or PS1 BIOS (PCSX2, DuckStation), and keys for encrypted Wii U and
//! 3DS dumps (Cemu, Azahar). A PS3 firmware is installed by RPCS3 itself, on a PC.
//!
//! You pick a file, a zip or a folder; Steam-Fan takes the right files out of it and puts them
//! where the emulator looks, in the emulator's folder on the shelf, for each system it's kept for
//! (`emulators/<id>/data-linux/…`, `data-windows/…`). Each PC gets them with the emulator's
//! settings and saves the next time it plays. Nothing is downloaded: only the files you pick.
//!
//! Switch keys and firmware are put in place the way Ryujinx's own Install Keys and Install
//! Firmware do it: `system/prod.keys`, and each firmware `.nca` as `bis/system/Contents/registered/<name>.nca/00`.

use crate::config::Config;
use crate::emulators::{self, Def};
use crate::transfer::Cancel;
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    SwitchKeys,
    SwitchFirmware,
    Ps2Bios,
    Ps1Bios,
    WiiUKeys,
    N3dsKeys,
    /// installed by the emulator itself: `install_ps3_firmware` has it do that
    Ps3Firmware,
}

/// A kind of file an emulator needs (or can use).
pub struct Need {
    pub emulator: &'static str,
    pub kind: &'static str,
    pub label: &'static str,
    /// games don't start without it
    pub needed: bool,
    /// what to pick
    pub hint: &'static str,
    /// Steam-Fan can put it in place (otherwise the emulator does it)
    pub addable: bool,
    k: Kind,
}

pub const NEEDS: &[Need] = &[
    Need {
        emulator: "ryujinx",
        kind: "keys",
        label: "Keys",
        needed: true,
        hint: "prod.keys and title.keys from your Switch: the .keys file, or a zip or folder with them",
        addable: true,
        k: Kind::SwitchKeys,
    },
    Need {
        emulator: "ryujinx",
        kind: "firmware",
        label: "Firmware",
        needed: true,
        hint: "the firmware from your Switch: its zip, or the folder of .nca files. Not newer than the keys",
        addable: true,
        k: Kind::SwitchFirmware,
    },
    Need { emulator: "pcsx2", kind: "bios", label: "BIOS", needed: true, hint: "the BIOS from your PS2: a .bin file of 4 MB, or a zip with it", addable: true, k: Kind::Ps2Bios },
    Need { emulator: "duckstation", kind: "bios", label: "BIOS", needed: true, hint: "the BIOS from your PS1: a .bin file of 512 KB, or a zip with it", addable: true, k: Kind::Ps1Bios },
    Need {
        emulator: "rpcs3",
        kind: "firmware",
        label: "Firmware",
        needed: true,
        hint: "Sony's free PS3UPDAT.PUP: install it in RPCS3 (File > Install Firmware). Steam-Fan carries it to every Linux PC",
        addable: false,
        k: Kind::Ps3Firmware,
    },
    Need {
        emulator: "cemu",
        kind: "keys",
        label: "keys.txt",
        needed: false,
        hint: "only for .wud/.wux dumps; unpacked games (code, content, meta) don't need it",
        addable: true,
        k: Kind::WiiUKeys,
    },
    Need { emulator: "azahar", kind: "keys", label: "aes_keys.txt", needed: false, hint: "only for encrypted games; decrypted ones don't need it", addable: true, k: Kind::N3dsKeys },
];

impl Need {
    /// Its name inside a sentence: "keys", "firmware", "BIOS", "keys.txt".
    pub fn in_text(&self) -> String {
        if self.label.contains('.') || self.label.chars().all(|c| c.is_ascii_uppercase()) {
            self.label.to_string()
        } else {
            self.label.to_lowercase()
        }
    }
}

pub fn need(emulator: &str, kind: &str) -> Option<&'static Need> {
    NEEDS.iter().find(|n| n.emulator == emulator && n.kind == kind)
}

/// Ryujinx's own folder inside its data folder: `Ryujinx` (what the AppImage makes) or
/// `.config/Ryujinx`; on Windows its `portable` folder is the data folder.
fn ryujinx_base(data: &Path, os: &str) -> PathBuf {
    if os == "windows" {
        return data.to_path_buf();
    }
    let xdg = data.join(".config/Ryujinx");
    if xdg.is_dir() && !data.join("Ryujinx").is_dir() {
        xdg
    } else {
        data.join("Ryujinx")
    }
}

/// Where a kind of file goes in an emulator's data folder (`data`) for a system.
fn folder(n: &Need, data: &Path, os: &str) -> Option<PathBuf> {
    let win = os == "windows";
    Some(match n.k {
        Kind::SwitchKeys => ryujinx_base(data, os).join("system"),
        Kind::SwitchFirmware => ryujinx_base(data, os).join("bis/system/Contents/registered"),
        // the AppImage keeps its things in its .home folder: the same places as in a home folder
        Kind::Ps2Bios => data.join(if win { "bios" } else { ".config/PCSX2/bios" }),
        Kind::Ps1Bios => data.join(if win { "bios" } else { ".local/share/duckstation/bios" }),
        Kind::WiiUKeys => if win { data.to_path_buf() } else { data.join(".local/share/Cemu") },
        Kind::N3dsKeys => data.join(if win { "sysdata" } else { ".local/share/azahar-emu/sysdata" }),
        Kind::Ps3Firmware => {
            if win {
                return None;
            }
            data.join(".config/rpcs3/dev_flash")
        }
    })
}

/// The systems an emulator is kept for, with where this kind of file goes.
fn places(cfg: &Config, d: &Def, n: &Need) -> Vec<(&'static str, PathBuf)> {
    // (a guest's own are for its PC alone)
    let builds = d.builds.iter().filter(|b| !cfg.own || b.os == emulators::this_os());
    builds.filter_map(|b| Some((b.os, folder(n, &emulators::shelf_data(cfg, d.id, b.os), b.os)?))).collect()
}

/// Is this one of them: a file of an emulator's data on the shelf (`rel`: its path in there) that
/// games need to start? Everything else in there is somebody's saves and settings.
pub fn is_one(cfg: &Config, emulator: &str, os: &str, rel: &str) -> bool {
    let data = emulators::shelf_data(cfg, emulator, os);
    let rel = Path::new(rel);
    if !rel.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return false;
    }
    let file = data.join(rel);
    NEEDS.iter().filter(|n| n.emulator == emulator).any(|n| {
        let Some(inside) = folder(n, &data, os).and_then(|d| file.strip_prefix(d).ok().map(Path::to_path_buf)) else { return false };
        match n.k {
            // whole folders
            Kind::SwitchFirmware | Kind::Ps3Firmware => true,
            // files by name, next to others
            _ => inside.components().count() == 1 && named(n, &inside.to_string_lossy()),
        }
    })
}

/// What the shelf has of a kind of file.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
pub struct Have {
    pub emulator: String,
    pub kind: String,
    pub label: String,
    pub needed: bool,
    pub hint: String,
    pub addable: bool,
    /// the files there (keys, BIOS); for firmware, how many parts
    pub files: Vec<String>,
    pub count: usize,
}

/// What each emulator has of the files it needs, on the shelf.
pub fn state(cfg: &Config) -> Vec<Have> {
    NEEDS
        .iter()
        .filter_map(|n| {
            let d = emulators::def(n.emulator)?;
            // the first system that has some
            let found = places(cfg, d, n).into_iter().map(|(_, dir)| present(n, &dir)).find(|f| !f.is_empty()).unwrap_or_default();
            let count = found.len();
            let files = if matches!(n.k, Kind::SwitchFirmware | Kind::Ps3Firmware) { vec![] } else { found };
            Some(Have { emulator: n.emulator.into(), kind: n.kind.into(), label: n.label.into(), needed: n.needed, hint: n.hint.into(), addable: n.addable, files, count })
        })
        .collect()
}

fn present(n: &Need, dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| named(n, name) && (n.k != Kind::SwitchFirmware || dir.join(name).join("00").is_file()))
        .collect();
    v.sort();
    v
}

/// Has this kind of file such a name?
fn named(n: &Need, name: &str) -> bool {
    let low = name.to_lowercase();
    match n.k {
        Kind::SwitchKeys => low.ends_with(".keys"),
        Kind::SwitchFirmware => low.ends_with(".nca"),
        Kind::Ps2Bios | Kind::Ps1Bios => low.ends_with(".bin") || low.ends_with(".rom0"),
        Kind::WiiUKeys => low == "keys.txt",
        Kind::N3dsKeys => low == "aes_keys.txt",
        // a firmware installed: its system modules are there
        Kind::Ps3Firmware => low == "vsh",
    }
}

// ---------------------------------------------------------------- adding

/// One file found in what was picked: its name (a firmware part's name: `<id>.nca`) and where it is.
struct Found {
    name: String,
    path: PathBuf,
}

/// Put what's needed from `source` (a file, an archive or a folder) in place for an emulator,
/// on the shelf. Returns what was added.
pub fn add(cfg: &Config, emulator: &str, kind: &str, source: &Path, cancel: &Cancel) -> Result<String> {
    let n = need(emulator, kind).with_context(|| format!("{emulator} needs no {kind}"))?;
    let d = emulators::def(emulator).with_context(|| format!("no emulator called {emulator}"))?;
    if !n.addable {
        bail!("{}: {}", d.name, n.hint);
    }
    let (root, unpacked) = open_source(source, cancel)?;
    let r = put(cfg, d, n, &root, source, cancel);
    // the unpacked folder goes with it
    drop(unpacked);
    r
}

/// What was picked, ready to look through: an archive is unpacked first.
fn open_source(source: &Path, cancel: &Cancel) -> Result<(PathBuf, Option<Temp>)> {
    let low = source.to_string_lossy().to_lowercase();
    Ok(if source.is_dir() {
        (source.to_path_buf(), None)
    } else if low.ends_with(".zip") {
        let dir = Scratch::new()?;
        unzip(source, &dir.0)?;
        (dir.0.clone(), Some(Temp::Dir(dir)))
    } else if crate::import::is_archive(source) {
        let u = crate::import::unpack_with(source, cancel, &mut |_| {})?;
        (u.root.clone(), Some(Temp::Import(u)))
    } else if source.is_file() {
        (source.to_path_buf(), None)
    } else {
        bail!("{} isn't there", source.display());
    })
}

// ---------------------------------------------------------------- PS3 firmware

/// The first RPCS3 that installs a firmware without its window and questions.
const RPCS3_ALONE: &str = "0.0.41";

/// The rows as this PC can act on them: RPCS3 installs its firmware itself, so a PC that can run
/// the shelf's RPCS3 has it do that (a server can't).
pub fn on_this_pc(mut rows: Vec<Have>) -> Vec<Have> {
    if emulators::this_os() == "linux" {
        for h in rows.iter_mut().filter(|h| installed_by_emulator(&h.emulator, &h.kind)) {
            h.addable = true;
            h.hint = "Sony's free PS3UPDAT.PUP, from the PS3 system update page on playstation.com. RPCS3 installs it on this PC, and every Linux PC gets it".into();
            if crate::remote::guest_token() {
                h.hint = h.hint.replace(", and every Linux PC gets it", "");
            }
        }
    }
    rows
}

/// What a guest has: the shelf's, and the ones it added on its own PC.
pub fn with_mine(cfg: &Config, mut rows: Vec<Have>) -> Vec<Have> {
    if cfg.guest() {
        let mine = state(&cfg.mine());
        if rows.is_empty() {
            rows = mine.clone();
        }
        for h in &mut rows {
            if let Some(m) = mine.iter().find(|m| m.count > 0 && m.emulator == h.emulator && m.kind == h.kind) {
                h.files = m.files.clone();
                h.count = m.count;
            }
            // (a PS3 firmware is only in RPCS3 itself)
            if h.count == 0 && installed_by_emulator(&h.emulator, &h.kind) {
                let home = emulators::def(&h.emulator).and_then(|d| emulators::here(cfg, d)).and_then(|r| r.data.first().map(|d| d.0.clone()));
                h.count = home.is_some_and(|p| ps3_installed(&p.join(".config/rpcs3/dev_flash")).is_some()) as usize;
            }
        }
    }
    rows
}

/// Files the emulator puts in place itself (`install_ps3_firmware`), not `add`.
pub fn installed_by_emulator(emulator: &str, kind: &str) -> bool {
    need(emulator, kind).is_some_and(|n| n.k == Kind::Ps3Firmware)
}

/// The version of a PS3 firmware file ("4.93"), after a look at whether it's whole.
fn pup_version(path: &Path) -> Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let name = name_of(path);
    let not_one = || format!("{name} isn't a PS3 firmware (Sony's file is PS3UPDAT.PUP)");
    let mut f = fs::File::open(path).with_context(|| format!("opening {name}"))?;
    // "SCEUF", then big numbers: … how many files, how long the header is, how long the rest is
    let mut head = [0u8; 48];
    f.read_exact(&mut head).with_context(not_one)?;
    if &head[..8] != b"SCEUF\0\0\0" {
        bail!("{}", not_one());
    }
    let num = |b: &[u8], at: usize| u64::from_be_bytes(b[at..at + 8].try_into().unwrap());
    let (count, header, data) = (num(&head, 24), num(&head, 32), num(&head, 40));
    let (have, whole) = (size(path), header.saturating_add(data));
    if have < whole {
        bail!("{name} is incomplete ({} of {}): download it again", human(have), human(whole));
    }
    // each file: its number, where it is, how long; 0x100 is the version
    let mut entry = [0u8; 32];
    for _ in 0..count.min(64) {
        f.read_exact(&mut entry).with_context(not_one)?;
        if num(&entry, 0) == 0x100 {
            let mut text = String::new();
            f.seek(SeekFrom::Start(num(&entry, 8)))?;
            (&mut f).take(num(&entry, 16).min(64)).read_to_string(&mut text).with_context(not_one)?;
            let v = text.lines().next().unwrap_or("").trim().to_string();
            if v.starts_with(|c: char| c.is_ascii_digit()) {
                return Ok(v);
            }
        }
    }
    bail!("{}", not_one())
}

/// The firmware version installed in a `dev_flash` folder: `release:04.9300:` → 4.93.
fn ps3_installed(dev_flash: &Path) -> Option<String> {
    let text = fs::read_to_string(dev_flash.join("vsh/etc/version.txt")).ok()?;
    let v = text.lines().find_map(|l| l.strip_prefix("release:"))?.split(':').next()?.trim().to_string();
    let (a, b) = v.split_once('.')?;
    let a = a.trim_start_matches('0');
    Some(format!("{}.{}", if a.is_empty() { "0" } else { a }, b.get(..2).unwrap_or(b)))
}

/// Install a PS3 firmware: the shelf's RPCS3 does it on this PC, without a window, and the
/// result goes to the shelf with its other data, for every Linux PC.
pub fn install_ps3_firmware(cfg: &Config, source: &Path, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&crate::transfer::Progress)) -> Result<String> {
    if emulators::this_os() != "linux" {
        bail!("on this system, install it in RPCS3 itself: File > Install Firmware");
    }
    if !cfg.shelf_online() && !cfg.guest() {
        bail!("the shelf isn't reachable, so the firmware wouldn't reach it: try again when it is");
    }
    let d = emulators::def("rpcs3").context("RPCS3 isn't known")?;
    let (root, _unpacked) = open_source(source, cancel)?;
    let pup = if root.is_file() {
        root
    } else {
        let mut pups: Vec<PathBuf> = files_in(&root).into_iter().filter(|p| is_ext(p, &["pup"])).collect();
        match pups.len() {
            0 => bail!("there's no PS3UPDAT.PUP in {}", name_of(source)),
            1 => pups.remove(0),
            _ => bail!("{} has more than one .PUP file: pick the one you want", name_of(source)),
        }
    };
    let version = pup_version(&pup)?;
    let pup = pup.canonicalize()?;

    let ready = emulators::prepare(cfg, d, cancel, status, cb)?;
    let Some((home, _)) = ready.data.first().cloned() else {
        bail!("get RPCS3 first (Get, in the list above): the firmware goes with it");
    };
    let have = emulators::version_in_name(&name_of(Path::new(&ready.command[0])));
    if let Some(v) = have.filter(|v| emulators::is_newer(RPCS3_ALONE, v) == Some(true)) {
        bail!("RPCS3 is {v}, too old to install a firmware by itself: update RPCS3 first (Check for updates, in the list above), then add the firmware again");
    }
    emulators::pull_data(cfg, d, &ready)?;

    status(&format!("RPCS3 is installing firmware {version}"));
    let dev_flash = home.join(".config/rpcs3/dev_flash");
    let started = std::time::SystemTime::now();
    let mut rpcs3 = std::process::Command::new(&ready.command[0]);
    emulators::own_home(&mut rpcs3, &ready);
    let mut child = rpcs3
        .args(["--headless", "--installfw"])
        .arg(&pup)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("RPCS3 didn't start")?;
    let code = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            bail!("stopped");
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    // it ends the same way whether that worked or not: what's there now, and its log, say so
    if let Some(why) = rpcs3_said(&home, started) {
        bail!("RPCS3 couldn't install it: {why}");
    }
    match ps3_installed(&dev_flash) {
        Some(v) if v == version => {}
        Some(v) => bail!("RPCS3 still has firmware {v}, not {version}: install it in RPCS3 itself (File > Install Firmware)"),
        None => bail!("RPCS3 ended ({code}) without installing it: install it in RPCS3 itself (File > Install Firmware)"),
    }
    // the files keep Sony's dates: as new now, they replace an earlier firmware's everywhere
    let now = std::time::SystemTime::now();
    for f in walkdir::WalkDir::new(&dev_flash).into_iter().flatten().filter(|e| e.file_type().is_file()) {
        if let Ok(f) = fs::File::options().write(true).open(f.path()) {
            let _ = f.set_modified(now);
        }
    }
    if cfg.guest() {
        return Ok(format!("PS3 firmware {version} is in RPCS3 on this PC"));
    }
    status("putting it on the shelf");
    emulators::push_data(cfg, d, &ready)?;
    Ok(format!("PS3 firmware {version} is on the shelf: each Linux PC gets it the next time it plays"))
}

/// Why RPCS3 couldn't install a firmware, from the log it wrote since `since`.
fn rpcs3_said(home: &Path, since: std::time::SystemTime) -> Option<String> {
    let log = [".cache/rpcs3/RPCS3.log", ".config/rpcs3/RPCS3.log"].iter().map(|p| home.join(p)).find(|p| p.is_file())?;
    // (a log's date can be a moment before the clock's)
    if fs::metadata(&log).and_then(|m| m.modified()).ok()? + std::time::Duration::from_secs(2) < since {
        return None;
    }
    let text = String::from_utf8_lossy(&fs::read(&log).ok()?).into_owned();
    ["Error while installing firmware: ", "Error opening PUP file "].iter().find_map(|m| {
        let at = text.find(m)?;
        let line = text[at..].lines().next()?;
        Some(line.strip_prefix("Error while installing firmware: ").unwrap_or(line).trim_end_matches('.').to_string())
    })
}

enum Temp {
    Dir(#[allow(dead_code)] Scratch),
    Import(#[allow(dead_code)] crate::import::Unpacked),
}

/// A folder to unpack into, gone when done.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let d = dirs::cache_dir()
            .unwrap_or_else(|| crate::config::home().join(".cache"))
            .join("steam-fan/system-files")
            .join(format!("{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d)?;
        Ok(Scratch(d))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A zip's files into `dest`, under their own names (nothing outside `dest`).
fn unzip(zip: &Path, dest: &Path) -> Result<()> {
    let mut a = zip::ZipArchive::new(fs::File::open(zip)?).with_context(|| format!("{} isn't a zip that can be read", zip.display()))?;
    for i in 0..a.len() {
        let mut f = a.by_index(i)?;
        let Some(rel) = f.enclosed_name() else { continue };
        let out = dest.join(rel);
        if f.is_dir() {
            fs::create_dir_all(&out)?;
        } else {
            fs::create_dir_all(out.parent().unwrap())?;
            std::io::copy(&mut f, &mut fs::File::create(&out)?)?;
        }
    }
    Ok(())
}

/// Every file in what was picked (a few folders deep).
fn files_in(root: &Path) -> Vec<PathBuf> {
    if root.is_file() {
        return vec![root.to_path_buf()];
    }
    walkdir::WalkDir::new(root).max_depth(6).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect()
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn size(p: &Path) -> u64 {
    fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// Every line `name = hex` (prod.keys) or `<32 hex> = <32 hex>` (title.keys); blank lines aside.
fn keys_file_ok(path: &Path, title: bool) -> bool {
    let Ok(text) = fs::read_to_string(path) else { return false };
    let hex = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit());
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty()).peekable();
    lines.peek().is_some()
        && lines.all(|l| match l.split_once('=') {
            Some((k, v)) => {
                let (k, v) = (k.trim(), v.trim());
                hex(v) && if title { k.len() == 32 && hex(k) && v.len() == 32 } else { !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') }
            }
            None => false,
        })
}

/// The files of the kind wanted, checked, out of what was picked.
fn pick(n: &Need, root: &Path, source: &Path) -> Result<Vec<Found>> {
    let all = files_in(root);
    let shown = name_of(source);
    let found: Vec<Found> = match n.k {
        Kind::SwitchKeys => {
            let mut v = vec![];
            for p in all.iter().filter(|p| ["prod.keys", "title.keys", "console.keys", "dev.keys"].contains(&name_of(p).to_lowercase().as_str())) {
                let name = name_of(p).to_lowercase();
                if !keys_file_ok(p, name == "title.keys") {
                    bail!("{} isn't a keys file (each line should be: name = hex)", name_of(p));
                }
                // two different prod.keys (for different firmware versions): which one is for you
                if let Some(other) = v.iter().find(|f: &&Found| f.name == name) {
                    if fs::read(&other.path)? != fs::read(p)? {
                        bail!("{shown} has more than one {name}: pick the one you want (a .keys file or its folder)");
                    }
                    continue;
                }
                v.push(Found { name, path: p.clone() });
            }
            if !v.iter().any(|f| f.name == "prod.keys") {
                bail!("there's no prod.keys in {shown}: Ryujinx needs prod.keys (title.keys too, if you have it)");
            }
            v
        }
        Kind::SwitchFirmware => {
            // a part is <id>.nca, or a folder <id>.nca holding 00 (a part kept in pieces);
            // `.cnmt` comes out of the name, as Ryujinx does
            let part = |name: &str| name.replace(".cnmt", "");
            let mut v: Vec<Found> = vec![];
            for p in &all {
                let name = name_of(p);
                let (n, path) = if name.to_lowercase().ends_with(".nca") {
                    (part(&name), p.clone())
                } else if name == "00" && p.parent().is_some_and(|d| name_of(d).to_lowercase().ends_with(".nca")) {
                    (part(&name_of(p.parent().unwrap())), p.clone())
                } else {
                    continue;
                };
                if !v.iter().any(|f| f.name == n) {
                    v.push(Found { name: n, path });
                }
            }
            if v.len() < 20 {
                bail!(
                    "{shown} isn't a Switch firmware: it has {} .nca file{} (a firmware has a few hundred). Pick the firmware's zip or folder",
                    v.len(),
                    if v.len() == 1 { "" } else { "s" }
                );
            }
            v
        }
        Kind::Ps2Bios => {
            // 4 MB; newer models up to 8. Its companion files (the same name, .nvm, .mec…) go along
            let main: Vec<&PathBuf> = all.iter().filter(|p| is_ext(p, &["bin", "rom0"]) && (3_900_000..=8_500_000).contains(&size(p))).collect();
            if main.is_empty() {
                bail!("there's no PS2 BIOS in {shown}: a PS2 BIOS is a .bin file of 4 MB{}", bios_sizes(&all));
            }
            let stems: Vec<String> = main.iter().map(|p| stem(p)).collect();
            all.iter()
                .filter(|p| main.contains(p) || (is_ext(p, &["nvm", "mec", "rom1", "rom2", "erom"]) && stems.contains(&stem(p))))
                .map(|p| Found { name: name_of(p), path: p.clone() })
                .collect()
        }
        Kind::Ps1Bios => {
            let v: Vec<Found> = all.iter().filter(|p| is_ext(p, &["bin"]) && size(p) == 512 * 1024).map(|p| Found { name: name_of(p), path: p.clone() }).collect();
            if v.is_empty() {
                let ps2 = all.iter().any(|p| is_ext(p, &["bin"]) && (3_900_000..=8_500_000).contains(&size(p)));
                bail!(
                    "there's no PS1 BIOS in {shown}: a PS1 BIOS is a .bin file of 512 KB{}",
                    if ps2 { " (this one is 4 MB: a PS2 BIOS, for PCSX2)".to_string() } else { bios_sizes(&all) }
                );
            }
            v
        }
        Kind::WiiUKeys => {
            let hex_line = |l: &str| l.trim().chars().take(32).filter(|c| c.is_ascii_hexdigit()).count() == 32;
            let p = all
                .iter()
                .filter(|p| is_ext(p, &["txt"]))
                .find(|p| fs::read_to_string(p).is_ok_and(|t| t.lines().any(hex_line)))
                .with_context(|| format!("there's no keys.txt in {shown}: Cemu's keys.txt has one key (32 letters and digits) per line"))?;
            vec![Found { name: "keys.txt".into(), path: p.clone() }]
        }
        Kind::N3dsKeys => {
            let p = all
                .iter()
                .find(|p| name_of(p).eq_ignore_ascii_case("aes_keys.txt"))
                .with_context(|| format!("there's no aes_keys.txt in {shown}"))?;
            vec![Found { name: "aes_keys.txt".into(), path: p.clone() }]
        }
        Kind::Ps3Firmware => unreachable!(),
    };
    Ok(found)
}

fn is_ext(p: &Path, exts: &[&str]) -> bool {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).is_some_and(|e| exts.contains(&e.as_str()))
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// The .bin files it has, with their sizes, to say why none fits.
fn bios_sizes(all: &[PathBuf]) -> String {
    let bins: Vec<String> = all.iter().filter(|p| is_ext(p, &["bin"])).take(3).map(|p| format!("{} is {}", name_of(p), human(size(p)))).collect();
    if bins.is_empty() {
        String::new()
    } else {
        format!(" ({})", bins.join(", "))
    }
}

fn human(b: u64) -> String {
    if b >= 1 << 20 {
        format!("{:.1} MB", b as f64 / (1 << 20) as f64)
    } else {
        format!("{} KB", b.div_ceil(1024))
    }
}

fn put(cfg: &Config, d: &Def, n: &Need, root: &Path, source: &Path, cancel: &Cancel) -> Result<String> {
    let found = pick(n, root, source)?;
    let places = places(cfg, d, n);
    if places.is_empty() {
        bail!("Steam-Fan doesn't know where {} keeps it", d.name);
    }
    for (_, dir) in &places {
        if cancel.is_cancelled() {
            bail!("stopped");
        }
        if n.k == Kind::SwitchFirmware {
            // a firmware replaces the one before, whole (as Ryujinx's Install Firmware does)
            let new = dir.with_file_name("registered.new");
            let _ = fs::remove_dir_all(&new);
            for f in &found {
                fs::create_dir_all(new.join(&f.name))?;
                fs::copy(&f.path, new.join(&f.name).join("00")).with_context(|| format!("copying {}", f.name))?;
            }
            if dir.exists() {
                fs::remove_dir_all(dir)?;
            }
            fs::rename(&new, dir)?;
        } else {
            fs::create_dir_all(dir)?;
            for f in &found {
                fs::copy(&f.path, dir.join(&f.name)).with_context(|| format!("copying {}", f.name))?;
            }
        }
    }
    let label = |os: &'static str| match os {
        "linux" => "Linux",
        "windows" => "Windows",
        "macos" => "macOS",
        o => o,
    };
    let mut systems: Vec<&str> = places.iter().map(|(os, _)| label(os)).collect();
    systems.dedup();
    let mut names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
    names.sort_by_key(|n| (*n != "prod.keys", n.to_lowercase()));
    let (what, many) = match n.k {
        Kind::SwitchFirmware => (format!("{}'s firmware ({} parts) is", d.name, found.len()), false),
        Kind::SwitchKeys => (format!("{}'s keys ({}) are", d.name, names.join(", ")), true),
        Kind::WiiUKeys | Kind::N3dsKeys => (format!("{}'s {} is", d.name, n.in_text()), false),
        _ => (format!("{}'s {} ({}) is", d.name, n.in_text(), names.join(", ")), false),
    };
    if cfg.own {
        return Ok(format!("{what} on this PC: {} gets {} the next time you play", d.name, if many { "them" } else { "it" }));
    }
    Ok(format!(
        "{what} on the shelf, for {}: each PC gets {} the next time it plays",
        systems.join(" and "),
        if many { "them" } else { "it" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Config) {
        let t = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();
        cfg.shelf = t.path().join("shelf").to_string_lossy().into_owned();
        fs::create_dir_all(cfg.shelf()).unwrap();
        (t, cfg)
    }

    #[test]
    fn switch_keys_go_where_ryujinx_looks() {
        let (t, cfg) = setup();
        let pick = t.path().join("Keys v1");
        fs::create_dir_all(&pick).unwrap();
        fs::write(pick.join("prod.keys"), "header_key = 00aa\nkey_area_key_application_00 = 11bb\n\n").unwrap();
        fs::write(pick.join("title.keys"), format!("{} = {}\n", "0".repeat(32), "f".repeat(32))).unwrap();
        fs::write(pick.join("readme.txt"), "x").unwrap();
        // as a zip, the way it's usually given
        let zip = t.path().join("keys.zip");
        crate::remote::zip_folder(&pick, &zip).unwrap();
        let msg = add(&cfg, "ryujinx", "keys", &zip, &Cancel::default()).unwrap();
        assert!(msg.contains("prod.keys, title.keys") && msg.contains("Linux and Windows"), "{msg}");
        let linux = cfg.shelf().join("emulators/ryujinx/data-linux/Ryujinx/system");
        assert!(linux.join("prod.keys").is_file() && linux.join("title.keys").is_file());
        assert!(!linux.join("readme.txt").exists());
        assert!(cfg.shelf().join("emulators/ryujinx/data-windows/system/prod.keys").is_file(), "Windows: its portable folder");
        let s = state(&cfg);
        let k = s.iter().find(|h| h.emulator == "ryujinx" && h.kind == "keys").unwrap();
        assert_eq!(k.files, ["prod.keys", "title.keys"]);
        // not keys
        fs::write(pick.join("prod.keys"), "<html>a web page</html>").unwrap();
        let e = add(&cfg, "ryujinx", "keys", &pick, &Cancel::default()).unwrap_err();
        assert!(e.to_string().contains("isn't a keys file"), "{e}");
        let e = add(&cfg, "ryujinx", "keys", &pick.join("readme.txt"), &Cancel::default()).unwrap_err();
        assert!(e.to_string().contains("no prod.keys"), "{e}");
    }

    /// Of an emulator's data, guests get what games need to start: no saves, no settings.
    #[test]
    fn what_games_need_is_told_from_saves() {
        let (_t, cfg) = setup();
        let is = |emu: &str, os: &str, rel: &str| is_one(&cfg, emu, os, rel);
        assert!(is("ryujinx", "linux", "Ryujinx/system/prod.keys"));
        assert!(is("ryujinx", "windows", "system/title.keys"));
        assert!(is("ryujinx", "linux", "Ryujinx/bis/system/Contents/registered/0a.nca/00"));
        for rel in ["Ryujinx/Config.json", "Ryujinx/system/Profiles.json", "Ryujinx/system/save/prod.keys", "Ryujinx/bis/user/save/0000000000000001/0/a.sav", "Ryujinx/system/../Config.json", "/Ryujinx/system/prod.keys", "", "."] {
            assert!(!is("ryujinx", "linux", rel), "{rel}");
        }
        assert!(!is("ryujinx", "windows", "Ryujinx/system/prod.keys") && !is("nothing", "linux", "prod.keys"));
        // every kind the shelf can have is let through where `add` puts it
        for n in NEEDS {
            for b in emulators::def(n.emulator).unwrap().builds {
                let Some(dir) = folder(n, &emulators::shelf_data(&cfg, n.emulator, b.os), b.os) else { continue };
                let name = match n.k {
                    Kind::SwitchKeys => "prod.keys",
                    Kind::SwitchFirmware => "0a.nca/00",
                    Kind::Ps2Bios | Kind::Ps1Bios => "BIOS.bin",
                    Kind::WiiUKeys => "keys.txt",
                    Kind::N3dsKeys => "aes_keys.txt",
                    Kind::Ps3Firmware => "vsh/module/a.self",
                };
                let rel = dir.join(name).strip_prefix(emulators::shelf_data(&cfg, n.emulator, b.os)).unwrap().to_string_lossy().into_owned();
                assert!(is(n.emulator, b.os, &rel), "{} {} {rel}", n.emulator, b.os);
            }
        }
    }

    #[test]
    fn a_firmware_replaces_the_one_before() {
        let (t, cfg) = setup();
        let fw = t.path().join("Firmware 20.1.0");
        fs::create_dir_all(&fw).unwrap();
        for i in 0..30 {
            fs::write(fw.join(format!("{i:032x}.nca")), format!("part {i}")).unwrap();
        }
        fs::write(fw.join(format!("{:032x}.cnmt.nca", 99)), "meta").unwrap();
        // a part kept in pieces: a folder holding 00
        fs::create_dir_all(fw.join(format!("{:032x}.nca", 98))).unwrap();
        fs::write(fw.join(format!("{:032x}.nca/00", 98)), "big part").unwrap();
        let reg = cfg.shelf().join("emulators/ryujinx/data-linux/Ryujinx/bis/system/Contents/registered");
        fs::create_dir_all(reg.join("old.nca")).unwrap();
        fs::write(reg.join("old.nca/00"), "old").unwrap();
        let zip = t.path().join("fw.zip");
        crate::remote::zip_folder(&fw, &zip).unwrap();
        let msg = add(&cfg, "ryujinx", "firmware", &zip, &Cancel::default()).unwrap();
        assert!(msg.contains("32 parts"), "{msg}");
        assert_eq!(fs::read_to_string(reg.join(format!("{:032x}.nca/00", 7))).unwrap(), "part 7");
        assert_eq!(fs::read_to_string(reg.join(format!("{:032x}.nca/00", 99))).unwrap(), "meta", ".cnmt comes out of the name");
        assert_eq!(fs::read_to_string(reg.join(format!("{:032x}.nca/00", 98))).unwrap(), "big part");
        assert!(!reg.join("old.nca").exists(), "the firmware before is gone");
        assert_eq!(state(&cfg).iter().find(|h| h.kind == "firmware" && h.emulator == "ryujinx").unwrap().count, 32);
        // a game's file isn't a firmware
        let e = add(&cfg, "ryujinx", "firmware", &fw.join(format!("{:032x}.nca", 1)), &Cancel::default()).unwrap_err();
        assert!(e.to_string().contains("isn't a Switch firmware: it has 1 .nca file "), "{e}");
    }

    #[test]
    fn a_bios_is_told_by_its_size() {
        let (t, cfg) = setup();
        let ps2 = t.path().join("SCPH-70012.bin");
        fs::write(&ps2, vec![0u8; 4 << 20]).unwrap();
        fs::write(t.path().join("SCPH-70012.nvm"), "nvm").unwrap();
        let ps1 = t.path().join("scph5501.bin");
        fs::write(&ps1, vec![0u8; 512 << 10]).unwrap();
        // the PS2 one for DuckStation: said so
        let e = add(&cfg, "duckstation", "bios", &ps2, &Cancel::default()).unwrap_err();
        assert!(e.to_string().contains("a PS2 BIOS, for PCSX2"), "{e}");
        let e = add(&cfg, "pcsx2", "bios", &ps1, &Cancel::default()).unwrap_err();
        assert!(e.to_string().contains("scph5501.bin is 512 KB"), "{e}");
        add(&cfg, "duckstation", "bios", &ps1, &Cancel::default()).unwrap();
        assert!(cfg.shelf().join("emulators/duckstation/data-linux/.local/share/duckstation/bios/scph5501.bin").is_file());
        assert!(cfg.shelf().join("emulators/duckstation/data-windows/bios/scph5501.bin").is_file());
        // a folder with both: PCSX2 takes its own, and its companion file
        add(&cfg, "pcsx2", "bios", t.path(), &Cancel::default()).unwrap();
        let bios = cfg.shelf().join("emulators/pcsx2/data-linux/.config/PCSX2/bios");
        assert!(bios.join("SCPH-70012.bin").is_file() && bios.join("SCPH-70012.nvm").is_file() && !bios.join("scph5501.bin").exists());
        let s = state(&cfg);
        assert_eq!(s.iter().find(|h| h.emulator == "pcsx2").unwrap().files, ["SCPH-70012.bin"]);
        // RPCS3 installs its own, on a PC
        assert!(add(&cfg, "rpcs3", "firmware", &ps1, &Cancel::default()).unwrap_err().to_string().contains("File > Install Firmware"));
    }

    /// A file built like Sony's: its header, and a version.txt.
    fn pup(path: &Path, version: &str) {
        let text = format!("{version}\n");
        let mut b = b"SCEUF\0\0\0".to_vec();
        for n in [1u64, 1, 1, 80, text.len() as u64, 0x100, 80, text.len() as u64, 0] {
            b.extend(n.to_be_bytes());
        }
        b.extend(text.as_bytes());
        fs::write(path, b).unwrap();
    }

    #[test]
    fn a_ps3_firmware_file_is_checked_first() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("PS3UPDAT.PUP");
        pup(&p, "4.93");
        assert_eq!(pup_version(&p).unwrap(), "4.93");
        let whole = fs::read(&p).unwrap();
        fs::write(&p, &whole[..whole.len() - 2]).unwrap();
        assert!(pup_version(&p).unwrap_err().to_string().contains("is incomplete"));
        fs::write(&p, "<html>a web page, not a firmware, long enough to be one</html>").unwrap();
        assert!(pup_version(&p).unwrap_err().to_string().contains("isn't a PS3 firmware"));
        fs::write(&p, "").unwrap();
        assert!(pup_version(&p).unwrap_err().to_string().contains("isn't a PS3 firmware"));
        let flash = t.path().join("dev_flash");
        assert_eq!(ps3_installed(&flash), None);
        fs::create_dir_all(flash.join("vsh/etc")).unwrap();
        fs::write(flash.join("vsh/etc/version.txt"), "release:04.9300:\nbuild:1,1:x\n").unwrap();
        assert_eq!(ps3_installed(&flash).as_deref(), Some("4.93"));
    }

    /// With a stand-in for RPCS3 that does what it does: the right place, or a line in its log.
    #[cfg(target_os = "linux")]
    #[test]
    fn rpcs3_installs_a_firmware_and_the_shelf_gets_it() {
        use std::os::unix::fs::PermissionsExt;
        let _env = crate::env_lock();
        let (t, mut cfg) = setup();
        fs::create_dir_all(cfg.shelf().join("roms")).unwrap();
        cfg.rom_local = t.path().join("pc").to_string_lossy().into_owned();
        let d = emulators::def("rpcs3").unwrap();
        let file = t.path().join("PS3UPDAT.PUP");
        pup(&file, "4.93");
        let put = |name: &str, script: &str| {
            let app = t.path().join(name);
            fs::write(&app, script).unwrap();
            fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
            emulators::place(&cfg, d, "linux", &app, emulators::BY_HAND, &Cancel::default(), &mut |_| {}).unwrap();
        };
        let install = |from: &Path| install_ps3_firmware(&cfg, from, &Cancel::default(), &mut |_| {}, &mut |_| {});
        let count = || on_this_pc(state(&cfg)).into_iter().find(|h| h.emulator == "rpcs3").map(|h| (h.addable, h.count)).unwrap();

        // the one from 2021 would open a window and ask: said so instead
        put("rpcs3-v0.0.18-12817-fff0c96b_linux64.AppImage", "#!/bin/sh\nexit 1\n");
        let e = install(&file).unwrap_err().to_string();
        assert!(e.contains("0.0.18-12817, too old") && e.contains("update RPCS3 first"), "{e}");
        assert_eq!(count(), (true, 0));

        // a new one that says no: its reason, though it ends as if all were well
        put(
            "rpcs3-v0.0.44-20783-127867be_linux64.AppImage",
            "#!/bin/sh\nmkdir -p \"$0.home/.cache/rpcs3\"\necho 'E 0:00:01 GUI: Error while installing firmware: Hash check failed.' > \"$0.home/.cache/rpcs3/RPCS3.log\"\n",
        );
        let e = install(&file).unwrap_err().to_string();
        assert_eq!(e, "RPCS3 couldn't install it: Hash check failed");
        assert_eq!(count(), (true, 0));

        // and one that installs it (from the folder it's in, too)
        put(
            "rpcs3-v0.0.45-20900-00000000_linux64.AppImage",
            "#!/bin/sh\n[ \"$1 $2\" = '--headless --installfw' ] && [ -f \"$3\" ] || exit 0\nmkdir -p \"$0.home/.config/rpcs3/dev_flash/vsh/etc\" \"$0.home/.cache/rpcs3\"\necho ok > \"$0.home/.cache/rpcs3/RPCS3.log\"\necho 'release:04.9300:' > \"$0.home/.config/rpcs3/dev_flash/vsh/etc/version.txt\"\ntouch -d 2020-01-01 \"$0.home/.config/rpcs3/dev_flash/vsh/etc/version.txt\"\n",
        );
        let dl = t.path().join("dl");
        fs::create_dir_all(&dl).unwrap();
        fs::copy(&file, dl.join("PS3UPDAT.PUP")).unwrap();
        // an earlier firmware on the shelf, with a newer date than Sony's
        let flash = emulators::shelf_data(&cfg, "rpcs3", "linux").join(".config/rpcs3/dev_flash/vsh/etc");
        fs::create_dir_all(&flash).unwrap();
        fs::write(flash.join("version.txt"), "release:04.9100:\n").unwrap();
        let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::File::options().write(true).open(flash.join("version.txt")).unwrap().set_modified(earlier).unwrap();
        let msg = install(&dl).unwrap();
        assert!(msg.contains("PS3 firmware 4.93 is on the shelf"), "{msg}");
        assert_eq!(fs::read_to_string(flash.join("version.txt")).unwrap(), "release:04.9300:\n", "the new one replaces it");
        assert_eq!(count(), (true, 1));
    }
}
