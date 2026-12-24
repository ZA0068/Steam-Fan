//! Files from your own console that some emulators need before games start: Switch keys and
//! firmware (Ryujinx), a PS2 or PS1 BIOS (PCSX2, DuckStation), and keys for encrypted Wii U and
//! 3DS dumps (Cemu, Azahar).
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
    /// installed by the emulator itself (RPCS3's File > Install Firmware): only said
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
    d.builds.iter().filter_map(|b| Some((b.os, folder(n, &emulators::shelf_data(cfg, d.id, b.os), b.os)?))).collect()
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
        .filter(|name| {
            let low = name.to_lowercase();
            match n.k {
                Kind::SwitchKeys => low.ends_with(".keys"),
                Kind::SwitchFirmware => low.ends_with(".nca") && dir.join(name).join("00").is_file(),
                Kind::Ps2Bios | Kind::Ps1Bios => low.ends_with(".bin") || low.ends_with(".rom0"),
                Kind::WiiUKeys => low == "keys.txt",
                Kind::N3dsKeys => low == "aes_keys.txt",
                // a firmware installed: its system modules are there
                Kind::Ps3Firmware => low == "vsh",
            }
        })
        .collect();
    v.sort();
    v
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
    // an archive: unpacked first
    let low = source.to_string_lossy().to_lowercase();
    let (root, unpacked) = if source.is_dir() {
        (source.to_path_buf(), None)
    } else if low.ends_with(".zip") {
        let dir = Scratch::new()?;
        unzip(source, &dir.0)?;
        (dir.0.clone(), Some(Temp::Dir(dir)))
    } else if crate::import::is_archive(source) {
        (crate::import::unpack(source)?, Some(Temp::Import))
    } else if source.is_file() {
        (source.to_path_buf(), None)
    } else {
        bail!("{} isn't there", source.display());
    };
    let r = put(cfg, d, n, &root, source, cancel);
    if let Some(Temp::Import) = unpacked {
        crate::import::clean_temp();
    }
    drop(unpacked);
    r
}

enum Temp {
    Dir(#[allow(dead_code)] Scratch),
    Import,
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
        // RPCS3 installs its own
        assert!(add(&cfg, "rpcs3", "firmware", &ps1, &Cancel::default()).unwrap_err().to_string().contains("File > Install Firmware"));
    }
}
