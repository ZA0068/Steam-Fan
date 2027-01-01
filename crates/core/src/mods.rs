//! Mods, kept with their game: in the folder the game (or a mod manager) loads them from, on the
//! shelf, so every PC gets them the next time it plays.
//!
//! * `find` works out where a game wants its mods: a `mods` or `addons` folder it has already,
//!   SRB2's `addons`, or else a `Mods` folder made beside its program, for you or a mod manager.
//! * `plan` (on the PC) looks into what you picked, refuses files that are empty, cut off or
//!   nothing the game can load, and says where each file goes. The game's own files are never
//!   changed.
//! * `put` and `take` are the shelf's part (Steam-Fan-Server's, or a PC's that mounts the shelf).
//!   What was added is noted in `<shelf>/artwork/<game>/mods.json`, beside the game's checksums.
//!   A removed mod waits in the shelf's trash for 30 days.
//! * `follow` brings a PC's copy of the game in line before it's played: mods added since come
//!   from the shelf, removed ones go.
//! * `sonic_world`: Sonic World's versions, which load what lists of their own name.

use crate::config::Config;
use crate::db::Db;
use crate::integrity::{self, Manifest};
use crate::shelf::{self, Game};
use crate::transfer::{self, Cancel, Progress};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

mod sonic_world;
pub use sonic_world::World;

/// The notes about a game's mods on the shelf.
pub(crate) const NOTES: &str = "mods.json";
/// What a PC's copy of a game has of them (hidden from the game's own files, as all `.steam-fan*`).
pub(crate) const SEEN: &str = ".steam-fan-mods";
/// Folders games and mod managers load mods from, the likeliest first.
const NAMES: [&str; 5] = ["mods", "addons", "add-ons", "~mods", "modloader"];
/// Unity games with BepInEx load mods from this folder in it.
const BEPINEX: (&str, &str) = ("BepInEx", "plugins");
/// Folders inside a mods folder that sort them (Sonic Boll: `mods/character`, `mods/level`).
const KINDS: [&str; 31] = [
    "character", "characters", "char", "chars", "level", "levels", "language", "languages", "stage", "stages", "skin", "skins", "music", "sound", "sounds", "texture", "textures", "map",
    "maps", "world", "worlds", "tileset", "tilesets", "plugin", "plugins", "scripts", "voice", "voices", "theme", "themes", "menuthemes",
];
/// What SRB2 (and SRB2Kart) can load from `addons`.
const SRB2: [&str; 6] = ["pk3", "wad", "soc", "lua", "kart", "cfg"];
/// Files that come with a mod but aren't it.
const DOCS: [&str; 8] = ["txt", "md", "url", "pdf", "nfo", "rtf", "htm", "html"];
/// The file that says "this folder is a mod" to mod managers (HedgeModManager: mod.ini).
const CARDS: [&str; 5] = ["mod.ini", "mod.json", "modinfo.json", "manifest.json", "mod.toml"];
/// How deep a mods folder is looked for, and in how many folders at most.
const DEEP: usize = 4;
const LOOK_IN: usize = 600;

// ---------------------------------------------------------------- notes

/// One file of a mod, by its place in the game.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ModFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// Seconds since 1970.
    #[serde(default)]
    pub mtime: i64,
}

/// A mod Steam-Fan added.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Added {
    pub name: String,
    /// The link it came from, or the file's name.
    pub source: String,
    /// When (seconds since 1970).
    pub added: u64,
    pub files: Vec<ModFile>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Gone {
    pub path: String,
    pub at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Notes {
    /// The folder Steam-Fan made for a game without one ("": the game has its own).
    pub made: String,
    pub mods: Vec<Added>,
    /// Files taken away: a PC that has them drops them too.
    pub gone: Vec<Gone>,
    /// The game's own lists of mods that got lines for them (Sonic World).
    pub lists: Vec<Listed>,
    /// In a guest's notes about its own copy: the shelf's mods it took out of it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub without: Vec<String>,
}

/// A list of the game's own, as it's on the shelf now.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Listed {
    pub file: ModFile,
    /// The checksums it had before: a PC's copy with one of those wasn't changed on that PC.
    pub was: Vec<String>,
}

fn notes_path(cfg: &Config, g: &Game) -> PathBuf {
    integrity::manifest_path(cfg, g).with_file_name(NOTES)
}

/// The notes on the shelf (empty: no mods were added). Notes that can't be read are an error:
/// writing new ones over them would forget what was added.
pub fn notes(cfg: &Config, g: &Game) -> Result<Notes> {
    let p = notes_path(cfg, g);
    match fs::read(&p) {
        Ok(b) => serde_json::from_slice(&b).with_context(|| format!("the notes about its mods can't be read ({})", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Notes::default()),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", p.display())),
    }
}

fn save_json(p: &Path, v: &impl Serialize) -> Result<()> {
    fs::create_dir_all(p.parent().context("no folder")?)?;
    let tmp = p.with_extension("new");
    fs::write(&tmp, serde_json::to_vec_pretty(v)?).with_context(|| format!("cannot write {}", tmp.display()))?;
    fs::rename(&tmp, p)?;
    Ok(())
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Notes {
    /// Now, for a removal: later than any before it, also within one second (a PC drops what was
    /// removed since it last looked).
    fn next(&self) -> u64 {
        now().max(self.gone.iter().map(|x| x.at + 1).max().unwrap_or(0))
    }
}

fn secs(m: &fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

// ---------------------------------------------------------------- where mods go

/// Where a game's mods are, and what it can load.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Place {
    /// Inside the game: "addons", "SONIC BOLL 2.0 RELEASE/mods".
    pub folder: String,
    /// The game has no mods folder of its own: this one is Steam-Fan's.
    pub made: bool,
    /// Folders in it that sort mods: "character", "level".
    pub kinds: Vec<String>,
    /// The only file types the game loads (empty: not known).
    pub loads: Vec<String>,
    /// A Sonic World: how this version loads them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<World>,
}

impl Place {
    /// The folders with mods in them: `folder`, and what sorts them there; Sonic World's older
    /// versions have their extra stages beside it.
    fn areas(&self) -> Vec<(&str, Option<&str>)> {
        let mut v = vec![(self.folder.as_str(), None)];
        if let Some(w) = self.world.as_ref().filter(|w| !w.stages.is_empty() && !w.stages.starts_with(&format!("{}/", self.folder))) {
            v.push((w.stages.as_str(), Some("Stages")));
        }
        v
    }

    /// Which of those a file is in.
    fn area_of(&self, path: &str) -> Option<&str> {
        self.areas().into_iter().map(|a| a.0).find(|a| path.starts_with(&format!("{a}/")))
    }
}

fn names_in(dir: &Path) -> (Vec<String>, Vec<String>) {
    let (mut dirs, mut files) = (vec![], vec![]);
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with('.') || n == "@eaDir" || n == "#recycle" {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => dirs.push(n),
            Ok(t) if t.is_file() => files.push(n),
            _ => {}
        }
    }
    dirs.sort_by_key(|n| n.to_lowercase());
    files.sort_by_key(|n| n.to_lowercase());
    (dirs, files)
}

fn join(a: &str, b: &str) -> String {
    if a.is_empty() { b.to_string() } else { format!("{a}/{b}") }
}

/// Where the game in `root` wants its mods. `program`: what it starts, inside `root`.
pub fn find(root: &Path, program: &str, notes: &Notes) -> Place {
    let sorted_by = |folder: &str| -> Vec<String> { names_in(&root.join(folder)).0.into_iter().filter(|n| KINDS.contains(&n.to_lowercase().as_str())).collect() };
    let mut level = vec![String::new()];
    let mut looked = 0;
    let mut best: Option<(usize, String)> = None;
    for _ in 0..DEEP {
        let mut next = vec![];
        for at in &level {
            looked += 1;
            if looked > LOOK_IN {
                break;
            }
            let (dirs, files) = names_in(&root.join(at));
            // SRB2: its data beside the program
            if files.iter().any(|f| ["srb2.pk3", "srb2.srb"].contains(&f.to_lowercase().as_str())) {
                let own = dirs.iter().find(|d| d.eq_ignore_ascii_case("addons")).cloned().unwrap_or_else(|| "addons".into());
                return Place { folder: join(at, &own), loads: SRB2.iter().map(|s| s.to_string()).collect(), ..Default::default() };
            }
            if let Some(place) = sonic_world::detect(root, at, &dirs, &files) {
                return place;
            }
            for d in dirs {
                let mut rank = NAMES.iter().position(|n| d.eq_ignore_ascii_case(n));
                let mut path = join(at, &d);
                if d.eq_ignore_ascii_case(BEPINEX.0) {
                    rank = Some(NAMES.len());
                    path = as_on_disk(root, &join(&path, BEPINEX.1));
                }
                match rank {
                    Some(r) if path != notes.made && best.as_ref().is_none_or(|b| r < b.0) => best = Some((r, path)),
                    Some(_) => {}
                    None => next.push(path),
                }
            }
        }
        if best.is_some() {
            break;
        }
        level = next;
    }
    if let Some((_, folder)) = best {
        let kinds = sorted_by(&folder);
        return Place { folder, kinds, ..Default::default() };
    }
    if !notes.made.is_empty() {
        return Place { kinds: sorted_by(&notes.made), folder: notes.made.clone(), made: true, ..Default::default() };
    }
    let beside = program.replace('\\', "/").rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    Place { folder: join(&beside, "Mods"), made: true, ..Default::default() }
}

// ---------------------------------------------------------------- what a game has

/// One mod in the list.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Mod {
    /// What `remove` takes: its place in the game, or `mod:<name>` for one Steam-Fan added.
    pub key: String,
    pub name: String,
    /// The folder it's sorted into ("character").
    pub kind: String,
    pub files: usize,
    pub size: u64,
    /// Its files are empty: the download never finished, so the game can't load it.
    pub empty: bool,
    /// The game can't load this kind of file as it is (a .zip in SRB2's `addons`).
    pub unusable: bool,
    /// When Steam-Fan added it (0: it was there already, or put there by hand).
    pub added: u64,
    pub source: String,
    /// A guest added it, to its own copy of the game.
    pub mine: bool,
    /// The shelf has it, and a guest took it out of its copy (key: `off:<name>`).
    pub off: bool,
}

/// A game's mods, and where they go.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct State {
    pub place: Place,
    pub mods: Vec<Mod>,
    pub notes: Notes,
    /// Why they can't be changed now ("": they can). The list is this PC's copy then.
    pub why: String,
    /// This PC's folder with them ("": the game isn't on this PC, or has none).
    pub here: String,
}

struct OnDisk {
    path: String,
    size: u64,
}

fn files_under(root: &Path, rel: &str) -> Vec<OnDisk> {
    let base = root.join(rel);
    walkdir::WalkDir::new(&base)
        .sort_by_file_name()
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            let inside = e.path().strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
            (!integrity::ours(&inside)).then(|| OnDisk { size: e.metadata().map(|m| m.len()).unwrap_or(0), path: inside })
        })
        .collect()
}

fn ext(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

/// The mods in a copy of a game (the shelf's, or this PC's).
pub fn list(root: &Path, program: &str, notes: Notes) -> State {
    let place = find(root, program, &notes);
    let files: Vec<(&str, Option<&str>, OnDisk)> =
        place.areas().into_iter().filter(|(a, _)| root.join(a).is_dir()).flat_map(|(a, sort)| files_under(root, a).into_iter().map(move |f| (a, sort, f))).collect();
    let mut owner: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, m) in notes.mods.iter().enumerate() {
        for f in &m.files {
            owner.insert(&f.path, i);
        }
    }
    // (the mod, its files that hold something, those the game can load)
    let mut rows: BTreeMap<(u8, String), (Mod, usize, usize)> = BTreeMap::new();
    for (area, sort, f) in &files {
        let inside = &f.path[area.len() + 1..];
        let parts: Vec<&str> = inside.split('/').collect();
        let sorted = sort.is_none() && parts.len() > 1 && place.kinds.iter().any(|k| k == parts[0]);
        let kind = if sorted { parts[0].to_string() } else { sort.unwrap_or_default().to_string() };
        // the game's own lists and notes among them aren't mods
        let games_own = place.world.as_ref().map_or(inside.eq_ignore_ascii_case("mods.xml"), |w| sonic_world::is_games_own(w, inside, sorted));
        if games_own && !owner.contains_key(f.path.as_str()) {
            continue;
        }
        let (id, row) = match owner.get(f.path.as_str()) {
            Some(i) => {
                let m = &notes.mods[*i];
                ((0, m.name.clone()), Mod { key: format!("mod:{}", m.name), name: m.name.clone(), kind, added: m.added, source: m.source.clone(), ..Default::default() })
            }
            None => {
                let top = parts[..if sorted { 2 } else { 1 }].join("/");
                let name = top.rsplit('/').next().unwrap_or(&top).to_string();
                ((1, join(area, &top)), Mod { key: join(area, &top), name, kind, ..Default::default() })
            }
        };
        let (m, filled, usable) = rows.entry(id).or_insert((row, 0, 0));
        m.files += 1;
        m.size += f.size;
        *filled += usize::from(f.size > 0);
        // (a note beside the mods isn't something the game failed to load)
        *usable += usize::from(place.loads.is_empty() || loads(&place, &f.path) || ext(&f.path) == "txt");
    }
    let mut mods: Vec<Mod> = rows
        .into_values()
        .map(|(mut m, filled, usable)| {
            m.empty = filled == 0;
            m.unusable = !m.empty && usable == 0;
            m
        })
        .collect();
    mods.sort_by_key(|m| (m.kind.to_lowercase(), m.name.to_lowercase()));
    State { place, mods, notes, ..Default::default() }
}

fn loads(place: &Place, path: &str) -> bool {
    place.loads.iter().any(|l| *l == ext(path))
}

/// The mods of a game on the shelf (what Steam-Fan-Server answers).
pub fn on_shelf(cfg: &Config, g: &Game) -> Result<State> {
    let root = moddable(cfg, g)?;
    Ok(list(&root, &g.program, notes(cfg, g)?))
}

const NOT_HERE: &str = "download the game first: mods you add go into this PC's copy of it";

/// The game's folder on the shelf, for games that can have mods. (A guest's own small shelf: its
/// copy of the game.)
fn moddable(cfg: &Config, g: &Game) -> Result<PathBuf> {
    if !g.kind.is_program() {
        bail!("mods can be added to fan games, non-Steam games and recomps");
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    if cfg.own {
        // a guest's go into its copy of the game
        if !crate::library::is_installed(cfg, g) {
            bail!("{}", NOT_HERE);
        }
        return Ok(g.local_path(cfg));
    }
    let root = g.shelf_path(cfg);
    if root.is_file() {
        bail!("{} is a single program file: there's no folder to keep mods in", g.full_name());
    }
    if !root.is_dir() {
        bail!("{} is missing on the shelf", g.full_name());
    }
    Ok(root)
}

// ---------------------------------------------------------------- looking into what was picked

/// A mod ready to go: its files, laid out as they go in the game, in a folder of its own that's
/// removed when this is dropped.
pub struct Plan {
    pub name: String,
    pub dir: PathBuf,
    /// Something worth saying: files that were left out.
    pub note: String,
    _temp: Temp,
}

struct Temp(PathBuf);

impl Temp {
    fn new(base: &Path) -> Result<Temp> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = base.join(format!("{}-{}-{n}", std::process::id(), now()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).with_context(|| format!("cannot make {}", d.display()))?;
        Ok(Temp(d))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Copy a file, its date too.
fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to.parent().context("no folder")?)?;
    fs::copy(from, to).with_context(|| format!("copying {}", from.display()))?;
    if let (Ok(t), Ok(f)) = (fs::metadata(from).and_then(|m| m.modified()), fs::File::options().write(true).open(to)) {
        let _ = f.set_modified(t);
    }
    Ok(())
}

fn temp_base() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| crate::config::home().join(".cache")).join("steam-fan/mods")
}

fn litter(rel: &str) -> bool {
    rel.split('/').any(|p| {
        let l = p.to_lowercase();
        l == "__macosx" || l == "@eadir" || l == "thumbs.db" || l == "desktop.ini" || l == ".ds_store" || l.starts_with("._") || l.starts_with(".steam-fan")
    })
}

/// A web page saved under a mod's name: the download asked for a login or a click.
fn is_web_page(p: &Path) -> bool {
    use std::io::Read;
    let mut b = vec![];
    let _ = fs::File::open(p).map(|f| f.take(512).read_to_end(&mut b));
    let t = String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').trim_start().to_lowercase();
    t.starts_with("<!doctype html") || t.starts_with("<html")
}

/// Is this .pk3 whole? It's a zip, whose list of files is at its end: a cut-off one has none.
fn pk3_whole(p: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let r = (|| -> std::io::Result<bool> {
        let mut f = fs::File::open(p)?;
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(66_000)))?;
        let mut b = vec![];
        f.read_to_end(&mut b)?;
        Ok(b.windows(4).any(|w| w == b"PK\x05\x06"))
    })();
    r.unwrap_or(true)
}

fn unfinished(name: &str, why: &str) -> anyhow::Error {
    anyhow::anyhow!("{name} {why}: the download didn't finish. Download it again, then add it")
}

/// A file the game will load must be whole.
fn check_file(place: &Place, p: &Path, name: &str) -> Result<()> {
    if DOCS.contains(&ext(name).as_str()) || (!place.loads.is_empty() && !loads(place, name)) {
        return Ok(());
    }
    let len = fs::metadata(p)?.len();
    if len == 0 && !place.loads.is_empty() {
        return Err(unfinished(name, "is empty (0 bytes)"));
    }
    if is_web_page(p) {
        bail!("{name} is a web page, not a mod: the site wanted a login or a click. Download it in your browser, then add the file");
    }
    if ext(name) == "pk3" && !place.loads.is_empty() && !pk3_whole(p) {
        return Err(unfinished(name, "is cut off"));
    }
    Ok(())
}

/// Files in `dir`, relative, without clutter.
fn tree(dir: &Path) -> Vec<String> {
    files_under(dir, "").into_iter().map(|f| f.path).filter(|p| !litter(p)).collect()
}

/// The folder every file is in, if there's one ("CoolMod" of CoolMod/mod.ini), a readme beside it
/// aside. A mod manager's mod: the folder its mod.ini is in ("v2/CoolMod" of v2/CoolMod/mod.ini).
fn wrapper(files: &[String]) -> Option<String> {
    let doc = |f: &str| !f.contains('/') && DOCS.contains(&ext(f).as_str());
    let card = files
        .iter()
        .filter_map(|f| f.rsplit_once('/').filter(|(_, n)| CARDS.contains(&n.to_lowercase().as_str())).map(|(d, _)| d))
        .min_by_key(|d| d.matches('/').count());
    if let Some(d) = card {
        if files.iter().filter(|f| !DOCS.contains(&ext(f).as_str())).all(|f| f.starts_with(&format!("{d}/"))) {
            return Some(d.to_string());
        }
    }
    let mut tops = files.iter().filter(|f| !doc(f)).map(|f| f.split_once('/').map(|(a, _)| a));
    let first = tops.next()??;
    tops.all(|t| t == Some(first)).then(|| first.to_string())
}

/// A readable name for a mod from its file's: "CL_ModernSonic-V5.12.pk3" stays, "cool_mod.zip" → "cool mod".
fn name_from(source: &Path) -> String {
    let n = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let low = n.to_lowercase();
    let cut = [".tar.gz", ".tar.xz", ".tar.zst", ".tar.bz2", ".tgz", ".zip", ".7z", ".rar", ".tar", ".pk3", ".wad", ".soc", ".lua", ".kart"].iter().find(|e| low.ends_with(*e)).map_or(0, |e| e.len());
    n[..n.len() - cut].replace("%20", " ")
}

fn clean(name: &str) -> String {
    shelf::safe_name(&name.replace(['/', '\\'], "-")).trim_start_matches('.').trim().to_string()
}

/// Look into `source` (a file, an archive or a folder) and lay it out as it goes in the game.
/// `kind`: the sorting folder picked ("" : worked out). `name`: "" takes the file's.
pub fn plan(place: &Place, source: &Path, name: &str, kind: &str, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<Plan> {
    let shown = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !source.exists() {
        bail!("{} isn't there", source.display());
    }
    let archive = crate::import::is_archive(source);
    if source.is_file() {
        if fs::metadata(source)?.len() == 0 {
            return Err(unfinished(&shown, "is empty (0 bytes)"));
        }
        if archive && is_web_page(source) {
            bail!("{shown} is a web page, not a mod: the site wanted a login or a click. Download it in your browser, then add the file");
        }
    }
    if !kind.is_empty() && kind != "." && !place.kinds.iter().any(|k| k == kind) {
        bail!("{} has no folder called {kind}", place.folder);
    }
    let mut unpacked = vec![];
    let from = if archive {
        status("unpacking");
        let u = crate::import::unpack_whole(source, cancel, cb)?;
        let root = u.root.clone();
        unpacked.push(u);
        root
    } else {
        source.to_path_buf()
    };
    // (the file, its place in the mod). A folder you picked counts by its name: it's the mod's,
    // or it's a mods folder (or "character") itself
    let mut files: Vec<(PathBuf, String)> = if from.is_file() {
        vec![(from.clone(), shown.clone())]
    } else {
        let own = if archive { String::new() } else { shown.clone() };
        tree(&from).into_iter().map(|f| (from.join(&f), join(&own, &f))).collect()
    };
    let playable = |files: &[(PathBuf, String)]| {
        files.iter().any(|(_, r)| if place.loads.is_empty() { !crate::import::is_archive_name(r) && !DOCS.contains(&ext(r).as_str()) } else { loads(place, r) && ext(r) != "cfg" })
    };
    // an archive in the archive (or folder), and nothing the game loads beside it
    if from.is_dir() && !playable(&files) {
        let inner: Vec<(PathBuf, String)> = files.iter().filter(|(_, r)| crate::import::is_archive_name(r)).cloned().collect();
        for (p, r) in inner {
            status("unpacking");
            let u = crate::import::unpack_whole(&p, cancel, cb)?;
            files.retain(|(_, x)| *x != r);
            let more: Vec<_> = tree(&u.root).into_iter().map(|f| (u.root.join(&f), f)).collect();
            files.extend(more);
            unpacked.push(u);
        }
    }
    if files.is_empty() {
        bail!("there are no files in {shown}");
    }
    if files.iter().all(|(p, _)| fs::metadata(p).map_or(true, |m| m.len() == 0)) {
        return Err(unfinished(&shown, "holds only empty files (0 bytes)"));
    }
    if place.loads.iter().any(|l| l == "pk3") && !playable(&files) {
        let models = files.iter().any(|(_, r)| ["md2", "md3"].contains(&ext(r).as_str()) || r.to_lowercase().ends_with("models.dat"));
        bail!(
            "there's nothing in {shown} the game can load as an add-on (a .pk3, .wad, .soc or .lua file){}",
            if models { ". It holds 3D models: those go in the game's own models folder, by hand" } else { "" }
        );
    }
    let mut name = if name.trim().is_empty() { clean(&name_from(source)) } else { clean(name) };
    if name.is_empty() {
        name = "Mod".into();
    }
    let mut note = String::new();
    let rels: Vec<String> = files.iter().map(|f| f.1.clone()).collect();
    let world = match &place.world {
        Some(w) => sonic_world::lay_out(place, w, &files, &shown, &name)?,
        None => None,
    };
    if let (Some(w), None) = (place.world.as_ref().filter(|w| !w.finds && w.slots > 0), &world) {
        if kind.is_empty() || kind_of(place, "Characters").is_some_and(|k| k == kind) || kind_of(place, "Stages").is_some_and(|k| k == kind) {
            bail!("there's nothing in {shown} this version of the game can load: a character has a Character.xml in its folder{}", if w.stages.is_empty() { "" } else { ", a stage a Stage.xml" });
        }
    }
    let in_folder = world.is_none();
    let laid: Vec<(PathBuf, String)> = if let Some((laid, said)) = world {
        note = said;
        laid
    } else if place.loads.iter().any(|l| l == "pk3") {
        // SRB2: one add-on lies in the folder itself; several get a folder (its menu opens those)
        let real: Vec<&(PathBuf, String)> = files.iter().filter(|(_, r)| loads(place, r) && ext(r) != "cfg").collect();
        match (&real[..], mods_folder_in(&rels, place)) {
            ([one], _) => vec![(one.0.clone(), one.1.rsplit('/').next().unwrap_or(&one.1).to_string())],
            (_, Some(at)) => files.iter().filter_map(|(p, r)| Some((p.clone(), r.strip_prefix(&format!("{at}/"))?.to_string()))).collect(),
            _ => under(&files, &rels, &name),
        }
    } else if let Some(at) = mods_folder_in(&rels, place) {
        // it has the game's mods folder in it: what's in there goes in the game's
        let (inside, out): (Vec<_>, Vec<_>) = files.iter().cloned().partition(|(_, r)| r.starts_with(&format!("{at}/")));
        let left: Vec<String> = out.into_iter().map(|(_, r)| r).filter(|r| !DOCS.contains(&ext(r).as_str()) && !["png", "jpg"].contains(&ext(r).as_str())).collect();
        if !left.is_empty() {
            note = format!(
                "{} file{} outside its mods folder ({}{}) were left out: they'd change the game itself",
                left.len(),
                if left.len() == 1 { "" } else { "s" },
                left.iter().take(3).cloned().collect::<Vec<_>>().join(", "),
                if left.len() > 3 { "…" } else { "" }
            );
        }
        inside.into_iter().map(|(p, r)| (p, sorted_name(place, &r[at.len() + 1..]))).collect()
    } else if let Some(at) = kinds_in(&rels, place).filter(|_| kind.is_empty()) {
        // character/Tails/…: the game's own sorting folders
        let keep = |r: &str| r.strip_prefix(&at).map(|r| r.trim_start_matches('/').to_string()).filter(|r| r.split_once('/').is_some_and(|(k, _)| kind_of(place, k).is_some()));
        files.iter().filter_map(|(p, r)| Some((p.clone(), sorted_name(place, &keep(r)?)))).collect()
    } else if !place.kinds.is_empty() && kind.is_empty() {
        bail!("where does {shown} go? Pick one of the game's folders for mods ({}), then add it again", place.kinds.join(", "));
    } else {
        let put = if from.is_file() && files.len() == 1 { files.clone() } else { under(&files, &rels, &name) };
        put.into_iter().map(|(p, r)| (p, join(kind.trim_matches('.'), &r))).collect()
    };
    status("checking");
    for (p, r) in &laid {
        if cancel.is_cancelled() {
            bail!("stopped");
        }
        check_file(place, p, r.rsplit('/').next().unwrap_or(r))?;
    }
    // laid out in a folder of its own
    let temp = Temp::new(&temp_base())?;
    for (p, r) in &laid {
        if cancel.is_cancelled() {
            bail!("stopped");
        }
        let to = temp.0.join(safe(&if in_folder { join(&place.folder, r) } else { r.clone() })?);
        fs::create_dir_all(to.parent().context("no folder")?)?;
        // unpacked here already: moved. Your own files are copied, never moved
        if !unpacked.iter().any(|u| p.starts_with(&u.root)) || fs::rename(p, &to).is_err() {
            copy(p, &to)?;
        }
    }
    Ok(Plan { name, dir: temp.0.clone(), note, _temp: temp })
}

/// The files in a folder of the mod's own: the one they come in, or `name`.
fn under(files: &[(PathBuf, String)], rels: &[String], name: &str) -> Vec<(PathBuf, String)> {
    let wrap = wrapper(rels);
    let folder = wrap.as_deref().map(|w| clean(w.rsplit('/').next().unwrap_or(w))).filter(|w| !w.is_empty()).unwrap_or_else(|| name.to_string());
    files
        .iter()
        .map(|(p, r)| {
            let inner = wrap.as_ref().and_then(|w| r.strip_prefix(&format!("{w}/"))).unwrap_or(r);
            (p.clone(), join(&folder, inner))
        })
        .collect()
}

/// The shallowest folder in a mod that's named as the game's mods folder.
fn mods_folder_in(rels: &[String], place: &Place) -> Option<String> {
    let own = place.folder.rsplit('/').next().unwrap_or(&place.folder);
    let mut found: Vec<String> = rels
        .iter()
        .filter_map(|r| {
            let parts: Vec<&str> = r.split('/').collect();
            let i = parts[..parts.len() - 1].iter().position(|p| p.eq_ignore_ascii_case(own))?;
            Some(parts[..=i].join("/"))
        })
        .collect();
    found.sort_by_key(|f| (f.matches('/').count(), f.clone()));
    found.into_iter().next()
}

fn kind_of<'a>(place: &'a Place, name: &str) -> Option<&'a str> {
    let one = |s: &str| s.to_lowercase().trim_end_matches('s').to_string();
    place.kinds.iter().find(|k| k.eq_ignore_ascii_case(name)).or_else(|| place.kinds.iter().find(|k| one(k) == one(name))).map(|k| k.as_str())
}

/// The folder in a mod whose folders are the game's sorting folders ("" : the mod itself).
fn kinds_in(rels: &[String], place: &Place) -> Option<String> {
    let mut found: Vec<String> = rels
        .iter()
        .filter_map(|r| {
            let parts: Vec<&str> = r.split('/').collect();
            let i = parts[..parts.len() - 1].iter().position(|p| kind_of(place, p).is_some())?;
            Some(parts[..i].join("/"))
        })
        .collect();
    found.sort_by_key(|f| (if f.is_empty() { 0 } else { f.matches('/').count() + 1 }, f.clone()));
    found.into_iter().next()
}

/// `Characters/Tails/x` → `character/Tails/x`, as the game spells its folders.
fn sorted_name(place: &Place, rel: &str) -> String {
    match rel.split_once('/') {
        Some((k, rest)) => join(kind_of(place, k).unwrap_or(k), rest),
        None => rel.to_string(),
    }
}

/// A path that stays inside the game.
fn safe(rel: &str) -> Result<PathBuf> {
    let p = Path::new(rel);
    if rel.is_empty() || rel.contains('\\') || p.components().any(|c| !matches!(c, Component::Normal(_))) || integrity::ours(rel) {
        bail!("a file has a name that isn't allowed: {rel:?}");
    }
    Ok(p.to_path_buf())
}

// ---------------------------------------------------------------- the shelf's part

/// One change to a game's mods at a time.
static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A folder on the shelf for a mod that's arriving, removed again when dropped.
pub struct Arriving(Temp);

impl Arriving {
    pub fn new(cfg: &Config) -> Result<Arriving> {
        if !cfg.shelf_online() {
            bail!("the shelf isn't reachable");
        }
        Ok(Arriving(Temp::new(&cfg.shelf().join(crate::import::INCOMING))?))
    }
    pub fn dir(&self) -> &Path {
        &self.0 .0
    }
}

/// The path as it's on the disk already, whatever its capitals (Windows games, and the Windows
/// PCs that get them, don't tell `Mods` from `mods`).
pub(crate) fn as_on_disk(root: &Path, rel: &str) -> String {
    let mut out = String::new();
    for part in rel.split('/') {
        let dir = root.join(&out);
        let there = if dir.join(part).exists() {
            None
        } else {
            fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| n.to_lowercase() == part.to_lowercase())
        };
        out = join(&out, there.as_deref().unwrap_or(part));
    }
    out
}

/// Put a mod on the shelf with its game. `arrived` holds its files, laid out as in the game;
/// `sums` their checksums. One of the same name that Steam-Fan added is replaced.
pub fn put(cfg: &Config, g: &Game, arrived: &Path, sums: &Manifest, name: &str, source: &str) -> Result<String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let root = moddable(cfg, g)?;
    let mut notes = notes(cfg, g)?;
    let place = find(&root, &g.program, &notes);
    let name = clean(name);
    if name.is_empty() || sums.is_empty() {
        bail!("there's nothing to add");
    }
    let before = notes.mods.iter().position(|m| m.name.eq_ignore_ascii_case(&name));
    let mine: HashSet<String> = before.map(|i| notes.mods[i].files.iter().map(|f| f.path.clone()).collect()).unwrap_or_default();
    // everything is checked before anything moves
    let mut moves: Vec<(PathBuf, String, u64, String)> = vec![];
    for (rel, (size, hex)) in sums {
        safe(rel)?;
        let to = as_on_disk(&root, rel);
        if place.area_of(&to).is_none() {
            bail!("{rel} isn't in the game's mods folder ({}), so it wasn't added", place.folder);
        }
        let there = root.join(&to);
        if there.is_dir() {
            bail!("{to} is a folder in the game already: remove that one first");
        }
        if let Some(other) = notes.mods.iter().enumerate().find(|(i, m)| Some(*i) != before && m.files.iter().any(|f| f.path == to)) {
            bail!("{} has a {} too: remove that mod first", other.1.name, to.rsplit('/').next().unwrap_or(&to));
        }
        if let Ok(m) = fs::metadata(&there) {
            // an empty file (a download that never finished) or the same one: nothing is lost
            let same = m.len() == 0 || (m.len() == *size && integrity::hash_file(&there, &Cancel::default(), &mut |_| {}).is_ok_and(|h| h == *hex));
            if !mine.contains(&to) && !same {
                bail!("the game has a different {} already: remove that one first, if this is its new version", to.rsplit('/').next().unwrap_or(&to));
            }
        }
        moves.push((arrived.join(rel), to, *size, hex.clone()));
    }
    sonic_world::check_room(&root, &place, &moves.iter().map(|m| m.1.as_str()).collect::<Vec<_>>())?;
    let mut files = vec![];
    for (from, to, size, hex) in &moves {
        let dst = root.join(to);
        fs::create_dir_all(dst.parent().context("no folder")?)?;
        if fs::rename(from, &dst).is_err() {
            crate::library::move_path(from, &dst)?;
        }
        files.push(ModFile { path: to.clone(), size: *size, sha256: hex.clone(), mtime: fs::metadata(&dst).map(|m| secs(&m)).unwrap_or(0) });
    }
    // what its earlier version had and this one doesn't
    let at = notes.next();
    let new: HashSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
    let mut old: Vec<String> = mine.iter().filter(|p| !new.contains(p.as_str())).cloned().collect();
    // an empty file of this mod's name (a download that never finished) has nothing to keep
    let called = |f: &str| {
        let n = name_from(Path::new(f));
        n.eq_ignore_ascii_case(&name) || n.eq_ignore_ascii_case(&name_from(Path::new(source)))
    };
    old.extend(files_under(&root, &place.folder).into_iter().filter(|f| f.size == 0 && !new.contains(f.path.as_str()) && called(&f.path)).map(|f| f.path));
    for p in &old {
        let _ = fs::remove_file(root.join(p));
        tidy(&root, p, place.area_of(p).unwrap_or(&place.folder));
    }
    notes.gone.retain(|x| !new.contains(x.path.as_str()));
    notes.gone.extend(old.iter().map(|p| Gone { path: p.clone(), at }));
    if place.made {
        notes.made = place.folder.clone();
    }
    change_sums(cfg, g, &old, &files)?;
    let at = files.first().and_then(|f| place.area_of(&f.path)).unwrap_or(&place.folder).to_string();
    let added = Added { name: name.clone(), source: source.trim().to_string(), added: now(), files };
    match before {
        Some(i) => notes.mods[i] = added,
        None => notes.mods.push(added),
    }
    // noted before the game's lists change: what's there can always be removed again
    save_json(&notes_path(cfg, g), &notes)?;
    let mut said = if before.is_some() {
        format!("{name} was replaced: {} has the one you just added", g.full_name())
    } else {
        format!("{name} is with {} {}, in {at}", g.full_name(), cfg.put_where())
    };
    for x in relist(cfg, g, &root, &mut notes, &[])? {
        said.push_str(&format!(". {x}"));
    }
    if place.world.is_none() && root.join(as_on_disk(&root, &join(&place.folder, "Mods.xml"))).is_file() {
        said.push_str(". This version only loads what its Mods.xml names: add a line for it there");
    }
    Ok(said)
}

/// Bring the game's own lists on the shelf in line with the notes (Sonic World), which get what
/// the lists are now. Returns what to tell.
fn relist(cfg: &Config, g: &Game, root: &Path, notes: &mut Notes, extra: &[String]) -> Result<Vec<String>> {
    let place = find(root, &g.program, notes);
    if place.world.is_none() {
        return Ok(vec![]);
    }
    let sum = |rel: &str| integrity::hash_file(&root.join(rel), &Cancel::default(), &mut |_| {});
    let before: BTreeMap<String, String> = sonic_world::lists(root, &place).into_iter().filter_map(|l| Some((l.clone(), sum(&l).ok()?))).collect();
    let done = sonic_world::sync(root, &place, notes, extra)?;
    let mut new = vec![];
    for (rel, was) in before {
        let m = fs::metadata(root.join(&rel))?;
        let file = ModFile { size: m.len(), sha256: sum(&rel)?, mtime: secs(&m), path: rel };
        // also one that changed without this: a fresh copy of the game has its own again
        match notes.lists.iter_mut().find(|l| l.file.path == file.path) {
            Some(l) if l.file == file => continue,
            Some(l) => {
                l.was.extend([was, std::mem::take(&mut l.file.sha256)]);
                l.file = file.clone();
            }
            None if done.lists.contains(&file.path) => notes.lists.push(Listed { file: file.clone(), was: vec![was] }),
            None => continue,
        }
        new.push(file);
    }
    for l in &mut notes.lists {
        let now = l.file.sha256.clone();
        let mut seen = HashSet::new();
        l.was.retain(|w| *w != now && seen.insert(w.clone()));
    }
    if !new.is_empty() {
        change_sums(cfg, g, &[], &new)?;
        save_json(&notes_path(cfg, g), notes)?;
    }
    Ok(done.said)
}

/// Verify knows the mods too: their checksums join the game's (when it has them).
fn change_sums(cfg: &Config, g: &Game, gone: &[String], new: &[ModFile]) -> Result<()> {
    let p = integrity::manifest_path(cfg, g);
    let Some(mut m) = integrity::read(&p) else { return Ok(()) };
    for f in gone {
        m.remove(f);
    }
    for f in new {
        m.insert(f.path.clone(), (f.size, f.sha256.clone()));
    }
    integrity::write(&p, &m)
}

/// Remove the folders a file leaves empty, up to the mods folder (which stays).
fn tidy(root: &Path, rel: &str, stop: &str) {
    let mut cur = rel;
    while let Some((dir, _)) = cur.rsplit_once('/') {
        if dir == stop || !dir.starts_with(&format!("{stop}/")) || fs::remove_dir(root.join(dir)).is_err() {
            break;
        }
        cur = dir;
    }
}

/// A mod in the shelf's trash: enough to put it back.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Trashed {
    /// The game it's from.
    pub game: String,
    /// What Steam-Fan noted about it (None: it was there before, or put there by hand).
    pub note: Option<Added>,
    /// Its files, by their place in the game.
    pub files: Vec<String>,
}

/// Take a mod off the shelf, into its trash. Returns what to tell.
pub fn take(cfg: &Config, g: &Game, key: &str) -> Result<String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let root = moddable(cfg, g)?;
    let state = list(&root, &g.program, notes(cfg, g)?);
    let row = state.mods.iter().find(|m| m.key == key).context("that mod isn't with the game any more")?;
    let mut notes = state.notes.clone();
    let noted = key.strip_prefix("mod:").and_then(|n| notes.mods.iter().position(|m| m.name == n));
    let files: Vec<String> = match noted {
        Some(i) => notes.mods[i].files.iter().map(|f| f.path.clone()).filter(|p| root.join(p).is_file()).collect(),
        None => {
            let theirs: HashSet<&str> = notes.mods.iter().flat_map(|m| m.files.iter().map(|f| f.path.as_str())).collect();
            files_under(&root, key).into_iter().map(|f| f.path).filter(|p| !theirs.contains(p.as_str())).collect()
        }
    };
    let what = Trashed { game: g.id.clone(), note: noted.map(|i| notes.mods[i].clone()), files: files.clone() };
    // a copy among the saves (it was once put on a PC by hand) would bring it back
    crate::trash::put_mod(cfg, g, &row.name, row.size, what, &root, &g.save_path(cfg).join("game"))?;
    let at = notes.next();
    for f in &files {
        tidy(&root, f, state.place.area_of(f).unwrap_or(&state.place.folder));
        notes.gone.retain(|x| x.path != *f);
        notes.gone.push(Gone { path: f.clone(), at });
    }
    if let Some(i) = noted {
        notes.mods.remove(i);
    }
    change_sums(cfg, g, &files, &[])?;
    save_json(&notes_path(cfg, g), &notes)?;
    relist(cfg, g, &root, &mut notes, &[])?;
    let whose = if cfg.own { "the" } else { "the shelf's" };
    Ok(format!("{} was removed from {}; it's in {whose} trash for {} days (Settings > Trash puts it back)", row.name, g.full_name(), crate::trash::KEEP_DAYS))
}

/// Put a mod from the trash back in its game. `from`: its files, by their place in the game.
pub(crate) fn give_back(cfg: &Config, g: &Game, t: &Trashed, from: &Path) -> Result<()> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let root = moddable(cfg, g)?;
    for f in &t.files {
        safe(f)?;
        if root.join(as_on_disk(&root, f)).exists() {
            bail!("{} has a {} again: remove that one first", g.full_name(), f.rsplit('/').next().unwrap_or(f));
        }
    }
    let mut notes = notes(cfg, g)?;
    if let Some(n) = &t.note {
        if notes.mods.iter().any(|m| m.name.eq_ignore_ascii_case(&n.name)) {
            bail!("{} has a mod called {} again: remove that one first", g.full_name(), n.name);
        }
    }
    let mut back = vec![];
    for f in &t.files {
        let dst = root.join(f);
        fs::create_dir_all(dst.parent().context("no folder")?)?;
        crate::library::move_path(&from.join(f), &dst)?;
        let m = fs::metadata(&dst)?;
        back.push(ModFile { path: f.clone(), size: m.len(), sha256: integrity::hash_file(&dst, &Cancel::default(), &mut |_| {})?, mtime: secs(&m) });
    }
    let there: HashSet<&str> = t.files.iter().map(|s| s.as_str()).collect();
    notes.gone.retain(|x| !there.contains(x.path.as_str()));
    // noted from now on, also one that was put there by hand: PCs that dropped it get it again
    let place = find(&root, &g.program, &notes);
    notes.mods.push(match &t.note {
        Some(n) => Added { files: back.clone(), ..n.clone() },
        None => {
            let first = t.files.first().and_then(|f| f.strip_prefix(&format!("{}/", place.area_of(f)?))).unwrap_or("Mod");
            // (not the sorting folder's name)
            let own = first.split_once('/').filter(|(k, _)| place.kinds.iter().any(|x| x == k)).map_or(first, |(_, r)| r);
            let base = clean(own.split('/').next().unwrap_or(own));
            let name = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base} ({n})") }).find(|n| !notes.mods.iter().any(|m| m.name.eq_ignore_ascii_case(n))).unwrap_or(base.clone());
            Added { name, source: String::new(), added: now(), files: back.clone() }
        }
    });
    change_sums(cfg, g, &[], &back)?;
    save_json(&notes_path(cfg, g), &notes)?;
    relist(cfg, g, &root, &mut notes, &[])?;
    Ok(())
}

/// The shelf copy was replaced by a fresh download: the mods in the old copy (`old`) come along,
/// each where the new one has no file of that name. Copied: the old copy stays whole until
/// everything is there. Returns how many files.
pub fn carry_over(cfg: &Config, g: &Game, old: &Path, sums: &mut Manifest) -> Result<usize> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut notes = notes(cfg, g)?;
    let new = g.shelf_path(cfg);
    let place = find(old, &g.program, &notes);
    if !new.is_dir() || !place.areas().iter().any(|a| old.join(a.0).is_dir()) {
        return Ok(0);
    }
    // old place → new place; None: the fresh download has its own file there
    let mut moved: BTreeMap<String, Option<String>> = BTreeMap::new();
    for f in place.areas().into_iter().flat_map(|a| files_under(old, a.0)) {
        let to = as_on_disk(&new, &f.path);
        let dst = new.join(&to);
        if dst.exists() {
            moved.insert(f.path, None);
            continue;
        }
        copy(&old.join(&f.path), &dst)?;
        sums.insert(to.clone(), (f.size, integrity::hash_file(&dst, &Cancel::default(), &mut |_| {})?));
        moved.insert(f.path, Some(to));
    }
    let before = notes.clone();
    for m in &mut notes.mods {
        m.files.retain_mut(|f| match moved.get(&f.path) {
            Some(Some(to)) => {
                f.path = to.clone();
                true
            }
            Some(None) => false,
            // added while the game was being downloaded: in the new copy already
            None => new.join(&f.path).is_file(),
        });
    }
    notes.mods.retain(|m| !m.files.is_empty());
    if notes != before {
        save_json(&notes_path(cfg, g), &notes)?;
    }
    // the fresh copy's own lists name none of them
    let named = sonic_world::still_named(old, &place, &new, &find(&new, &g.program, &notes));
    relist(cfg, g, &new, &mut notes, &named)?;
    for l in &notes.lists {
        if let Some(s) = sums.get_mut(&l.file.path) {
            *s = (l.file.size, l.file.sha256.clone());
        }
    }
    Ok(moved.values().flatten().count())
}

// ---------------------------------------------------------------- a PC's part

/// The mods of a game, from the shelf or its server.
pub fn state(cfg: &Config, g: &Game) -> Result<State> {
    if cfg.guest() {
        return guests_state(cfg, g);
    }
    if cfg.server_mode() {
        crate::remote::mods_ready(cfg)?;
        return crate::remote::mods(cfg, g);
    }
    on_shelf(cfg, g)
}

/// The files of the mods a guest added to its copy of a game, by their place in the save area.
pub(crate) fn files_added(mine: &Config, g: &Game) -> HashSet<String> {
    let n = notes(mine, g).unwrap_or_default();
    n.mods.into_iter().flat_map(|m| m.files).map(|f| format!("game/{}", f.path)).collect()
}

/// A guest's copy of a game has the shelf's mods, without those it took out, and its own. Its
/// notes about them are on its own small shelf (`Config::mine`).
fn together(theirs: Notes, own: &Notes) -> Notes {
    let mut all = theirs;
    let (out, kept): (Vec<Added>, Vec<Added>) = all.mods.into_iter().partition(|m| own.without.contains(&m.name));
    all.mods = kept;
    all.mods.extend(own.mods.iter().cloned());
    // (long ago: only the game's own lists still have to lose them)
    all.gone.extend(out.into_iter().flat_map(|m| m.files).map(|f| Gone { path: f.path, at: 0 }));
    if all.made.is_empty() {
        all.made = own.made.clone();
    }
    all
}

fn guests_state(cfg: &Config, g: &Game) -> Result<State> {
    if !g.kind.is_program() {
        bail!("mods can be added to fan games, non-Steam games and recomps");
    }
    if !crate::library::is_installed(cfg, g) {
        crate::remote::mods_ready(cfg)?;
        return Ok(State { why: NOT_HERE.into(), ..crate::remote::mods(cfg, g)? });
    }
    let own = notes(&cfg.mine(), g)?;
    let theirs = shelf_notes(cfg, g)?.unwrap_or_default();
    let out: Vec<Added> = theirs.mods.iter().filter(|m| own.without.contains(&m.name)).cloned().collect();
    let mut s = list(&g.local_path(cfg), &g.program, together(theirs, &own));
    for m in &mut s.mods {
        m.mine = m.key.strip_prefix("mod:").is_some_and(|n| own.mods.iter().any(|x| x.name == n));
    }
    s.mods.extend(out.into_iter().map(|m| Mod { key: format!("off:{}", m.name), files: m.files.len(), size: m.files.iter().map(|f| f.size).sum(), added: m.added, source: m.source, name: m.name, off: true, ..Default::default() }));
    Ok(s)
}

/// A guest takes one of the shelf's mods out of its copy of the game, or puts it back in.
fn leave_out(cfg: &Config, g: &Game, name: &str, out: bool) -> Result<()> {
    let mine = cfg.mine();
    {
        let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        let mut own = notes(&mine, g)?;
        if !out && own.mods.iter().any(|m| m.name.eq_ignore_ascii_case(name)) {
            bail!("your own {name} is in its place: take that one out first");
        }
        own.without.retain(|n| n != name);
        if out {
            own.without.push(name.to_string());
        }
        save_json(&notes_path(&mine, g), &own)?;
    }
    follow(cfg, g, true)?;
    Ok(())
}

/// Put back a mod of the shelf's that this guest had taken out of its copy. `key`: `off:<name>`.
pub fn bring_back(cfg: &Config, db: &Db, g: &Game, key: &str) -> Result<String> {
    let name = key.strip_prefix("off:").filter(|_| cfg.guest()).context("that mod wasn't taken out")?;
    not_running(cfg, g)?;
    leave_out(cfg, g, name, false)?;
    let msg = format!("{name} is in {} again", g.full_name());
    db.log(&g.id, &msg);
    Ok(msg)
}

fn not_running(cfg: &Config, g: &Game) -> Result<()> {
    let local = g.local_path(cfg);
    if local.exists() && crate::launch::game_running(&local) {
        bail!("{} seems to be running (or a program is open in its folder); close it first", g.full_name());
    }
    Ok(())
}

/// `state` for showing them: when the shelf or its server can't tell, this PC's copy does, and
/// `why` says why nothing can be changed now. None: this game can't have mods.
pub fn look(cfg: &Config, g: &Game) -> Option<State> {
    if !g.kind.is_program() {
        return None;
    }
    let local = g.local_path(cfg);
    let mut s = match state(cfg, g) {
        Ok(s) => s,
        Err(e) => {
            let mut s = if local.is_dir() { list(&local, &g.program, Notes::default()) } else { State::default() };
            s.why = format!("{e:#}");
            s
        }
    };
    let here = local.join(&s.place.folder);
    if !s.place.folder.is_empty() && here.is_dir() {
        s.here = here.to_string_lossy().into_owned();
    }
    Some(s)
}

/// Add a mod from a file, an archive, a folder or a link; this PC's copy of the game gets it too.
pub fn add(cfg: &Config, db: &Db, g: &Game, source: &str, name: &str, kind: &str, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    let source = source.trim();
    let link = source.starts_with("http://") || source.starts_with("https://");
    if source.is_empty() {
        bail!("pick a file or a folder, or paste a link");
    }
    let st = state(cfg, g)?;
    if cfg.guest() {
        // straight into its copy of the game
        if !st.why.is_empty() {
            bail!("{}", st.why);
        }
        not_running(cfg, g)?;
    }
    let r = (|| -> Result<String> {
        let file = if link {
            status("downloading");
            crate::source::fetch_or(source, "Download it in your browser, then add the file it saves.", cancel, cb)?
        } else {
            PathBuf::from(source)
        };
        let p = plan(&st.place, &file, name, kind, cancel, status, cb)?;
        let from = if link { source.to_string() } else { file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() };
        if let Some(m) = st.mods.iter().find(|m| cfg.guest() && !m.mine && !m.off && m.key.starts_with("mod:") && m.name.eq_ignore_ascii_case(clean(&p.name).as_str())) {
            bail!("{} came with the game from the shelf: take that one out first, to use yours instead", m.name);
        }
        let mut msg = if cfg.server_mode() && !cfg.guest() {
            crate::remote::mod_send(cfg, g, &p.dir, &p.name, &from, cancel, status, cb)?
        } else {
            let to = cfg.writable();
            status(if to.own { "putting it in the game" } else { "putting it on the shelf" });
            let there = Arriving::new(&to)?;
            transfer::copy_tree(&p.dir, there.dir(), &|_| false, cancel, cb)?;
            let sums = integrity::hash_tree(there.dir(), cancel, cb)?;
            put(&to, g, there.dir(), &sums, &p.name, &from)?
        };
        if !p.note.is_empty() {
            msg.push_str(&format!(". {}", p.note));
        }
        Ok(msg)
    })();
    if link {
        crate::source::downloads_dir_clean();
    }
    let msg = r?;
    db.log(&g.id, &msg);
    here_too(cfg, db, g, status);
    Ok(msg)
}

/// Remove a mod; this PC's copy of the game loses it too.
pub fn remove(cfg: &Config, db: &Db, g: &Game, key: &str, status: &mut dyn FnMut(&str)) -> Result<String> {
    not_running(cfg, g)?;
    status("moving it to the trash");
    let shelfs = key.strip_prefix("mod:").filter(|n| cfg.guest() && !notes(&cfg.mine(), g).is_ok_and(|own| own.mods.iter().any(|m| m.name == *n)));
    let msg = if let Some(name) = shelfs {
        // the shelf's own stays there: only this PC's copy goes without it
        leave_out(cfg, g, name, true)?;
        format!("{name} is out of {} on this PC (the shelf still has it)", g.full_name())
    } else if cfg.guest() {
        take(&cfg.mine(), g, key)?
    } else if cfg.server_mode() { crate::remote::mod_remove(cfg, g, key)? } else { take(cfg, g, key)? };
    db.log(&g.id, &msg);
    here_too(cfg, db, g, status);
    Ok(msg)
}

fn here_too(cfg: &Config, db: &Db, g: &Game, status: &mut dyn FnMut(&str)) {
    if crate::library::is_installed(cfg, g) {
        status("this PC's copy");
        if let Err(e) = follow(cfg, g, true) {
            db.log(&g.id, &format!("this PC's copy didn't get the change yet (it does before the next Play): {e:#}"));
        }
    }
}

/// What a PC's copy of a game had of its mods last time.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    /// path → sha256
    files: BTreeMap<String, String>,
    /// removals up to then are done (seconds since 1970)
    gone: u64,
}

/// The notes, from the shelf or its server. None: they can't be asked now (or the server is too
/// old to have any).
fn shelf_notes(cfg: &Config, g: &Game) -> Result<Option<Notes>> {
    if cfg.server_mode() {
        if !crate::remote::server_knows(cfg, crate::remote::MODS) {
            return Ok(None);
        }
        return crate::remote::mod_notes(cfg, g).map(Some);
    }
    if !cfg.shelf_online() {
        return Ok(None);
    }
    notes(cfg, g).map(Some)
}

/// The game was just copied to this PC, its mods with it: what's put over them next (your
/// settings, from the saves) is newer than the shelf's, and stays.
pub fn fresh_copy(cfg: &Config, g: &Game) -> Result<()> {
    if !g.kind.is_program() {
        return Ok(());
    }
    let Some(n) = shelf_notes(cfg, g)? else { return Ok(()) };
    let local = g.local_path(cfg);
    let seen = Seen {
        files: n.mods.iter().flat_map(|m| &m.files).filter(|f| fs::metadata(local.join(&f.path)).is_ok_and(|m| m.len() == f.size)).map(|f| (f.path.clone(), f.sha256.clone())).collect(),
        gone: n.gone.iter().map(|x| x.at).max().unwrap_or(0),
    };
    if !n.mods.is_empty() || !n.gone.is_empty() {
        fs::write(local.join(SEEN), serde_json::to_vec(&seen)?)?;
    }
    Ok(())
}

/// Bring this PC's copy of a game in line with its mods on the shelf. `fetch` false: only what
/// was removed goes (before a backup, which would take it for something new). Returns how many
/// files came and went.
pub fn follow(cfg: &Config, g: &Game, fetch: bool) -> Result<(usize, usize)> {
    if !g.kind.is_program() {
        return Ok((0, 0));
    }
    let local = g.local_path(cfg);
    if !local.is_dir() {
        return Ok((0, 0));
    }
    let Some(mut notes) = shelf_notes(cfg, g)? else { return Ok((0, 0)) };
    // a guest's own ones, and those it took out
    let own = if cfg.guest() { self::notes(&cfg.mine(), g)? } else { Notes::default() };
    let mine: HashSet<&str> = own.mods.iter().flat_map(|m| m.files.iter().map(|f| f.path.as_str())).collect();
    let all = cfg.guest().then(|| together(notes.clone(), &own));
    let (out, kept): (Vec<Added>, Vec<Added>) = std::mem::take(&mut notes.mods).into_iter().partition(|m| own.without.contains(&m.name));
    notes.mods = kept;
    let seen_path = local.join(SEEN);
    let mut seen: Seen = fs::read(&seen_path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if notes.mods.is_empty() && notes.gone.is_empty() && seen.files.is_empty() && out.is_empty() {
        return Ok((0, 0));
    }
    let wanted: BTreeMap<&str, &ModFile> = notes.mods.iter().flat_map(|m| m.files.iter().map(|f| (f.path.as_str(), f))).filter(|(p, _)| !mine.contains(p)).collect();
    let (mut came, mut went) = (0, 0);
    // removed since this PC last looked
    let newest = notes.gone.iter().map(|x| x.at).max().unwrap_or(0);
    let mut drop: Vec<&str> = notes.gone.iter().filter(|x| x.at > seen.gone).map(|x| x.path.as_str()).collect();
    drop.extend(seen.files.keys().map(|s| s.as_str()).filter(|p| !wanted.contains_key(p)));
    drop.extend(out.iter().flat_map(|m| m.files.iter().map(|f| f.path.as_str())));
    drop.sort_unstable();
    drop.dedup();
    for p in drop.into_iter().filter(|p| !wanted.contains_key(p) && !mine.contains(p)) {
        let rel = safe(p)?;
        if local.join(&rel).is_file() {
            fs::remove_file(local.join(&rel)).with_context(|| format!("removing {p}"))?;
            went += 1;
            if let Some((dir, _)) = p.split_once('/') {
                tidy(&local, p, dir);
            }
        }
        // this PC's copy of the save area sends everything the server doesn't have
        if cfg.server_mode() {
            let _ = fs::remove_file(g.save_path(cfg).join("game").join(&rel));
        }
    }
    seen.gone = seen.gone.max(newest);
    if fetch {
        for f in wanted.values() {
            let to = local.join(safe(&f.path)?);
            let there = fs::metadata(&to).ok().filter(|m| m.is_file());
            let have = match &there {
                None => false,
                // got it before: a difference is what the game wrote into it
                Some(_) if seen.files.get(&f.path) == Some(&f.sha256) => true,
                Some(m) if m.len() == f.size && secs(m) == f.mtime => true,
                Some(m) => m.len() == f.size && integrity::hash_file(&to, &Cancel::default(), &mut |_| {})? == f.sha256,
            };
            if !have {
                fetch_file(cfg, g, f, &to)?;
                came += 1;
            }
            seen.files.insert(f.path.clone(), f.sha256.clone());
        }
    }
    seen.files.retain(|p, _| wanted.contains_key(p.as_str()));
    // the game's own lists of them: the shelf's, unless this PC's was changed here (then only the
    // lines for these mods come and go)
    let place = find(&local, &g.program, &notes);
    if place.world.is_some() {
        for l in notes.lists.iter().filter(|_| fetch) {
            let to = local.join(safe(&l.file.path)?);
            let Ok(have) = integrity::hash_file(&to, &Cancel::default(), &mut |_| {}) else { continue };
            if l.was.contains(&have) {
                // beside it first: when it can't be had, this PC's stays (and gets its lines below)
                let side = to.with_file_name(".list.steam-fan-part");
                if fetch_file(cfg, g, &l.file, &side).is_ok() {
                    fs::rename(&side, &to)?;
                }
            }
        }
        sonic_world::sync(&local, &place, all.as_ref().unwrap_or(&notes), &[])?;
    }
    fs::write(&seen_path, serde_json::to_vec(&seen)?)?;
    Ok((came, went))
}

fn fetch_file(cfg: &Config, g: &Game, f: &ModFile, to: &Path) -> Result<()> {
    if cfg.server_mode() {
        crate::remote::mod_file(cfg, g, f, to)?;
    } else {
        let part = to.with_file_name(format!(".{}.steam-fan-part", to.file_name().context("no name")?.to_string_lossy()));
        copy(&g.shelf_path(cfg).join(&f.path), &part)?;
        fs::rename(&part, to)?;
    }
    if integrity::hash_file(to, &Cancel::default(), &mut |_| {})? != f.sha256 {
        let _ = fs::remove_file(to);
        bail!("{} doesn't match its checksum: Verify the game, or add the mod again", f.path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use crate::shelf::Platform;

    fn put_file(p: &Path, bytes: &[u8]) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }

    /// A .pk3 is a zip: this one is whole.
    fn pk3(p: &Path, inside: &str) {
        zip_of(p, &[(inside, "x")]);
    }

    fn zip_of(p: &Path, files: &[(&str, &str)]) {
        use std::io::Write;
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut z = zip::ZipWriter::new(fs::File::create(p).unwrap());
        for (n, c) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(c.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }

    struct World {
        _env: std::sync::MutexGuard<'static, ()>,
        t: tempfile::TempDir,
        cfg: Config,
        db: Db,
    }

    impl World {
        fn new() -> World {
            let env = crate::env_lock();
            let t = tempfile::tempdir().unwrap();
            std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
            std::env::set_var("XDG_CACHE_HOME", t.path().join("cache"));
            let cfg = Config { shelf: t.path().join("shelf").to_string_lossy().into(), fan_local: t.path().join("pc").to_string_lossy().into(), ..Default::default() };
            let db = Db::open_default().unwrap();
            World { _env: env, t, cfg, db }
        }
        fn game(&self, rel: &str, program: &str, files: &[&str]) -> Game {
            for f in files {
                put_file(&self.cfg.shelf().join("fangames").join(rel).join(f), b"game");
            }
            Game {
                id: Game::make_id(Kind::Fan, "", rel),
                kind: Kind::Fan,
                rel: rel.into(),
                system: String::new(),
                name: rel.rsplit('/').next().unwrap().into(),
                version: String::new(),
                group: "Sonic".into(),
                program: program.into(),
                platform: Platform::Windows,
                appid: 0,
                buildid: String::new(),
                installdir: String::new(),
                size: 0,
                built: 0, packed: false,
            }
        }
        fn srb2(&self) -> Game {
            self.game("Sonic/SRB2", "srb2win.exe", &["srb2win.exe", "srb2.pk3", "addons/KL_Old.pk3"])
        }
        fn download(&self, name: &str) -> PathBuf {
            self.t.path().join("Downloads").join(name)
        }
        fn add(&self, g: &Game, file: &Path, kind: &str) -> Result<String> {
            add(&self.cfg, &self.db, g, &file.to_string_lossy(), "", kind, &Cancel::default(), &mut |_| {}, &mut |_| {})
        }
        fn drop(&self, g: &Game, key: &str) -> Result<String> {
            remove(&self.cfg, &self.db, g, key, &mut |_| {})
        }
        fn names(&self, g: &Game) -> Vec<String> {
            on_shelf(&self.cfg, g).unwrap().mods.into_iter().map(|m| if m.kind.is_empty() { m.name } else { format!("{}/{}", m.kind, m.name) }).collect()
        }
        fn install(&self, g: &Game) {
            crate::library::install(&self.cfg, &self.db, g, &Cancel::default(), &mut |_| {}).unwrap();
        }
    }

    #[test]
    fn srb2_gets_its_addons_where_its_menu_looks() {
        let w = World::new();
        let g = w.srb2();
        let shelf = g.shelf_path(&w.cfg);
        integrity::write(&integrity::manifest_path(&w.cfg, &g), &integrity::hash_tree(&shelf, &Cancel::default(), &mut |_| {}).unwrap()).unwrap();
        let st = on_shelf(&w.cfg, &g).unwrap();
        assert_eq!((st.place.folder.as_str(), st.place.made), ("addons", false));

        // one add-on: in the folder itself, your download stays where it is
        let one = w.download("CL_ModernSonic-V5.12.pk3");
        pk3(&one, "SOC/x");
        let said = w.add(&g, &one, "").unwrap();
        assert!(said.contains("CL_ModernSonic-V5.12 is with SRB2 on the shelf, in addons"), "{said}");
        assert!(shelf.join("addons/CL_ModernSonic-V5.12.pk3").is_file() && one.is_file());
        // one in a zip with a readme: the same. Several: a folder of their own
        let zipped = w.download("tails.zip");
        pk3(&w.download("t/CL_Tails.pk3"), "x");
        zip_bytes(&zipped, &[("Tails/readme.txt", b"hi".to_vec()), ("Tails/CL_Tails.pk3", fs::read(w.download("t/CL_Tails.pk3")).unwrap())]);
        w.add(&g, &zipped, "").unwrap();
        assert!(shelf.join("addons/CL_Tails.pk3").is_file() && !shelf.join("addons/readme.txt").exists());
        zip_of(&w.download("Pack.zip"), &[("a.lua", "a"), ("b.wad", "b"), ("readme.txt", "r")]);
        w.add(&g, &w.download("Pack.zip"), "").unwrap();
        assert!(shelf.join("addons/Pack/a.lua").is_file() && shelf.join("addons/Pack/b.wad").is_file());
        assert_eq!(w.names(&g), ["CL_ModernSonic-V5.12", "KL_Old.pk3", "Pack", "tails"]);
        // Verify knows them
        let sums = integrity::read(&integrity::manifest_path(&w.cfg, &g)).unwrap();
        assert!(sums.contains_key("addons/CL_Tails.pk3") && sums.contains_key("srb2.pk3"));
        assert!(integrity::check(&sums, &shelf, false, &Cancel::default(), &mut |_| {}).unwrap().ok());
        assert!(fs::read_dir(temp_base()).map_or(true, |mut d| d.next().is_none()), "nothing left behind");
        assert!(shelf::listing(&w.cfg.shelf().join(crate::import::INCOMING)).unwrap_or_default().is_empty());
    }

    fn zip_bytes(p: &Path, files: &[(&str, Vec<u8>)]) {
        use std::io::Write;
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut z = zip::ZipWriter::new(fs::File::create(p).unwrap());
        for (n, c) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(c).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn broken_downloads_are_refused_with_the_reason() {
        let w = World::new();
        let g = w.srb2();
        let no = |f: &Path, why: &str| {
            let e = format!("{:#}", w.add(&g, f, "").unwrap_err());
            assert!(e.contains(why), "{e}");
        };
        put_file(&w.download("empty.pk3"), b"");
        no(&w.download("empty.pk3"), "is empty (0 bytes)");
        put_file(&w.download("page.pk3"), b"\n<!DOCTYPE html><html>log in</html>");
        no(&w.download("page.pk3"), "is a web page, not a mod");
        put_file(&w.download("cut.pk3"), &[b'P'; 5000]);
        no(&w.download("cut.pk3"), "is cut off");
        zip_of(&w.download("models.zip"), &[("models/sonic.md3", "x")]);
        no(&w.download("models.zip"), "holds 3D models");
        zip_of(&w.download("holes.zip"), &[("a.pk3", ""), ("b.lua", "")]);
        no(&w.download("holes.zip"), "only empty files");
        no(&w.download("nothing.pk3"), "isn't there");
        assert_eq!(w.names(&g), ["KL_Old.pk3"], "nothing changed");
        // a different file of the same name in the game: not written over. An empty one: replaced
        pk3(&w.download("KL_Old.pk3"), "new");
        no(&w.download("KL_Old.pk3"), "already");
        fs::write(g.shelf_path(&w.cfg).join("addons/KL_Old.pk3"), b"").unwrap();
        assert!(on_shelf(&w.cfg, &g).unwrap().mods[0].empty);
        w.add(&g, &w.download("KL_Old.pk3"), "").unwrap();
        assert!(!on_shelf(&w.cfg, &g).unwrap().mods[0].empty);
        // also when the empty one was the archive it came in
        put_file(&g.shelf_path(&w.cfg).join("addons/VS_Zone-v1.zip"), b"");
        zip_of(&w.download("VS_Zone-v1.zip"), &[("zone.lua", "x")]);
        w.add(&g, &w.download("VS_Zone-v1.zip"), "").unwrap();
        assert!(g.shelf_path(&w.cfg).join("addons/zone.lua").is_file() && !g.shelf_path(&w.cfg).join("addons/VS_Zone-v1.zip").exists());
    }

    #[test]
    fn sorting_folders_are_used_or_asked_about() {
        let w = World::new();
        let g = w.game("Sonic/Boll", "RELEASE/Boll.exe", &["RELEASE/Boll.exe", "RELEASE/mods/character/mighty/a.png", "RELEASE/mods/level/- Mario/w1.txt"]);
        let shelf = g.shelf_path(&w.cfg);
        let st = on_shelf(&w.cfg, &g).unwrap();
        assert_eq!((st.place.folder.as_str(), st.place.kinds.join(" ")), ("RELEASE/mods", "character level".into()));
        assert_eq!(w.names(&g), ["character/mighty", "level/- Mario"]);
        // it says itself where it goes, with the game's own spelling
        zip_of(&w.download("tails.zip"), &[("Characters/Tails/t.png", "t"), ("readme.txt", "r")]);
        w.add(&g, &w.download("tails.zip"), "").unwrap();
        assert!(shelf.join("RELEASE/mods/character/Tails/t.png").is_file());
        // it doesn't: asked, then put where you say
        zip_of(&w.download("ray.zip"), &[("Ray/r.png", "r")]);
        let e = w.add(&g, &w.download("ray.zip"), "").unwrap_err().to_string();
        assert!(e.contains("Pick one") && e.contains("character, level"), "{e}");
        w.add(&g, &w.download("ray.zip"), "character").unwrap();
        assert!(shelf.join("RELEASE/mods/character/Ray/r.png").is_file());
        assert!(w.add(&g, &w.download("ray.zip"), "../..").is_err());
        // a mod with the mods folder in it, and files that would change the game
        zip_of(&w.download("big.zip"), &[("Big/mods/level/Hill/h.txt", "h"), ("Big/Boll.exe", "evil"), ("Big/readme.txt", "r")]);
        let said = w.add(&g, &w.download("big.zip"), "").unwrap();
        assert!(said.contains("1 file outside its mods folder"), "{said}");
        assert!(shelf.join("RELEASE/mods/level/Hill/h.txt").is_file());
        assert_eq!(fs::read(shelf.join("RELEASE/Boll.exe")).unwrap(), b"game");
    }

    /// A Sonic World with lists: `examples` of ori1 to ori6 in `lines` slots.
    fn sonic_world(w: &World, folder: &str, stages: &str, lines: u32, examples: u32) -> Game {
        let mut g = w.game(&format!("Sonic/Sonic World/{folder}"), "Sonic World.exe", &["Sonic World.exe", "GameArchive.swarc", "Mods/Voices/son/jump1.ogg", "Mods/Characters/reference -chars.txt"]);
        g.version = folder.into();
        let root = g.shelf_path(&w.cfg);
        let mut list = String::from("<?xml version=\"1.0\"?>\r\n<list>\r\n");
        for s in 1..=lines {
            list += &format!("\t<char slot=\"{s}\" folder=\"ori{}\"/>\r\n", (s - 1) % 6 + 1);
        }
        put_file(&root.join("Mods/Characters/Characters.xml"), format!("{list}</list>").as_bytes());
        for n in 1..=examples {
            put_file(&root.join(format!("Mods/Characters/ori{n}/Character.xml")), b"<char/>");
        }
        put_file(&root.join("Mods/Voices/Voices.xml"), b"<list>\r\n</list>");
        if !stages.is_empty() {
            put_file(&root.join(stages).join("Stages.xml"), b"<?xml version=\"1.0\"?>\r\n<stagelist>\r\n</stagelist>");
            put_file(&root.join(stages).join("reference.txt"), b"notes");
        }
        g
    }

    fn text(p: PathBuf) -> String {
        fs::read_to_string(p).unwrap()
    }

    #[test]
    fn sonic_worlds_lists_name_what_was_added() {
        let w = World::new();
        zip_of(&w.download("shadow_android.zip"), &[("Shadow Android/Character.xml", "<char/>"), ("Shadow Android/model/a.b3d", "m"), ("Shadow Android/voice/jump1.ogg", "v"), ("readme.txt", "r")]);
        zip_of(&w.download("angel.zip"), &[("Angel Island/Stage.xml", "<stage/>"), ("Angel Island/Media/thumbnail.png", "t")]);

        // Release 10: 26 slots, stages in Mods
        let ten = sonic_world(&w, "Sonic World Release 10", "Mods/Stages", 6, 6);
        let shelf = ten.shelf_path(&w.cfg);
        let before = text(shelf.join("Mods/Characters/Characters.xml"));
        // its own lists and notes aren't mods; the examples and the voice are
        assert_eq!(w.names(&ten), ["Characters/ori1", "Characters/ori2", "Characters/ori3", "Characters/ori4", "Characters/ori5", "Characters/ori6", "Voices/son"]);
        let said = w.add(&ten, &w.download("shadow_android.zip"), "").unwrap();
        assert!(said.contains("Shadow Android has character slot 7"), "{said}");
        assert!(shelf.join("Mods/Characters/Shadow Android/model/a.b3d").is_file());
        assert_eq!(text(shelf.join("Mods/Characters/Characters.xml")), before.replace("</list>", "\t<char slot=\"7\" folder=\"Shadow Android\"/>\r\n</list>"));
        let said = w.add(&ten, &w.download("angel.zip"), "").unwrap();
        assert!(said.contains("list of stages"), "{said}");
        assert!(text(shelf.join("Mods/Stages/Stages.xml")).contains("\t<stage name=\"Angel Island\"/>\r\n</stagelist>"));
        // added again: still one line
        w.add(&ten, &w.download("shadow_android.zip"), "").unwrap();
        assert_eq!(text(shelf.join("Mods/Characters/Characters.xml")).matches("Shadow").count(), 1);
        // removed: the list is as it was, and back from the trash it's named again
        w.drop(&ten, "mod:shadow_android").unwrap();
        assert_eq!(text(shelf.join("Mods/Characters/Characters.xml")), before);
        let trashed = crate::trash::list(&w.cfg).unwrap();
        let t = trashed.iter().find(|e| e.taken.is_some()).unwrap();
        give_back(&w.cfg, &ten, t.taken.as_ref().unwrap(), &w.cfg.shelf().join(".steam-fan-trash").join(&t.key).join("game")).unwrap();
        assert!(text(shelf.join("Mods/Characters/Characters.xml")).contains("slot=\"7\" folder=\"Shadow Android\""));

        // Release 9: every slot has an example; stages are beside Mods
        let nine = sonic_world(&w, "Sonic World Release 9", "Stages", 26, 6);
        w.add(&nine, &w.download("shadow_android.zip"), "").unwrap();
        w.add(&nine, &w.download("angel.zip"), "").unwrap();
        let root = nine.shelf_path(&w.cfg);
        assert!(text(root.join("Mods/Characters/Characters.xml")).contains("<char slot=\"7\" folder=\"Shadow Android\"/>"));
        assert!(root.join("Stages/Angel Island/Stage.xml").is_file() && text(root.join("Stages/Stages.xml")).contains("Angel Island"));
        assert!(w.names(&nine).contains(&"Stages/angel".to_string()), "{:?}", w.names(&nine));
        w.drop(&nine, "mod:angel").unwrap();
        assert!(!root.join("Stages/Angel Island").exists() && root.join("Stages/Stages.xml").is_file() && !text(root.join("Stages/Stages.xml")).contains("Angel"));

        // Release 7: six slots, an example makes room and comes back
        let seven = sonic_world(&w, "Sonic World Release 7", "Stages", 6, 6);
        let root = seven.shelf_path(&w.cfg);
        let before = text(root.join("Mods/Characters/Characters.xml"));
        let said = w.add(&seven, &w.download("shadow_android.zip"), "").unwrap();
        assert!(said.contains("slot 6 (the example ori6 was in it)"), "{said}");
        assert_eq!(text(root.join("Mods/Characters/Characters.xml")), before.replace("ori6", "Shadow Android"));
        w.drop(&seven, "mod:shadow_android").unwrap();
        assert_eq!(text(root.join("Mods/Characters/Characters.xml")), before);
        // seven characters don't fit: nothing is added
        let pack: Vec<String> = (1..=7).map(|n| format!("Pack/New {n}/Character.xml")).collect();
        zip_of(&w.download("pack.zip"), &pack.iter().map(|p| (p.as_str(), "<char/>")).collect::<Vec<_>>());
        let e = w.add(&seven, &w.download("pack.zip"), "").unwrap_err().to_string();
        assert!(e.contains("takes 6 characters"), "{e}");
        assert!(!root.join("Mods/Characters/New 1").exists() && text(root.join("Mods/Characters/Characters.xml")) == before);
        w.add(&ten, &w.download("pack.zip"), "").unwrap();
        assert!(text(shelf.join("Mods/Characters/Characters.xml")).contains("slot=\"14\" folder=\"New 7\""));
        // nothing it can load
        zip_of(&w.download("what.zip"), &[("Thing/a.bin", "a")]);
        assert!(w.add(&ten, &w.download("what.zip"), "").unwrap_err().to_string().contains("Character.xml"));
    }

    #[test]
    fn sonic_world_dx_finds_its_mods_itself_and_the_demo_takes_no_characters() {
        let w = World::new();
        let dx = w.game("Sonic/Sonic World/DX", "Sonic World DX.exe", &["Sonic World DX.exe", "Data/Base Mods/Classic Sonic/Character.xml"]);
        let root = dx.shelf_path(&w.cfg);
        let st = on_shelf(&w.cfg, &dx).unwrap();
        assert_eq!((st.place.folder.as_str(), st.place.made, st.mods.len()), ("Mods", false, 0));
        zip_of(&w.download("pack.zip"), &[("Pack/Characters/Shadow/Character.xml", "<char/>"), ("Pack/Characters/Rouge/Character.xml", "<char/>"), ("Pack/Stages/Hill/act1.xml", "<s/>"), ("Pack/tool.exe", "e")]);
        let said = w.add(&dx, &w.download("pack.zip"), "").unwrap();
        assert!(said.contains("1 file that belongs to no mod"), "{said}");
        assert!(["Shadow/Character.xml", "Rouge/Character.xml", "Hill/act1.xml"].iter().all(|p| root.join("Mods").join(p).is_file()) && !root.join("Mods/Characters").exists());
        // a theme and a voice whose files lie loose take the download's name
        zip_of(&w.download("Neon.zip"), &[("settings.xml", "<s/>"), ("Interface/Logo.png", "p")]);
        w.add(&dx, &w.download("Neon.zip"), "").unwrap();
        assert!(root.join("Mods/Neon/settings.xml").is_file());
        zip_of(&w.download("Ryan.zip"), &[("jump1.ogg", "o")]);
        assert!(w.add(&dx, &w.download("Ryan.zip"), "").unwrap().contains("mods.xml"));
        zip_of(&w.download("old.zip"), &[("T/Background.png", "p"), ("T/Logo.png", "p")]);
        assert!(w.add(&dx, &w.download("old.zip"), "").unwrap_err().to_string().contains("converted"));
        // what the game makes in there isn't a mod
        put_file(&root.join("Mods/mods.xml"), b"<mods/>");
        put_file(&root.join("Mods/Custom Music/a.ogg"), b"o");
        assert_eq!(w.names(&dx), ["Neon", "pack", "Ryan"]);

        let demo = sonic_world(&w, "Sonic World DX - SAGE 2020 Demo", "Stages", 26, 0);
        put_file(&demo.shelf_path(&w.cfg).join("Sonic World DX.exe"), b"x");
        zip_of(&w.download("shadow.zip"), &[("Shadow/Character.xml", "<char/>")]);
        assert!(w.add(&demo, &w.download("shadow.zip"), "").unwrap_err().to_string().contains("can't load those"));
        // Ultimate has room for many
        let u = sonic_world(&w, "Sonic World Ultimate", "Stages", 0, 0);
        put_file(&u.shelf_path(&w.cfg).join("StagesOfficial/Stages.xml"), b"<stagelist></stagelist>");
        assert_eq!(on_shelf(&w.cfg, &u).unwrap().place.world.unwrap().slots, 165);
        assert!(w.add(&u, &w.download("shadow.zip"), "").unwrap().contains("slot 1"));
    }

    #[test]
    fn every_pcs_list_follows_and_what_was_changed_there_stays() {
        let mut w = World::new();
        let g = sonic_world(&w, "Sonic World Release 10", "Mods/Stages", 6, 6);
        let list = "Mods/Characters/Characters.xml";
        let shelf = g.shelf_path(&w.cfg);
        for n in ["A", "B", "C"] {
            zip_of(&w.download(&format!("{n}.zip")), &[(&format!("{n}/Character.xml"), "<char/>")]);
        }
        let first = w.cfg.fan_local.clone();
        w.install(&g);
        w.cfg.fan_local = w.t.path().join("pc2").to_string_lossy().into();
        w.install(&g);
        // this PC's list was changed by hand
        let here = g.local_path(&w.cfg);
        put_file(&here.join("Mods/Characters/Mine/Character.xml"), b"<char/>");
        let mine = text(here.join(list)).replace("</list>", "\t<char slot=\"9\" folder=\"Mine\"/>\r\n</list>");
        put_file(&here.join(list), mine.as_bytes());

        let second = std::mem::replace(&mut w.cfg.fan_local, first);
        w.add(&g, &w.download("A.zip"), "").unwrap();
        w.add(&g, &w.download("B.zip"), "").unwrap();
        w.drop(&g, "mod:A").unwrap();
        w.add(&g, &w.download("C.zip"), "").unwrap();
        assert_eq!(text(g.local_path(&w.cfg).join(list)), text(shelf.join(list)), "the first PC has the shelf's");
        assert!(text(shelf.join(list)).contains("slot=\"7\" folder=\"C\""));
        assert!(!transfer::changed_files(&g.local_path(&w.cfg), &shelf, &|p| p.to_string_lossy() == SEEN).unwrap().iter().any(|p| p.ends_with("Characters.xml")), "not a save");

        w.cfg.fan_local = second;
        follow(&w.cfg, &g, true).unwrap();
        let now = text(here.join(list));
        assert!(["Mine", "\"B\"", "\"C\"", "ori6"].iter().all(|x| now.contains(x)) && !now.contains("\"A\""), "{now}");
        // removed on the shelf: only that line goes
        w.cfg.fan_local = w.t.path().join("pc3").to_string_lossy().into();
        w.drop(&g, "mod:B").unwrap();
        w.cfg.fan_local = w.t.path().join("pc2").to_string_lossy().into();
        follow(&w.cfg, &g, true).unwrap();
        assert_eq!(text(here.join(list)), now.lines().filter(|l| !l.contains("\"B\"")).collect::<Vec<_>>().join("\r\n"));

        // a fresh download has the list it was made with: what came along is named again, also
        // a character that was put there by hand
        put_file(&shelf.join("Mods/Characters/ByHand/Character.xml"), b"<char/>");
        let t = text(shelf.join(list)).replace("</list>", "\t<char slot=\"20\" folder=\"ByHand\"/>\r\n</list>");
        put_file(&shelf.join(list), t.as_bytes());
        let old = shelf.with_file_name("old");
        fs::rename(&shelf, &old).unwrap();
        let g = sonic_world(&w, "Sonic World Release 10", "Mods/Stages", 6, 6);
        let mut sums = integrity::hash_tree(&shelf, &Cancel::default(), &mut |_| {}).unwrap();
        carry_over(&w.cfg, &g, &old, &mut sums).unwrap();
        let t = text(shelf.join(list));
        assert!(t.contains("\"C\"") && t.contains("ByHand") && !t.contains("\"B\""), "{t}");
        assert_eq!(sums[list].1, integrity::hash_file(&shelf.join(list), &Cancel::default(), &mut |_| {}).unwrap());
        follow(&w.cfg, &g, true).unwrap();
        assert!(text(here.join(list)).contains("Mine"));
    }

    #[test]
    fn a_game_without_a_mods_folder_gets_one_beside_its_program() {
        let w = World::new();
        let g = w.game("Sonic/P-06", "Build/P-06.exe", &["Build/P-06.exe", "Build/P-06_Data/x.dll"]);
        let shelf = g.shelf_path(&w.cfg);
        let st = on_shelf(&w.cfg, &g).unwrap();
        assert_eq!((st.place.folder.as_str(), st.place.made), ("Build/Mods", true));
        assert!(!shelf.join("Build/Mods").exists(), "only looking makes nothing");
        // a mod manager's mod: the folder with mod.ini is the mod
        zip_of(&w.download("Super v2.zip"), &[("Super v2/SuperSonic/mod.ini", "[Desc]"), ("Super v2/SuperSonic/disk/a.bin", "a"), ("Super v2/readme.txt", "r")]);
        w.add(&g, &w.download("Super v2.zip"), "").unwrap();
        assert!(shelf.join("Build/Mods/SuperSonic/mod.ini").is_file() && shelf.join("Build/Mods/SuperSonic/disk/a.bin").is_file());
        // a folder, and an archive in an archive
        put_file(&w.download("Shadow/shadow.bin"), b"s");
        w.add(&g, &w.download("Shadow"), "").unwrap();
        assert!(shelf.join("Build/Mods/Shadow/shadow.bin").is_file() && w.download("Shadow/shadow.bin").is_file());
        zip_of(&w.download("in/inner.zip"), &[("Silver/s.bin", "s")]);
        zip_bytes(&w.download("outer.zip"), &[("readme.txt", b"r".to_vec()), ("inner.zip", fs::read(w.download("in/inner.zip")).unwrap())]);
        w.add(&g, &w.download("outer.zip"), "").unwrap();
        assert!(w.names(&g).contains(&"outer".to_string()));
        assert!(walkdir::WalkDir::new(shelf.join("Build/Mods")).into_iter().flatten().any(|e| e.file_name() == "s.bin"));
        let st = on_shelf(&w.cfg, &g).unwrap();
        assert!(st.place.made, "still Steam-Fan's own folder");
    }

    #[test]
    fn a_removed_mod_goes_from_every_pc_and_can_come_back() {
        let mut w = World::new();
        let g = w.srb2();
        w.install(&g);
        let (shelf, pc) = (g.shelf_path(&w.cfg), g.local_path(&w.cfg));
        pk3(&w.download("CL_Sonic.pk3"), "x");
        w.add(&g, &w.download("CL_Sonic.pk3"), "").unwrap();
        assert!(pc.join("addons/CL_Sonic.pk3").is_file(), "this PC's copy gets it at once");
        // another PC, that got the game when both mods were there
        let other = Config { fan_local: w.t.path().join("pc2").to_string_lossy().into(), ..w.cfg.clone() };
        crate::library::install(&other, &w.db, &g, &Cancel::default(), &mut |_| {}).unwrap();
        let there = g.local_path(&other);
        assert!(there.join("addons/CL_Sonic.pk3").is_file() && there.join("addons/KL_Old.pk3").is_file());

        w.drop(&g, "mod:CL_Sonic").unwrap();
        w.drop(&g, "addons/KL_Old.pk3").unwrap();
        assert!(w.names(&g).is_empty() && shelf.join("addons").is_dir());
        assert!(!pc.join("addons/CL_Sonic.pk3").exists() && !pc.join("addons/KL_Old.pk3").exists());
        // the other PC backs up its saves: the mods aren't taken for saves, and are gone there
        put_file(&there.join("srb2sav.ssg"), b"save");
        crate::saves::backup(&other, &g).unwrap();
        let saves = g.save_path(&w.cfg).join("game");
        assert!(saves.join("srb2sav.ssg").is_file() && !saves.join("addons").exists() && !saves.join(SEEN).exists());
        assert!(!there.join("addons/CL_Sonic.pk3").exists() && !there.join("addons/KL_Old.pk3").exists());
        // put there by hand afterwards, on that PC: it stays
        pk3(&there.join("addons/KL_Old.pk3"), "mine");
        follow(&other, &g, true).unwrap();
        assert!(there.join("addons/KL_Old.pk3").is_file());
        fs::remove_file(there.join("addons/KL_Old.pk3")).unwrap();

        // back from the trash, on both PCs too
        crate::library::refresh_after_adding(&w.cfg, &mut w.db, &g.shelf_path(&w.cfg)).unwrap();
        let bin = crate::trash::list(&w.cfg).unwrap();
        assert_eq!(bin.len(), 2);
        assert_eq!(bin[0].mod_of, "SRB2");
        for e in &bin {
            assert!(crate::trash::restore(&w.cfg, &mut w.db, &e.key).unwrap().contains("is back in SRB2"));
        }
        assert!(crate::trash::list(&w.cfg).unwrap().is_empty());
        assert_eq!(w.names(&g).len(), 2);
        for c in [&w.cfg, &other] {
            follow(c, &g, true).unwrap();
            assert!(g.local_path(c).join("addons/CL_Sonic.pk3").is_file() && g.local_path(c).join("addons/KL_Old.pk3").is_file());
        }
    }

    #[test]
    fn settings_a_mod_wrote_stay_and_a_new_version_replaces_the_old() {
        let w = World::new();
        let g = w.game("Sonic/P-06", "P-06.exe", &["P-06.exe"]);
        let pc = g.local_path(&w.cfg);
        w.install(&g);
        let v = |n: &str, files: &[(&str, &str)]| {
            let _ = fs::remove_file(w.download(n));
            zip_of(&w.download(n), files);
            w.add(&g, &w.download(n), "").unwrap()
        };
        v("Cool.zip", &[("Cool/set.ini", "volume=1"), ("Cool/old.bin", "1")]);
        fs::write(pc.join("Mods/Cool/set.ini"), "volume=9, mine").unwrap();
        follow(&w.cfg, &g, true).unwrap();
        assert_eq!(fs::read_to_string(pc.join("Mods/Cool/set.ini")).unwrap(), "volume=9, mine");
        // also through the backup, removing the copy and playing again
        crate::library::remove(&w.cfg, &w.db, &g).unwrap();
        w.install(&g);
        follow(&w.cfg, &g, true).unwrap();
        assert_eq!(fs::read_to_string(pc.join("Mods/Cool/set.ini")).unwrap(), "volume=9, mine");
        // its next version, under the same name
        let said = v("Cool.zip", &[("Cool/new.bin", "2"), ("Cool/set.ini", "volume=1")]);
        assert!(said.contains("was replaced"), "{said}");
        assert!(pc.join("Mods/Cool/new.bin").is_file() && !pc.join("Mods/Cool/old.bin").exists());
        assert_eq!(w.names(&g), ["Cool"]);
    }

    #[test]
    fn mods_come_along_when_the_game_is_downloaded_again_or_renamed() {
        let mut w = World::new();
        let g = w.srb2();
        crate::library::refresh_after_adding(&w.cfg, &mut w.db, &g.shelf_path(&w.cfg)).unwrap();
        pk3(&w.download("CL_Sonic.pk3"), "x");
        w.add(&g, &w.download("CL_Sonic.pk3"), "").unwrap();
        zip_of(&w.download("SRB2-new.zip"), &[("srb2win.exe", "new"), ("srb2.pk3", "new"), ("Addons/readme.txt", "r")]);
        let fresh = w.download("SRB2-new.zip");
        crate::library::redownload(&w.cfg, &mut w.db, &g, None, Some(&fresh), &Cancel::default(), &mut |_| {}, &mut |_| {}).unwrap();
        let shelf = g.shelf_path(&w.cfg);
        assert_eq!(fs::read(shelf.join("srb2.pk3")).unwrap(), b"new");
        assert!(shelf.join("Addons/CL_Sonic.pk3").is_file() && shelf.join("Addons/KL_Old.pk3").is_file(), "one folder, as the new copy spells it");
        let st = on_shelf(&w.cfg, &g).unwrap();
        assert!(st.mods.iter().any(|m| m.key == "mod:CL_Sonic" && m.added > 0));
        let sums = integrity::read(&integrity::manifest_path(&w.cfg, &g)).unwrap();
        assert!(sums.contains_key("Addons/CL_Sonic.pk3"));
        // renamed: the notes go with it
        let id = crate::library::relocate(&w.cfg, &mut w.db, &g, Kind::Fan, "Sonic", "Robo Blast", "").unwrap();
        let ng = w.db.games().unwrap().into_iter().find(|x| x.id == id).unwrap();
        assert!(on_shelf(&w.cfg, &ng).unwrap().mods.iter().any(|m| m.key == "mod:CL_Sonic"));
    }
}
