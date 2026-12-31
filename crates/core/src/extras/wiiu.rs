//! Wii U updates and DLC, for Cemu. Each is a title of its own, in a folder of its own: unpacked
//! (`code/`, `content/`, `meta/`) or as Nintendo's servers send it (`title.tmd` and `.app`
//! files). Their ids tell what they are: the game 00050000-101be900, its update 0005000e-101be900,
//! its DLC 0005000c-101be900.
//!
//! Cemu looks for them at every start and uses the newest update itself, so it only has to find
//! them. Unpacked ones are linked into its own storage (`mlc01/usr/title`); it doesn't look for
//! the other kind there, so their folder is put on its list of game folders.

use super::What;
use anyhow::{bail, Context, Result};
use regex::Regex;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq)]
pub struct Title {
    pub id: u64,
    pub version: u16,
    pub dir: PathBuf,
    /// As Nintendo's servers send it.
    pub packed: bool,
    /// Files its list names that aren't there: Cemu doesn't open one that isn't whole.
    pub missing: usize,
}

impl Title {
    /// None: a game (or something of the console's own).
    pub fn what(&self) -> Option<What> {
        what(self.id)
    }
    pub fn low(&self) -> u32 {
        self.id as u32
    }
}

fn what(id: u64) -> Option<What> {
    match id >> 32 {
        0x0005000E => Some(What::Update),
        0x0005000C => Some(What::Dlc),
        _ => None,
    }
}

fn read_some(p: &Path, most: u64) -> Option<Vec<u8>> {
    let mut b = vec![];
    fs::File::open(p).ok()?.take(most).read_to_end(&mut b).ok()?;
    Some(b)
}

/// What `code/app.xml` says: id and version.
fn from_app_xml(p: &Path) -> Option<(u64, u16)> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<title_id[^>]*>\s*([0-9A-Fa-f]{16})\s*<").unwrap());
    static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<title_version[^>]*>\s*([0-9A-Fa-f]{1,4})\s*<").unwrap());
    let text = String::from_utf8_lossy(&read_some(p, 64 << 10)?).into_owned();
    let id = u64::from_str_radix(&ID.captures(&text)?[1], 16).ok()?;
    let version = VERSION.captures(&text).and_then(|c| u16::from_str_radix(&c[1], 16).ok()).unwrap_or(0);
    Some((id, version))
}

/// What a `title.tmd` says: id, version, and the names of the files that belong to it.
fn from_tmd(b: &[u8]) -> Option<(u64, u16, Vec<String>)> {
    let at = |o: usize, n: usize| b.get(o..o + n).map(|s| s.iter().fold(0u64, |v, x| v << 8 | *x as u64));
    let files = (0..at(0x1DE, 2)? as usize).map(|i| Some(format!("{:08x}.app", at(0xB04 + i * 0x30, 4)?))).collect::<Option<Vec<_>>>()?;
    Some((at(0x18C, 8)?, at(0x1DC, 2)? as u16, files))
}

/// The title in a folder, if it is one.
pub fn title(dir: &Path) -> Option<Title> {
    if let Some((id, version)) = from_app_xml(&dir.join("code/app.xml")) {
        let missing = ["content", "meta"].iter().filter(|d| !dir.join(d).is_dir()).count();
        return Some(Title { id, version, dir: dir.into(), packed: false, missing });
    }
    let (id, version, files) = from_tmd(&read_some(&dir.join("title.tmd"), 4 << 20)?)?;
    let here: std::collections::HashSet<String> = fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect();
    let missing = files.iter().map(String::as_str).chain(["title.tik"]).filter(|f| !here.contains(*f)).count();
    Some(Title { id, version, dir: dir.into(), packed: true, missing })
}

/// Is this folder an update or DLC, whatever it's called?
pub fn is_extra(dir: &Path) -> bool {
    title(dir).is_some_and(|t| t.what().is_some())
}

/// Folders that come with emulators and tools, not with games: a shelf may have whole emulators
/// among its games, with thousands of folders in them.
fn not_games(name: &str) -> bool {
    const NO: [&str; 9] = ["emulator", "graphicpack", "shadercache", "mlc01", "sys", "tools", "saves", "save", "bin"];
    let name = name.to_lowercase();
    name.starts_with(['.', '@', '#']) || NO.contains(&name.as_str()) || name.starts_with(NO[0]) || name.starts_with(NO[1])
}

/// Every title in a folder, at most `deep` folders down (a shelf keeps them in all sorts of
/// places: `GAMES/DATA/EUR/UPDATES/…`).
pub fn titles(root: &Path, deep: usize) -> Vec<Title> {
    const LOOK_IN: usize = 3000;
    let mut out = vec![];
    let mut level = vec![root.to_path_buf()];
    let mut looked = 0;
    for _ in 0..deep {
        looked += level.len();
        if level.is_empty() || looked > LOOK_IN {
            break;
        }
        let dirs = at_once(&level, |dir| {
            let dirs = fs::read_dir(dir).map(|r| r.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !not_games(&e.file_name().to_string_lossy())).map(|e| e.path()).collect::<Vec<_>>());
            dirs.unwrap_or_default()
        });
        let mut dirs: Vec<PathBuf> = dirs.into_iter().flatten().collect();
        dirs.sort();
        let found = at_once(&dirs, |d| title(d));
        level.clear();
        for (d, t) in dirs.into_iter().zip(found) {
            match t {
                Some(t) => out.push(t),
                None => level.push(d),
            }
        }
    }
    out
}

/// The same for each of these folders, a few at a time: over a network each one is mostly waiting.
fn at_once<T: Send>(dirs: &[PathBuf], f: impl Fn(&Path) -> T + Sync) -> Vec<T> {
    const AT_ONCE: usize = 16;
    let each = dirs.len().div_ceil(AT_ONCE).max(1);
    std::thread::scope(|s| {
        let parts: Vec<_> = dirs.chunks(each).map(|c| s.spawn(|| c.iter().map(|d| f(d)).collect::<Vec<T>>())).collect();
        parts.into_iter().flat_map(|p| p.join().expect("looking into a folder")).collect()
    })
}

/// The game's id: from the folder its program is in (`code/U-King.rpx`). A disc image (.wud,
/// .wux) and an archive (.wua) don't show it.
pub fn game_id(program: &Path) -> Option<u64> {
    Some(title(program.parent()?.parent()?)?.id)
}

// ---------------------------------------------------------------- Cemu

/// Cemu's own folder (settings, and its storage unless they say otherwise) and its settings file.
fn places(data: Option<&Path>) -> Option<(PathBuf, PathBuf)> {
    let (own, settings) = match data {
        Some(d) if d.extension().is_some_and(|e| e == "home") => (d.join(".local/share/Cemu"), d.join(".config/Cemu")),
        Some(d) => (d.to_path_buf(), d.to_path_buf()),
        // installed as a package: where every program keeps its things
        None => (dirs::data_dir()?.join("Cemu"), dirs::config_dir()?.join("Cemu")),
    };
    Some((own, settings.join("settings.xml")))
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Cemu's storage (`mlc01`): in its own folder, or where its settings put it.
fn storage(own: &Path, settings: &str) -> PathBuf {
    static MLC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<mlc_path>([^<]+)</mlc_path>").unwrap());
    match MLC.captures(settings).map(|c| unescape(c[1].trim())) {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => own.join("mlc01"),
    }
}

/// The settings with a folder on Cemu's list of game folders (None: it's there already).
fn with_folder(settings: &str, folder: &str) -> Option<String> {
    let entry = format!("<Entry>{}</Entry>", escape(folder));
    if settings.contains(&entry) {
        return None;
    }
    static NONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<GamePaths\s*/>").unwrap());
    if settings.contains("</GamePaths>") {
        return Some(settings.replacen("</GamePaths>", &format!("{entry}</GamePaths>"), 1));
    }
    let list = format!("<GamePaths>{entry}</GamePaths>");
    if let Some(m) = NONE.find(settings) {
        return Some(format!("{}{list}{}", &settings[..m.start()], &settings[m.end()..]));
    }
    match settings.rfind("</content>") {
        Some(i) => Some(format!("{}{list}{}", &settings[..i], &settings[i..])),
        // no settings yet: Cemu fills in the rest
        None if settings.trim().is_empty() => Some(format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<content>{list}</content>\n")),
        None => None,
    }
}

#[cfg(unix)]
fn link(to: &Path, at: &Path) -> Result<()> {
    Ok(std::os::unix::fs::symlink(to, at)?)
}

/// A junction: unlike a link, it needs no administrator.
#[cfg(windows)]
fn link(to: &Path, at: &Path) -> Result<()> {
    let out = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(at).arg(to).output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

fn unlink(at: &Path) -> std::io::Result<()> {
    // (a junction is taken away as a folder)
    fs::remove_file(at).or_else(|e| if cfg!(windows) { fs::remove_dir(at) } else { Err(e) })
}

/// The folder in Cemu's storage with Steam-Fan's links to this kind.
fn ours(what: What) -> &'static str {
    match what {
        What::Update => "steam-fan-update",
        _ => "steam-fan-dlc",
    }
}

/// An entry of the list of titles Cemu remembers, as it writes it itself.
fn remembered(at: &Path, t: &Title) -> Option<String> {
    let read = |f: &str| fs::read(t.dir.join(f)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let (app, meta) = (read("code/app.xml"), read("meta/meta.xml"));
    let value = |xml: &str, tag: &str| Regex::new(&format!(r"<{tag}(?: [^>]*)?>([^<]*)</{tag}>")).ok()?.captures(xml).map(|c| c[1].trim().to_string());
    let hex = |xml: &str, tag: &str| value(xml, tag).and_then(|v| u32::from_str_radix(&v, 16).ok());
    let name = ["longname_en", "longname_ja"].iter().filter_map(|n| value(&meta, n)).find(|n| !n.is_empty()).unwrap_or_default();
    Some(format!(
        " <title titleId=\"{:016x}\" version=\"{}\" sdk_version=\"{}\" group_id=\"{:08x}\" app_type=\"{:08x}\">\n  <region>{}</region>\n  <name>{}</name>\n  <format>1</format>\n  <path>{}</path>\n </title>\n",
        t.id,
        t.version,
        value(&app, "sdk_version").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0),
        hex(&app, "group_id").unwrap_or(0),
        hex(&app, "app_type")?,
        hex(&meta, "region").unwrap_or(0),
        name.split_whitespace().collect::<Vec<_>>().join(" "),
        escape(at.to_str()?)
    ))
}

/// Cemu starts a game without waiting until it has looked through its folders: one it doesn't
/// remember from last time would only be used from the second start on. So ours are put on the
/// list it remembers (and taken off when they're gone).
fn remember(own: &Path, dirs: &[PathBuf], ours: &[(PathBuf, &Title)]) -> Result<()> {
    static ENTRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)[ \t]*<title .*?</title>\s*?\n?").unwrap());
    static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<path>([^<]*)</path>").unwrap());
    let file = own.join("title_list_cache.xml");
    let was = fs::read(&file).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let mine = |e: &str| PLACE.captures(e).is_some_and(|c| dirs.iter().any(|d| Path::new(&unescape(&c[1])).starts_with(d)));
    let others: String = ENTRY.find_iter(&was).map(|m| m.as_str()).filter(|e| !mine(e)).collect();
    let new: String = ours.iter().filter_map(|(at, t)| remembered(at, t)).collect();
    if new.is_empty() && !was.contains("steam-fan-") {
        return Ok(());
    }
    let text = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<title_list>\n{others}{new}</title_list>\n");
    if text != was {
        fs::create_dir_all(own)?;
        let part = file.with_extension("xml.steam-fan-part");
        fs::write(&part, text)?;
        fs::rename(&part, &file)?;
    }
    Ok(())
}

/// Before a game starts: Cemu finds each of these titles (`here`: whole ones on this PC, kept in
/// `kept`), and none that's gone. How many are new to it.
pub fn show_cemu(data: Option<&Path>, kept: &Path, here: &[Title]) -> Result<usize> {
    let (own, settings_file) = places(data).context("no folder for Cemu's settings")?;
    let settings = match fs::read(&settings_file) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| settings_file.display().to_string()),
    };
    let titles = storage(&own, &settings).join("usr/title");
    let mut new = 0;
    let mut linked = vec![];
    for what in [What::Update, What::Dlc] {
        let dir = titles.join(ours(what));
        // the newest of each
        let mut want: Vec<&Title> = here.iter().filter(|t| !t.packed && t.what() == Some(what)).collect();
        want.sort_by_key(|t| (t.low(), std::cmp::Reverse(t.version)));
        want.dedup_by_key(|t| t.low());
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            let Ok(to) = fs::read_link(&p) else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if !want.iter().any(|t| t.dir == to && format!("{:08x}", t.low()) == name) {
                unlink(&p).with_context(|| p.display().to_string())?;
            }
        }
        for t in want {
            let at = dir.join(format!("{:08x}", t.low()));
            linked.push((at.clone(), t));
            if fs::symlink_metadata(&at).is_ok() {
                continue;
            }
            fs::create_dir_all(&dir)?;
            link(&t.dir, &at).with_context(|| at.display().to_string())?;
            new += 1;
        }
    }
    remember(&own, &[What::Update, What::Dlc].map(|w| titles.join(ours(w))), &linked)?;
    if here.iter().any(|t| t.packed) {
        if let Some(text) = with_folder(&settings, &kept.to_string_lossy()) {
            fs::create_dir_all(settings_file.parent().unwrap())?;
            let part = settings_file.with_extension("xml.steam-fan-part");
            fs::write(&part, text)?;
            fs::rename(&part, &settings_file)?;
            new += here.iter().filter(|t| t.packed).count();
        }
    }
    Ok(new)
}

/// A folder on the shelf a PC asks for, by its place in the system's folder: only an update or DLC.
pub fn checked(system_dir: &Path, rel: &str) -> Result<PathBuf> {
    use std::path::Component;
    if rel.is_empty() || Path::new(rel).components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("not an update or DLC: {rel}");
    }
    let p = system_dir.join(rel).canonicalize().with_context(|| format!("{rel} isn't on the shelf"))?;
    if !p.starts_with(system_dir.canonicalize()?) || !is_extra(&p) {
        bail!("not an update or DLC: {rel}");
    }
    Ok(p)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn unpacked(dir: &Path, id: &str, version: &str) {
        for d in ["code", "content", "meta"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        let xml = format!(
            "\u{feff}<?xml version=\"1.0\"?>\n<app type=\"complex\">\n  <os_version type=\"hexBinary\" length=\"8\">000500101000400A</os_version>\n  <title_id type=\"hexBinary\" length=\"8\">{id}</title_id>\n  <title_version type=\"hexBinary\" length=\"2\">{version}</title_version>\n  <sdk_version type=\"unsignedInt\" length=\"4\">21213</sdk_version>\n  <app_type type=\"hexBinary\" length=\"4\">0800001B</app_type>\n  <group_id type=\"hexBinary\" length=\"4\">00001BE9</group_id>\n</app>"
        );
        fs::write(dir.join("code/app.xml"), xml).unwrap();
        fs::write(dir.join("content/x.bin"), id).unwrap();
        fs::write(dir.join("meta/meta.xml"), "<menu>\n  <region type=\"hexBinary\" length=\"4\">00000004</region>\n  <longname_ja type=\"string\" length=\"512\"></longname_ja>\n  <longname_en type=\"string\" length=\"512\">Tom &amp;\nJerry</longname_en>\n</menu>").unwrap();
    }

    fn as_sent(dir: &Path, id: u64, version: u16, files: u16) {
        fs::create_dir_all(dir).unwrap();
        let mut b = vec![0u8; 0xB04 + files as usize * 0x30];
        b[0x18C..0x194].copy_from_slice(&id.to_be_bytes());
        b[0x1DC..0x1DE].copy_from_slice(&version.to_be_bytes());
        b[0x1DE..0x1E0].copy_from_slice(&files.to_be_bytes());
        for i in 0..files as usize {
            b[0xB04 + i * 0x30..0xB08 + i * 0x30].copy_from_slice(&(i as u32 + 0xA0).to_be_bytes());
            fs::write(dir.join(format!("{:08X}.app", i + 0xA0)), "x").unwrap();
        }
        fs::write(dir.join("title.tmd"), b).unwrap();
        fs::write(dir.join("title.tik"), "t").unwrap();
    }

    #[test]
    fn finds_titles_wherever_they_are() {
        let t = tempfile::tempdir().unwrap();
        let g = t.path().join("GAMES");
        unpacked(&g.join("Avengers [ALRPWR]"), "00050000101BE900", "0000");
        fs::write(g.join("Avengers [ALRPWR]/code/a.rpx"), "r").unwrap();
        unpacked(&g.join("Avengers (UPDATE DATA) (v64)"), "0005000E101BE900", "0040");
        unpacked(&g.join("Avengers more"), "0005000C101BE900", "0050");
        as_sent(&g.join("DATA/EUR/UPDATES/Zelda"), 0x0005000E101C9500, 208, 3);
        let all = titles(t.path(), 5);
        let got: Vec<(Option<What>, u32, u16, usize)> = all.iter().map(|t| (t.what(), t.low(), t.version, t.missing)).collect();
        assert_eq!(got, [(Some(What::Update), 0x101BE900, 64, 0), (None, 0x101BE900, 0, 0), (Some(What::Dlc), 0x101BE900, 80, 0), (Some(What::Update), 0x101C9500, 208, 0)]);
        assert_eq!(game_id(&g.join("Avengers [ALRPWR]/code/a.rpx")), Some(0x00050000101BE900));
        assert_eq!(game_id(&g.join("x.wux")), None);
        // a download that never finished
        fs::remove_file(g.join("DATA/EUR/UPDATES/Zelda/000000A1.app")).unwrap();
        fs::remove_file(g.join("DATA/EUR/UPDATES/Zelda/title.tik")).unwrap();
        assert_eq!(title(&g.join("DATA/EUR/UPDATES/Zelda")).unwrap().missing, 2);
        // cut off, or something else
        let cut = fs::read(g.join("DATA/EUR/UPDATES/Zelda/title.tmd")).unwrap();
        for n in [0, 0x18C, 0x1DF, cut.len() - 0x2D] {
            assert_eq!(from_tmd(&cut[..n]), None, "{n}");
        }
        // only updates and DLC can be asked for by their place
        assert!(checked(t.path(), "GAMES/Avengers more").is_ok());
        for no in ["GAMES/Avengers [ALRPWR]", "GAMES", "", "../x", "/etc", "GAMES/nothing"] {
            assert!(checked(t.path(), no).is_err(), "{no}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn cemu_finds_them_through_links() {
        let t = tempfile::tempdir().unwrap();
        let (home, kept) = (t.path().join("Cemu.AppImage.home"), t.path().join("Updates & DLC"));
        unpacked(&kept.join("u1"), "0005000E101BE900", "0010");
        unpacked(&kept.join("u2"), "0005000E101BE900", "0040");
        unpacked(&kept.join("d"), "0005000C101BE900", "0050");
        let title_dir = home.join(".local/share/Cemu/mlc01/usr/title");
        assert_eq!(show_cemu(Some(&home), &kept, &titles(&kept, 1)).unwrap(), 2);
        assert_eq!(fs::read_link(title_dir.join("steam-fan-update/101be900")).unwrap(), kept.join("u2"));
        assert!(title_dir.join("steam-fan-dlc/101be900/code/app.xml").is_file());
        // on the list Cemu remembers, written the way it does itself; what it has there stays
        let list = home.join(".local/share/Cemu/title_list_cache.xml");
        let read = || fs::read_to_string(&list).unwrap();
        let at = title_dir.join("steam-fan-update/101be900");
        let entry = format!(" <title titleId=\"0005000e101be900\" version=\"64\" sdk_version=\"21213\" group_id=\"00001be9\" app_type=\"0800001b\">\n  <region>4</region>\n  <name>Tom &amp; Jerry</name>\n  <format>1</format>\n  <path>{}</path>\n </title>\n", at.display());
        assert!(read().contains(&entry), "{}", read());
        let other = " <title titleId=\"0005000e101c9500\" version=\"208\">\n  <path>/games/Zelda</path>\n </title>\n";
        fs::write(&list, read().replace("<title_list>\n", &format!("<title_list>\n{other}"))).unwrap();
        let before = read();
        assert_eq!(show_cemu(Some(&home), &kept, &titles(&kept, 1)).unwrap(), 0, "once");
        assert_eq!(read(), before);
        // one gone, and a newer one
        fs::remove_dir_all(kept.join("d")).unwrap();
        unpacked(&kept.join("u3"), "0005000E101BE900", "0050");
        assert_eq!(show_cemu(Some(&home), &kept, &titles(&kept, 1)).unwrap(), 1);
        assert_eq!(fs::read_link(title_dir.join("steam-fan-update/101be900")).unwrap(), kept.join("u3"));
        assert!(fs::symlink_metadata(title_dir.join("steam-fan-dlc/101be900")).is_err());
        assert!(!home.join(".config").exists(), "no settings touched");
        assert!(read().contains(other) && read().contains("version=\"80\"") && !read().contains("steam-fan-dlc") && read().matches("<title ").count() == 2, "{}", read());
        // one as Nintendo sends it: on Cemu's list of game folders, once
        as_sent(&kept.join("z"), 0x0005000E101C9500, 208, 3);
        assert_eq!(show_cemu(Some(&home), &kept, &titles(&kept, 1)).unwrap(), 1);
        assert_eq!(show_cemu(Some(&home), &kept, &titles(&kept, 1)).unwrap(), 0);
        let settings = fs::read_to_string(home.join(".config/Cemu/settings.xml")).unwrap();
        assert!(settings.contains("Updates &amp; DLC</Entry></GamePaths></content>"), "{settings}");
        // storage somewhere else
        fs::write(home.join(".config/Cemu/settings.xml"), format!("<content><mlc_path>{}</mlc_path></content>", t.path().join("mlc").display())).unwrap();
        show_cemu(Some(&home), &kept, &titles(&kept, 1)).unwrap();
        assert!(t.path().join("mlc/usr/title/steam-fan-update/101be900").exists());
    }

    #[test]
    fn a_folder_goes_on_cemus_list() {
        let add = |s: &str| with_folder(s, "/g/A").unwrap();
        assert_eq!(add("<content><GamePaths/><x/></content>"), "<content><GamePaths><Entry>/g/A</Entry></GamePaths><x/></content>");
        assert_eq!(add("<content><GamePaths><Entry>/b</Entry></GamePaths></content>"), "<content><GamePaths><Entry>/b</Entry><Entry>/g/A</Entry></GamePaths></content>");
        assert_eq!(add("<content><x/></content>"), "<content><x/><GamePaths><Entry>/g/A</Entry></GamePaths></content>");
        assert_eq!(with_folder("something else", "/g/A"), None);
    }
}
