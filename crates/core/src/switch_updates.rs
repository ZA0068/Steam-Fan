//! Game updates for Ryujinx. An update doesn't change a Switch game's own file: it's a second
//! file beside it (`… [01009B90006DC800][v393216].nsp`), or packed into the same one
//! (`… [01009B90006DC000]+[v3.0.1].xci`). Ryujinx only uses the update that's on its list for
//! that game (`games/<title id>/updates.json`), and it only fills that list itself for games in
//! its own library. Started by Steam-Fan it would play the game as it was first sold (1.0.0).
//!
//! So before a game starts, Steam-Fan looks for the newest update it has and puts it on the
//! list. One the player chose in Ryujinx (or taking updates off there) is left alone.
//!
//! Only names and lists are read here, nothing that's encrypted: Ryujinx itself checks that an
//! update belongs to the game, and ignores it if it doesn't.

use anyhow::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Ryujinx's list for one game.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
pub(crate) struct List {
    #[serde(default)]
    pub selected: String,
    #[serde(default)]
    pub paths: Vec<String>,
}

/// What Steam-Fan put on the list last, beside it: so a choice made in Ryujinx is noticed.
pub(crate) const OURS: &str = "steam-fan-update.txt";

/// The game's id without what tells its update (…800) and add-ons (…1001 and up) apart.
pub(crate) fn base(id: u64) -> u64 {
    id & !0x1FFF
}

pub(crate) fn is_update(id: u64) -> bool {
    id & 0x1FFF == 0x800
}

/// `[01009B90006DC800]` in a name.
fn id_in_name(name: &str) -> Option<u64> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\[(]\s*(01[0-9A-Fa-f]{14})\s*[\])]").unwrap());
    u64::from_str_radix(&RE.captures(name)?[1], 16).ok()
}

/// How new an update is: Nintendo's number (`[v393216]`), and the one players see (`v3.0.3`).
#[derive(Default, Clone, Debug, PartialEq)]
pub(crate) struct Version {
    pub number: Option<u64>,
    shown: Option<Vec<u64>>,
}

impl Version {
    fn in_name(name: &str) -> Version {
        static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[v(\d+)\]").unwrap());
        static SHOWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9.])v\s?(\d+(?:\.\d+){1,3})").unwrap());
        Version {
            number: NUMBER.captures(name).and_then(|c| c[1].parse().ok()),
            shown: SHOWN.captures(name).map(|c| c[1].split('.').filter_map(|n| n.parse().ok()).collect()),
        }
    }

    /// None: can't be told from these.
    pub fn compare(&self, other: &Version) -> Option<Ordering> {
        match (self.number, other.number) {
            (Some(a), Some(b)) => Some(a.cmp(&b)),
            _ => Some(self.shown.as_ref()?.cmp(other.shown.as_ref()?)),
        }
    }

    pub fn text(&self) -> String {
        match (&self.shown, self.number) {
            (Some(s), _) => s.iter().map(u64::to_string).collect::<Vec<_>>().join("."),
            (None, Some(n)) => format!("v{n}"),
            _ => String::new(),
        }
    }
}

/// The files inside an .nsp or .xci (name, where, size): the list at its start isn't encrypted.
pub(crate) fn inside(p: &Path) -> Vec<(String, u64, u64)> {
    fn list(f: &mut fs::File, at: u64, magic: &[u8; 4], entry: usize) -> Option<Vec<(String, u64, u64)>> {
        let mut head = [0u8; 16];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut head).ok()?;
        let word = |b: &[u8], i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
        let long = |b: &[u8], i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        let (n, names) = (word(&head, 4), word(&head, 8));
        // (a damaged file can say anything here)
        if &head[..4] != magic || n > 4096 || names > 1 << 20 {
            return None;
        }
        let mut b = vec![0u8; n * entry + names];
        f.read_exact(&mut b).ok()?;
        let (table, names) = b.split_at(n * entry);
        let start = at + 16 + b.len() as u64;
        table
            .chunks(entry)
            .map(|e| {
                let name = names.get(word(e, 16)..)?;
                let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
                Some((String::from_utf8_lossy(&name[..end]).into_owned(), start.checked_add(long(e, 0))?, long(e, 8)))
            })
            .collect()
    }
    let Ok(mut f) = fs::File::open(p) else { return vec![] };
    if let Some(l) = list(&mut f, 0, b"PFS0", 24) {
        return l;
    }
    // a cartridge: its lists are one level down, the game's in "secure" (some copies start with
    // 4 kB of the cartridge's own key area)
    for start in [0, 0x1000] {
        let mut b = [0u8; 8];
        let mut at = |o: u64, b: &mut [u8]| f.seek(SeekFrom::Start(start + o)).is_ok() && f.read_exact(b).is_ok();
        let mut magic = [0u8; 4];
        if !at(0x100, &mut magic) || &magic != b"HEAD" || !at(0x130, &mut b) {
            continue;
        }
        let Some(root) = start.checked_add(u64::from_le_bytes(b)) else { continue };
        let parts = list(&mut f, root, b"HFS0", 64).unwrap_or_default();
        if let Some((_, at, _)) = parts.iter().find(|(n, _, _)| n == "secure") {
            return list(&mut f, *at, b"HFS0", 64).unwrap_or_default();
        }
    }
    vec![]
}

/// What a game file (or update) says about itself, without decrypting anything.
pub(crate) struct About {
    pub id: Option<u64>,
    pub version: Version,
    /// How many titles are in it: the game, and with more than one an update or add-ons too.
    pub titles: usize,
}

pub(crate) fn about(p: &Path) -> About {
    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let files = inside(p);
    let mut version = Version::in_name(&name);
    let mut id = id_in_name(&name);
    // its ticket is named after it: 01009b90006dc8000000000000000008.tik
    if id.is_none() {
        let ids: Vec<u64> = files.iter().filter(|(n, _, _)| n.ends_with(".tik") && n.is_char_boundary(16)).filter_map(|(n, _, _)| u64::from_str_radix(&n[..16], 16).ok()).collect();
        id = ids.first().copied();
    }
    // some have a readable description too
    if let Some((_, at, size)) = files.iter().find(|(n, _, size)| n.ends_with(".cnmt.xml") && *size < 1 << 20) {
        let mut text = vec![0u8; *size as usize];
        let read = fs::File::open(p).and_then(|mut f| f.seek(SeekFrom::Start(*at)).and_then(|_| f.read_exact(&mut text)));
        if read.is_ok() {
            let text = String::from_utf8_lossy(&text).into_owned();
            let tag = |t: &str| text.split_once(&format!("<{t}>")).and_then(|(_, r)| r.split_once('<')).map(|(v, _)| v.trim().to_string());
            id = tag("Id").and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok()).or(id);
            version.number = tag("Version").and_then(|v| v.parse().ok()).or(version.number);
        }
    }
    About { id, version, titles: files.iter().filter(|(n, _, _)| n.ends_with(".cnmt.nca")).count() }
}

/// The other game files in a game's folder: updates and add-ons are kept beside it.
pub(crate) fn beside(dir: &Path, rom: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .max_depth(3)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file() && e.path() != rom)
        .map(|e| e.into_path())
        .filter(|p| p.extension().is_some_and(|x| ["nsp", "xci"].iter().any(|k| x.eq_ignore_ascii_case(k))))
        .collect();
    files.sort();
    files
}

/// The newest update for a game, and its version as far as it's known. The game's own file: the
/// update is packed into it.
pub(crate) fn newest(rom: &Path, id: u64, own: &About) -> Option<(PathBuf, Version)> {
    let mut best: Option<(PathBuf, Version)> = (own.titles > 1).then(|| (rom.to_path_buf(), own.version.clone()));
    let Some(dir) = rom.parent() else { return best };
    let files = beside(dir, rom);
    for p in files {
        let a = about(&p);
        if !a.id.is_some_and(|i| is_update(i) && base(i) == id) {
            continue;
        }
        let newer = match &best {
            None => true,
            Some((b, v)) => match a.version.compare(v) {
                Some(o) => o == Ordering::Greater,
                // can't be told: one put beside the game is newer than the one in it; of two
                // beside it, the file with the later date
                None => b == rom || fs::metadata(&p).and_then(|m| m.modified()).ok() > fs::metadata(b).and_then(|m| m.modified()).ok(),
            },
        };
        if newer {
            best = Some((p, a.version));
        }
    }
    best
}

/// The game's id, from its name, what's in it, what an earlier start said (`learned`), or the
/// updates and add-ons beside it.
pub(crate) fn game_id(rom: &Path, own: &About, learned: Option<u64>) -> Option<u64> {
    let named = own.id.or_else(|| rom.parent()?.file_name().and_then(|n| id_in_name(&n.to_string_lossy()))).or(learned).map(base);
    named.or_else(|| {
        let mut ids: Vec<u64> = beside(rom.parent()?, rom).iter().filter_map(|p| about(p).id).map(base).collect();
        ids.dedup();
        // (of one game only: else it can't be told)
        ids.first().copied().filter(|_| ids.len() == 1)
    })
}

/// Before a game starts: put its newest update on Ryujinx's list (`data`: Ryujinx's folder).
/// What it did, for the game's history (None: nothing changed).
pub fn choose(data: &Path, rom: &Path, learned: Option<u64>) -> Result<Option<String>> {
    let own = about(rom);
    let Some(id) = game_id(rom, &own, learned) else { return Ok(None) };
    let dir = data.join("games").join(format!("{id:016x}"));
    let file = dir.join("updates.json");
    let had: Option<List> = fs::read(&file).ok().and_then(|b| serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).ok());
    let Some((path, version)) = newest(rom, id, &own) else { return Ok(None) };
    let selected = path.to_string_lossy().into_owned();
    if let Some(l) = &had {
        // chosen in Ryujinx: an update that's here, or none of those it knows. Only when it knew
        // the newest one too: when it lists its games, it selects the update packed into a
        // game's file by itself, without looking at the files beside it
        let ours = fs::read_to_string(dir.join(OURS)).is_ok_and(|t| t.trim() == l.selected);
        let chosen = if l.selected.is_empty() { l.paths.iter().any(|p| Path::new(p).is_file()) } else { Path::new(&l.selected).is_file() };
        if chosen && !ours && l.paths.contains(&selected) {
            return Ok(None);
        }
    }
    let had = had.unwrap_or_default();
    // keep the others it knows (of this PC: the list is shared between PCs)
    let mut paths: Vec<String> = had.paths.iter().filter(|p| **p != selected && Path::new(p).is_file()).cloned().collect();
    paths.insert(0, selected.clone());
    if had.selected == selected {
        return Ok(None);
    }
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(OURS), &selected)?;
    let part = file.with_extension("json.steam-fan-part");
    fs::write(&part, serde_json::to_vec_pretty(&List { selected, paths })?)?;
    fs::rename(&part, &file)?;
    let version = version.text();
    let which = if version.is_empty() { "its update".to_string() } else { format!("its update {version}") };
    let place = if path == rom { "in the game's file".to_string() } else { path.file_name().unwrap_or_default().to_string_lossy().into_owned() };
    Ok(Some(format!("Ryujinx uses {which} ({place})")))
}

/// The game's id in what Ryujinx prints while it loads it: "… Searching mods for Application
/// 01009B90006DC000 in …".
pub fn id_in_line(line: &str) -> Option<u64> {
    let rest = line.split_once("Searching mods for Application ")?.1;
    u64::from_str_radix(rest.get(..16)?, 16).ok().map(base)
}

fn learned_file(game: &str) -> PathBuf {
    crate::config::data_dir().join("switch-ids").join(format!("{:08x}", crc32fast::hash(game.as_bytes())))
}

/// The id Ryujinx named when this game was started before.
pub fn learned(game: &str) -> Option<u64> {
    u64::from_str_radix(fs::read_to_string(learned_file(game)).ok()?.trim(), 16).ok()
}

/// Listens to Ryujinx while a game runs, for the game's id: not every file has it in its name.
pub struct Learner {
    file: Option<PathBuf>,
}

impl Learner {
    pub fn new(game: &str) -> Learner {
        Learner { file: Some(learned_file(game)).filter(|f| !f.exists()) }
    }

    /// Only the first game it loads is the one that was started.
    pub fn line(&mut self, line: &str) {
        if self.file.is_none() {
            return;
        }
        if let Some(id) = id_in_line(line) {
            if let Some(f) = self.file.take() {
                let _ = f.parent().map(fs::create_dir_all);
                let _ = fs::write(f, format!("{id:016x}"));
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A list of files as an .nsp has it at its start, the files after it.
    fn package(magic: &[u8; 4], entry: usize, files: &[(&str, &[u8])]) -> Vec<u8> {
        let names: Vec<u8> = files.iter().flat_map(|(n, _)| n.bytes().chain([0])).collect();
        let mut b = magic.to_vec();
        b.extend((files.len() as u32).to_le_bytes());
        b.extend((names.len() as u32).to_le_bytes());
        b.extend([0; 4]);
        let (mut at, mut name) = (0u64, 0u32);
        for (n, data) in files {
            let mut e = at.to_le_bytes().to_vec();
            e.extend((data.len() as u64).to_le_bytes());
            e.extend(name.to_le_bytes());
            e.resize(entry, 0);
            b.extend(e);
            at += data.len() as u64;
            name += n.len() as u32 + 1;
        }
        b.extend(names);
        files.iter().for_each(|(_, d)| b.extend(*d));
        b
    }
    pub fn nsp(files: &[(&str, &[u8])]) -> Vec<u8> {
        package(b"PFS0", 24, files)
    }
    pub fn xci(titles: usize, key_area: bool) -> Vec<u8> {
        let names: Vec<String> = (0..titles).map(|i| format!("{i}.cnmt.nca")).collect();
        let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).chain([("game.nca", &b"g"[..])]).collect();
        let secure = package(b"HFS0", 64, &files);
        let mut b = vec![0; if key_area { 0x1000 } else { 0 }];
        let start = b.len();
        b.resize(start + 0x200, 0);
        b[start + 0x100..start + 0x104].copy_from_slice(b"HEAD");
        b[start + 0x130..start + 0x138].copy_from_slice(&0x200u64.to_le_bytes());
        b.extend(package(b"HFS0", 64, &[("update", b""), ("secure", &secure)]));
        b
    }

    const ID: u64 = 0x01009B90006DC000;

    struct Pc {
        t: tempfile::TempDir,
        rom: PathBuf,
    }
    impl Pc {
        fn new(rom: &str, titles: usize) -> Pc {
            let t = tempfile::tempdir().unwrap();
            let rom = t.path().join("Maker 2").join(rom);
            fs::create_dir_all(rom.parent().unwrap()).unwrap();
            fs::write(&rom, xci(titles, false)).unwrap();
            Pc { t, rom }
        }
        fn beside(&self, name: &str, data: Vec<u8>) -> PathBuf {
            let p = self.rom.with_file_name(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, data).unwrap();
            p
        }
        fn choose(&self, learned: Option<u64>) -> Option<String> {
            choose(&self.t.path().join("data"), &self.rom, learned).unwrap()
        }
        fn list(&self) -> PathBuf {
            self.t.path().join("data/games/01009b90006dc000/updates.json")
        }
        fn selected(&self) -> String {
            serde_json::from_slice::<List>(&fs::read(self.list()).unwrap()).unwrap().selected
        }
        fn set(&self, selected: &str, paths: &[&Path]) {
            let l = List { selected: selected.into(), paths: paths.iter().map(|p| p.to_string_lossy().into_owned()).collect() };
            fs::write(self.list(), serde_json::to_vec(&l).unwrap()).unwrap();
        }
    }
    const ROM: &str = "MAKER 2 [01009B90006DC000]+[v3.0.1].xci";

    #[test]
    fn reads_names_and_lists() {
        assert_eq!(id_in_name("Maker 2 [01009B90006DC800][v393216][US](x).nsp"), Some(ID + 0x800));
        assert_eq!(id_in_name("Zelda v1.1.0 [UPDATED].xci"), None);
        let v = |n: &str| Version::in_name(n);
        assert_eq!(v("M [01009B90006DC800][v393216][US].nsp"), Version { number: Some(393216), shown: None });
        assert_eq!(v("SuperMarioMaker_2_v3.0.3_Update.nsp").shown, Some(vec![3, 0, 3]));
        assert_eq!(v("Z [01007EF00011E000][v1.6.0+2DLC].xci").shown, Some(vec![1, 6, 0]));
        assert_eq!(v("Mario Odyssey (Rev 3).xci"), Version::default());
        assert_eq!(v("a v1.10.0").compare(&v("a v1.9.2")), Some(Ordering::Greater));
        assert_eq!(v("a v1.10.0").compare(&v("a [v65536]")), None);
        let line = "00:00:00.510 |I| ModLoader QueryContentsDir: Searching mods for Application 01009B90006DC000 in \"/x\"";
        assert_eq!(id_in_line(line), Some(ID));
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("x.xci");
        for key_area in [false, true] {
            fs::write(&p, xci(2, key_area)).unwrap();
            assert_eq!(about(&p).titles, 2, "{key_area}");
        }
        // cut off, or something else altogether
        let whole = xci(2, false);
        for n in [0, 10, 0x104, 0x210, whole.len() - 40] {
            fs::write(&p, &whole[..n]).unwrap();
            assert!(about(&p).titles <= 2);
        }
        fs::write(&p, [&b"PFS0"[..], &[0xff; 60]].concat()).unwrap();
        assert!(inside(&p).is_empty());
    }

    #[test]
    fn the_newest_update_is_used() {
        let pc = Pc::new(ROM, 2);
        // only the one in the game's own file
        assert_eq!(pc.choose(None).unwrap(), "Ryujinx uses its update 3.0.1 (in the game's file)");
        assert_eq!(pc.selected(), pc.rom.to_string_lossy());
        assert_eq!(pc.choose(None), None, "once");
        // one beside it, then a newer one that has its id and number only inside
        let six = pc.beside("Maker 2 [01009B90006DC800][v393216][US].nsp", nsp(&[("a.cnmt.nca", b"x")]));
        assert!(pc.choose(None).unwrap().contains("v393216"));
        assert_eq!(pc.selected(), six.to_string_lossy());
        let xml = b"<ContentMeta><Type>Patch</Type><Id>0x01009b90006dc800</Id><Version>458752</Version></ContentMeta>";
        let seven = pc.beside("A_Maker_v3.0.3_Update.nsp", nsp(&[("01009b90006dc8000000000000000008.tik", b"t"), ("a.cnmt.xml", xml)]));
        assert!(pc.choose(None).unwrap().contains("3.0.3"));
        assert_eq!(pc.selected(), seven.to_string_lossy());
        // another game's update, add-ons, a compressed one: not for this
        pc.beside("Other [0100000000010800][v999999].nsp", nsp(&[]));
        pc.beside("Maker 2 DLC [01009B90006DD001][v999999].nsp", nsp(&[]));
        pc.beside("Maker 2 [01009B90006DC800][v999999].nsz", nsp(&[]));
        assert_eq!(pc.choose(None), None);
        // taken away: the next newest
        fs::remove_file(&seven).unwrap();
        assert!(pc.choose(None).unwrap().contains("v393216"));
    }

    #[test]
    fn a_choice_made_in_ryujinx_stays() {
        let pc = Pc::new(ROM, 2);
        let six = pc.beside("Maker 2 [01009B90006DC800][v393216].nsp", nsp(&[]));
        pc.choose(None).unwrap();
        // another one, or none
        pc.set(&pc.rom.to_string_lossy(), &[&pc.rom, &six]);
        assert_eq!(pc.choose(None), None);
        assert_eq!(pc.selected(), pc.rom.to_string_lossy());
        pc.set("", &[&pc.rom, &six]);
        assert_eq!(pc.choose(None), None);
        assert_eq!(pc.selected(), "");
        // Ryujinx listed its games and selected the one in the game's file: it didn't know six
        pc.set(&pc.rom.to_string_lossy(), &[&pc.rom]);
        assert!(pc.choose(None).unwrap().contains("v393216"));
        // the list came from another PC: its paths aren't here
        pc.set("/home/other/six.nsp", &[Path::new("/home/other/six.nsp")]);
        assert!(pc.choose(None).is_some());
        assert_eq!(pc.selected(), six.to_string_lossy());
    }

    #[test]
    fn no_update_or_no_id() {
        let pc = Pc::new("Maker 2 [01009B90006DC000][v0].xci", 1);
        assert_eq!(pc.choose(None), None);
        assert!(!pc.list().exists());
        // no id in the name: once it's known from an earlier start
        let pc = Pc::new("Maker 2 v1.1.0 [UPDATED].xci", 2);
        assert_eq!(pc.choose(None), None);
        assert!(pc.choose(Some(ID)).unwrap().contains("1.1.0"));
    }

    /// The games on a real shelf: STEAM_FAN_SWITCH=<folder> cargo test real_games -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_games() {
        for e in fs::read_dir(std::env::var("STEAM_FAN_SWITCH").unwrap()).unwrap().flatten() {
            let emu = crate::config::Emulator { extensions: vec!["nsp".into(), "xci".into()], ..Default::default() };
            let Some(rom) = crate::shelf::pick_rom(&e.path(), &emu).map(|r| e.path().join(r)) else {
                println!("{:?}: nothing to start", e.file_name());
                continue;
            };
            let own = about(&rom);
            let id = game_id(&rom, &own, None);
            // (a stand-in id, to see what a game without one has)
            let best = newest(&rom, id.unwrap_or(0), &own).map(|(p, v)| (p == rom, p.file_name().unwrap().to_owned(), v.text()));
            println!("{:?}: id {}, {} titles, update {best:?}", e.file_name(), id.map_or("?".into(), |i| format!("{i:016x}")), own.titles);
        }
    }
}
