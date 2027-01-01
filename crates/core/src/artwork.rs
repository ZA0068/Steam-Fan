//! Game artwork: covers, banners, logos and icons.
//!
//! Where a picture comes from, first match wins:
//! 1. `<shelf>/artwork/<game>/cover.png` etc.: set in the app (picked from
//!    SteamGridDB or uploaded by you). Kept on the shelf, so every PC gets it.
//! 2. A picture you put in the game's own folder: `cover.*`, `folder.*`, `boxart.*`,
//!    `hero.*`, `logo.*`, `icon.*` (and icons inside the program, or an `.ico`).
//!
//! A copy of each picture is kept on this PC (`~/.local/share/steam-fan/art/`),
//! so the app and Steam show it even when the NAS is off. The same pictures are
//! copied into Steam's own artwork folder, so Steam's library shows them too.

use crate::config::{secrets, Config};
use crate::shelf::{listing, Game, Kind};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Art {
    /// Portrait cover (600x900), the library grid.
    Cover,
    /// Wide banner behind the game page (1920x620).
    Hero,
    /// Transparent logo drawn over the banner.
    Logo,
    /// Small square icon.
    Icon,
    /// Landscape capsule (920x430), used by Steam's "recent games" row.
    Wide,
}

impl Art {
    pub fn all() -> [Art; 5] {
        [Art::Cover, Art::Hero, Art::Logo, Art::Icon, Art::Wide]
    }
    pub fn name(self) -> &'static str {
        match self {
            Art::Cover => "cover",
            Art::Hero => "hero",
            Art::Logo => "logo",
            Art::Icon => "icon",
            Art::Wide => "wide",
        }
    }
    pub fn parse(s: &str) -> Option<Art> {
        Art::all().into_iter().find(|a| a.name() == s)
    }
    /// Other file names people use for the same picture inside a game folder.
    fn folder_names(self) -> &'static [&'static str] {
        match self {
            Art::Cover => &["cover", "folder", "boxart", "box", "poster", "grid"],
            Art::Hero => &["hero", "background", "banner", "fanart"],
            Art::Logo => &["logo", "clearlogo"],
            Art::Icon => &["icon"],
            Art::Wide => &["wide", "header", "capsule"],
        }
    }
    /// File name in Steam's `config/grid` folder (without extension).
    fn steam_name(self, appid: u32) -> String {
        match self {
            Art::Cover => format!("{appid}p"),
            Art::Wide => format!("{appid}"),
            Art::Hero => format!("{appid}_hero"),
            Art::Logo => format!("{appid}_logo"),
            Art::Icon => format!("{appid}_icon"),
        }
    }
}

pub(crate) const EXTS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

pub(crate) fn is_image(name: &str) -> Option<&'static str> {
    let l = name.to_lowercase();
    EXTS.iter().copied().find(|e| l.ends_with(&format!(".{e}")))
}

// ---------------------------------------------------------------- places

fn art_base(cfg: &Config, g: &Game, rel: &str) -> PathBuf {
    let base = cfg.shelf().join("artwork");
    match g.kind {
        Kind::Rom => base.join("roms").join(&g.system).join(rel),
        Kind::Steam => base.join("steam").join(g.appid.to_string()),
        k => base.join(k.folder()).join(rel),
    }
}

/// `<shelf>/artwork/<kind folder>/<game>`: pictures and info, shared by all versions of a game.
pub fn shelf_dir(cfg: &Config, g: &Game) -> PathBuf {
    art_base(cfg, g, &g.title_rel())
}

/// `<shelf>/artwork/<kind folder>/<game>/<version>`: what belongs to one version (its checksums).
pub fn version_dir(cfg: &Config, g: &Game) -> PathBuf {
    art_base(cfg, g, &g.rel)
}

/// The copy on this PC.
pub fn cache_dir(g: &Game) -> PathBuf {
    crate::config::data_dir().join("art").join(format!("{:08x}", crc32fast::hash(g.title_id().as_bytes())))
}

/// Move what's in `src` into `dst`: its files (pictures, info) and its screenshots, each only
/// where `dst` has none of that name yet; `skip` names stay. `src` is removed when it's left empty.
pub(crate) fn merge_into(src: &Path, dst: &Path, skip: &[&str]) -> Result<()> {
    let Ok(items) = listing(src) else { return Ok(()) };
    for e in items.iter().filter(|e| !skip.contains(&e.name.as_str())) {
        let (a, b) = (src.join(&e.name), dst.join(&e.name));
        if e.is_file {
            if !b.exists() {
                fs::create_dir_all(dst)?;
                fs::rename(&a, &b).with_context(|| format!("cannot move {} to {}", a.display(), b.display()))?;
            }
        } else if e.is_dir && e.name == "screenshots" {
            if b.exists() {
                merge_into(&a, &b, &[])?;
            } else {
                fs::create_dir_all(dst)?;
                fs::rename(&a, &b).with_context(|| format!("cannot move {} to {}", a.display(), b.display()))?;
            }
        }
    }
    let _ = fs::remove_dir(src);
    Ok(())
}

/// The game's checksums and the notes about its mods: they stay with the version they're about.
const OF_THE_FILES: [&str; 2] = [crate::integrity::FILE, crate::mods::NOTES];

fn move_notes(from: &Path, to: &Path) {
    for f in OF_THE_FILES {
        move_file(&from.join(f), &to.join(f));
    }
}

fn move_file(a: &Path, b: &Path) {
    if a.is_file() && !b.exists() && b.parent().map_or(false, |p| fs::create_dir_all(p).is_ok()) {
        let _ = fs::rename(a, b);
    }
}

/// A game moved (`g` became `ng`, `library::relocate`): its pictures, info, screenshots and
/// checksums follow, to where they belong now.
/// * `title_there`: `ng` is a version of a game that was already there (its pictures stay the game's)
/// * `last`: `g` was the last version of its game
pub(crate) fn carry(cfg: &Config, g: &Game, ng: &Game, title_there: bool, last: bool) -> Result<()> {
    use crate::library::move_path;
    use crate::own;
    let (old_t, new_t) = (shelf_dir(cfg, g), shelf_dir(cfg, ng));
    match (g.version.is_empty(), ng.version.is_empty()) {
        // a game, moved or renamed
        (true, true) => {
            move_path(&old_t, &new_t)?;
            let _ = move_path(&cache_dir(g), &cache_dir(ng));
        }
        // a game becoming a version
        (true, false) => {
            if old_t == new_t {
                // of itself: its pictures stay the game's, its checksums are the version's
                move_notes(&old_t, &version_dir(cfg, ng));
            } else if title_there {
                // of another game: what it had becomes the version's own
                move_notes(&old_t, &version_dir(cfg, ng));
                merge_into(&old_t, &own::dir(cfg, ng), &[])?;
                let _ = move_path(&cache_dir(g), &own::cache(ng));
            } else {
                // the first version of a new game: its pictures become the game's
                move_path(&old_t, &new_t)?;
                move_notes(&new_t, &version_dir(cfg, ng));
                let _ = move_path(&cache_dir(g), &cache_dir(ng));
            }
        }
        // a version becoming a game of its own: its own pictures become the game's
        (false, true) => {
            let vd = version_dir(cfg, g);
            move_notes(&vd, &new_t);
            merge_into(&own::dir(cfg, g), &new_t, &[])?;
            if last {
                merge_into(&old_t, &new_t, &[])?;
            }
            let _ = fs::remove_dir(&vd);
            let _ = fs::remove_dir(&old_t);
            let _ = move_path(&own::cache(g), &cache_dir(ng));
        }
        // a version moving to another game (or its game renamed)
        (false, false) => {
            let (vd, nvd) = (version_dir(cfg, g), version_dir(cfg, ng));
            if nvd != vd {
                move_path(&vd, &nvd)?;
            }
            if last && old_t != new_t {
                if title_there {
                    merge_into(&old_t, &own::dir(cfg, ng), &[])?;
                } else {
                    merge_into(&old_t, &new_t, &[])?;
                }
            }
            let _ = fs::remove_dir(&old_t);
            let _ = move_path(&own::cache(g), &own::cache(ng));
        }
    }
    Ok(())
}

/// A folder of versions told it holds different games (`separate`), or the other way round:
/// each one's pictures, info and screenshots go where they're read from now. Games that had
/// none of their own keep showing the pictures they showed until now (the old game's).
/// `art` is the folder's artwork folder; `names` its game folders.
pub(crate) fn split_art(art: &Path, names: &[String], separate: bool) -> Result<()> {
    let shared = pictures_in(art);
    for n in names {
        let d = art.join(n);
        if separate {
            merge_into(&d.join("own"), &d, &[])?;
            if pictures_in(&d).is_empty() && !shared.is_empty() {
                fs::create_dir_all(&d)?;
                for (_, p) in &shared {
                    let _ = fs::copy(p, d.join(p.file_name().unwrap()));
                }
            }
        } else {
            merge_into(&d, &d.join("own"), &["own", OF_THE_FILES[0], OF_THE_FILES[1]])?;
        }
    }
    Ok(())
}

/// Pictures and info that were set on one version (before versions were shown as one game)
/// become the whole game's, when it has none yet. Returns whether anything was taken.
pub fn adopt_version_art(cfg: &Config, title: &Game, versions: &[Game]) -> bool {
    let dst = shelf_dir(cfg, title);
    if !pictures_in(&dst).is_empty() {
        return false;
    }
    for v in versions {
        let src = version_dir(cfg, v);
        let pics = pictures_in(&src);
        if pics.is_empty() {
            continue;
        }
        if fs::create_dir_all(&dst).is_err() {
            return false;
        }
        for (_, p) in pics {
            let _ = fs::copy(&p, dst.join(p.file_name().unwrap()));
        }
        for extra in ["info.toml"] {
            if src.join(extra).is_file() && !dst.join(extra).exists() {
                let _ = fs::copy(src.join(extra), dst.join(extra));
            }
        }
        let shots = src.join("screenshots");
        if shots.is_dir() && !dst.join("screenshots").exists() {
            let _ = crate::transfer::copy_tree(&shots, &dst.join("screenshots"), &|_: &Path| false, &crate::transfer::Cancel::default(), &mut |_| {});
        }
        return true;
    }
    false
}

pub(crate) fn pictures_in(dir: &Path) -> Vec<(String, PathBuf)> {
    listing(dir)
        .map(|l| {
            l.into_iter()
                .filter(|e| e.is_file)
                .filter_map(|e| {
                    let ext = is_image(&e.name)?;
                    let stem = e.name[..e.name.len() - ext.len() - 1].to_lowercase();
                    Some((stem, dir.join(&e.name)))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn pick(pics: &[(String, PathBuf)], stems: &[&str]) -> Option<PathBuf> {
    stems.iter().find_map(|s| pics.iter().find(|(stem, _)| stem == s).map(|(_, p)| p.clone()))
}

/// A picture of this kind in a folder.
pub fn pick_in(dir: &Path, art: Art) -> Option<PathBuf> {
    pick(&pictures_in(dir), &[art.name()])
}

/// The picture shown on this PC, if there is one (fast: no network).
pub fn local(g: &Game, art: Art) -> Option<PathBuf> {
    shown_in(&cache_dir(g), art)
}

/// The same, for a picture folder on this PC: a guest's own (`mine`), else the shelf's.
pub fn shown_in(cache: &Path, art: Art) -> Option<PathBuf> {
    let one = |pics: Vec<(String, PathBuf)>| pick(&pics, &[art.name()]);
    one(crate::mine::pictures(cache)).or_else(|| pick_in(cache, art)).or_else(|| one(crate::mine::found(cache)))
}

/// Every picture on the shelf for a game: what was set in the app first, then
/// pictures in the game's own folder. A few folder listings, no deep walk.
pub fn shelf_pictures(cfg: &Config, g: &Game) -> Vec<(Art, PathBuf)> {
    let set = pictures_in(&shelf_dir(cfg, g));
    let (inside, extra, icons) = if g.kind == Kind::Steam {
        (vec![], vec![], vec![])
    } else {
        let src = g.shelf_path(cfg);
        let dir = if src.is_file() { src.parent().map(Path::to_path_buf).unwrap_or(src) } else { src };
        let items = listing(&dir).unwrap_or_default();
        let has = |n: &str| items.iter().any(|e| e.is_dir && e.name.eq_ignore_ascii_case(n));
        (
            pictures_in(&dir),
            if has(".steam-fan") { pictures_in(&dir.join(".steam-fan")) } else { vec![] },
            if has("Icons") { pictures_in(&dir.join("Icons")) } else { vec![] },
        )
    };
    Art::all()
        .into_iter()
        .filter_map(|art| {
            let p = pick(&set, &[art.name()])
                .or_else(|| pick(&inside, art.folder_names()))
                .or_else(|| pick(&extra, &[art.name()]))
                .or_else(|| if art == Art::Icon { pick(&icons, &["icon"]) } else { None })?;
            Some((art, p))
        })
        .collect()
}

pub fn on_shelf(cfg: &Config, g: &Game, art: Art) -> Option<PathBuf> {
    shelf_pictures(cfg, g).into_iter().find(|(a, _)| *a == art).map(|(_, p)| p)
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.len() == y.len() && x.modified().ok() <= y.modified().ok(),
        _ => false,
    }
}

fn clear_cached(g: &Game, art: Art) {
    for e in EXTS {
        let _ = fs::remove_file(cache_dir(g).join(format!("{}.{e}", art.name())));
    }
    forget_views(&cache_dir(g), art.name());
}

/// Bring the shelf's pictures for one game to this PC. Returns true if anything changed.
/// Not while a change made here waits for the shelf (it would be undone).
pub fn mirror(cfg: &Config, g: &Game) -> bool {
    if crate::pending::waiting(&g.title_id()) {
        return false;
    }
    if cfg.server_mode() {
        return crate::remote::fetch_art(cfg, g).unwrap_or(false);
    }
    let mut changed = false;
    let found = shelf_pictures(cfg, g);
    let _ = fs::create_dir_all(cache_dir(g)); // also marks the game as looked at
    for art in Art::all() {
        match found.iter().find(|(a, _)| *a == art) {
            Some((_, src)) => {
                let ext = is_image(&src.to_string_lossy()).unwrap_or("png");
                let dst = cache_dir(g).join(format!("{}.{ext}", art.name()));
                if !same_file(src, &dst) {
                    clear_cached(g, art);
                    if fs::copy(src, &dst).is_ok() {
                        changed = true;
                    }
                }
            }
            None if art == Art::Icon && local(g, Art::Icon).is_none() => {
                // nothing chosen: the icon inside the program, or an .ico in the game folder
                if let Some(p) = crate::icons::icon_for(cfg, g) {
                    if fs::copy(&p, cache_dir(g).join("icon.png")).is_ok() {
                        changed = true;
                    }
                }
            }
            None => {}
        }
    }
    if mirror_extras(cfg, g) {
        changed = true;
    }
    changed
}

/// Has this game's artwork been looked for on this PC before?
pub fn mirrored(g: &Game) -> bool {
    cache_dir(g).is_dir()
}

/// A picture as Steam-Fan keeps it: PNG or JPEG as they are, anything else (webp, ico, ...)
/// turned into PNG, which Steam can read.
pub(crate) fn steam_picture(bytes: &[u8]) -> Result<(Vec<u8>, &'static str)> {
    let fmt = image::guess_format(bytes).context("that file isn't a picture")?;
    Ok(match fmt {
        image::ImageFormat::Png => (bytes.to_vec(), "png"),
        image::ImageFormat::Jpeg => (bytes.to_vec(), "jpg"),
        _ => {
            let img = image::load_from_memory(bytes).context("cannot read that picture")?;
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png)?;
            (out.into_inner(), "png")
        }
    })
}

/// Save a picture for a game: on the shelf (so every PC gets it) and on this PC. When the
/// shelf can't be reached: on this PC, and on the shelf once it's back. A guest's: only on its PC.
pub fn store(cfg: &Config, g: &Game, art: Art, bytes: &[u8]) -> Result<PathBuf> {
    let (data, ext) = steam_picture(bytes)?;
    if cfg.guest() {
        return crate::mine::store(&cache_dir(g), art, &data, ext);
    }
    let later = crate::pending::later(cfg);
    if later {
        // kept here for now
    } else if cfg.server_mode() {
        crate::remote::require(cfg)?.put_bytes(&format!("/art?id={}&kind={}", crate::remote::q(&g.title_id()), art.name()), &data)?;
    } else if cfg.shelf_online() {
        let dir = shelf_dir(cfg, g);
        fs::create_dir_all(&dir).with_context(|| format!("cannot write to {}", dir.display()))?;
        for e in EXTS {
            let _ = fs::remove_file(dir.join(format!("{}.{e}", art.name())));
        }
        fs::write(dir.join(format!("{}.{ext}", art.name())), &data)?;
    } else {
        bail!("the shelf isn't reachable, so the picture can't be saved there");
    }
    clear_cached(g, art);
    fs::create_dir_all(cache_dir(g))?;
    let p = cache_dir(g).join(format!("{}.{ext}", art.name()));
    fs::write(&p, &data)?;
    if later {
        crate::pending::add(crate::pending::Change::Art { id: g.title_id(), own: false, art })?;
    } else if cfg.server_mode() {
        crate::remote::update_entry(cfg, g)?;
    }
    Ok(p)
}

/// Remove a picture set in the app (pictures inside the game folder stay). A guest's own: the
/// shelf's is shown again.
pub fn remove(cfg: &Config, g: &Game, art: Art) -> Result<()> {
    if cfg.guest() {
        crate::mine::remove(&cache_dir(g), art);
        return Ok(());
    }
    if crate::pending::later(cfg) {
        clear_cached(g, art);
        return crate::pending::add(crate::pending::Change::Art { id: g.title_id(), own: false, art });
    }
    if cfg.server_mode() {
        crate::remote::require(cfg)?.delete(&format!("/art?id={}&kind={}", crate::remote::q(&g.title_id()), art.name()))?;
        clear_cached(g, art);
        crate::remote::update_entry(cfg, g)?;
        return Ok(());
    }
    let dir = shelf_dir(cfg, g);
    for e in EXTS {
        let _ = fs::remove_file(dir.join(format!("{}.{e}", art.name())));
    }
    clear_cached(g, art);
    mirror(cfg, g);
    Ok(())
}

pub fn store_file(cfg: &Config, g: &Game, art: Art, file: &Path) -> Result<PathBuf> {
    let bytes = fs::read(file).with_context(|| format!("cannot read {}", file.display()))?;
    store(cfg, g, art, &bytes)
}

// ---------------------------------------------------------------- Steam's artwork folder

/// Copy a game's pictures into Steam's `config/grid` folder under the given library id.
/// Steam reads them when it starts.
pub fn apply_to_steam(cfg: &Config, g: &Game, appid: u32) -> Result<usize> {
    let grid = crate::steam::user_config_dir(&cfg.steam_root())?.join("grid");
    fs::create_dir_all(&grid)?;
    let mut n = 0;
    let chosen = (g.kind == Kind::Steam).then(|| chosen(cfg, g));
    for art in Art::all() {
        let Some(src) = local(g, art) else { continue };
        // a real Steam game keeps Steam's own art unless you picked something on purpose
        if chosen.as_ref().is_some_and(|c| !c.contains(&art)) {
            continue;
        }
        let ext = match is_image(&src.to_string_lossy()) {
            Some("jpeg") => "jpg",
            Some(e) => e,
            None => continue,
        };
        let name = art.steam_name(appid);
        let dst = grid.join(format!("{name}.{ext}"));
        if same_file(&src, &dst) {
            continue;
        }
        for e in EXTS {
            let _ = fs::remove_file(grid.join(format!("{name}.{e}")));
        }
        fs::copy(&src, &dst)?;
        n += 1;
    }
    Ok(n)
}

/// Which of a game's pictures were chosen in the app (those can be taken away again; a guest can
/// take away its own: `mine::arts`).
pub fn chosen(cfg: &Config, g: &Game) -> Vec<Art> {
    let mut v = if cfg.guest() {
        // what this PC chose itself, and what the shelf's owner did
        let mine = crate::mine::arts(&cache_dir(g));
        let theirs = crate::remote::art_kinds(g).unwrap_or_default();
        Art::all().into_iter().filter(|a| mine.contains(a) || theirs.contains(a)).collect()
    } else if crate::pending::waiting(&g.title_id()) {
        // changed on this PC, not on the shelf yet: what's here
        Art::all().into_iter().filter(|a| local(g, *a).is_some()).collect()
    } else if let Some(k) = (!cfg.servers.is_empty()).then(|| crate::remote::art_kinds(g)).flatten() {
        // with a server: what it said it has (asking again would wait for the network)
        k
    } else if cfg.shelf_online() {
        shelf_pictures(cfg, g).into_iter().map(|(a, _)| a).collect()
    } else {
        vec![]
    };
    // a Steam game's icon was found in its program: nobody chose it
    if g.kind == Kind::Steam {
        v.retain(|a| *a != Art::Icon);
    }
    v
}

/// A picture chosen for a real Steam game was taken away: Steam shows its own again. Only when
/// the one in Steam's folder is that very picture (`was`), not one set in Steam itself.
pub fn take_from_steam(cfg: &Config, appid: u32, art: Art, was: &[u8]) -> Result<bool> {
    let grid = crate::steam::user_config_dir(&cfg.steam_root())?.join("grid");
    let mut gone = false;
    for e in EXTS {
        let p = grid.join(format!("{}.{e}", art.steam_name(appid)));
        if fs::read(&p).is_ok_and(|b| b == was) {
            fs::remove_file(&p)?;
            gone = true;
        }
    }
    Ok(gone)
}

// ---------------------------------------------------------------- SteamGridDB

fn none<T>() -> Option<T> {
    None
}

const SGDB: &str = "https://www.steamgriddb.com/api/v2";

fn sgdb_url() -> String {
    #[cfg(test)]
    if let Ok(u) = std::env::var("SF_TEST_SGDB") {
        return u;
    }
    SGDB.into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SgdbGame {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub release_date: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SgdbImage {
    pub id: u64,
    pub url: String,
    pub thumb: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub style: String,
}

#[derive(Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct Resp<T> {
    success: bool,
    #[serde(default = "none")]
    data: Option<T>,
    #[serde(default)]
    errors: Vec<String>,
}

pub fn sgdb_key() -> String {
    secrets::get(secrets::STEAMGRIDDB)
}

fn sgdb_get<T: for<'de> Deserialize<'de>>(path: &str, query: &[(&str, &str)]) -> Result<T> {
    let key = sgdb_key();
    if key.is_empty() {
        bail!("no SteamGridDB API key: add it in Settings (it's kept in {})", secrets::path().display());
    }
    let mut req = ureq::get(&format!("{}{path}", sgdb_url()))
        .set("Authorization", &format!("Bearer {key}"))
        .timeout(std::time::Duration::from_secs(20));
    for (k, v) in query {
        req = req.query(k, v);
    }
    // Wi-Fi drops a connection now and then: a look at every game mustn't end there
    let mut waits = [1, 3].into_iter();
    let r: Resp<T> = loop {
        match req.clone().call() {
            Ok(r) => break r.into_json()?,
            Err(ureq::Error::Status(401, _)) => bail!("SteamGridDB refused the API key"),
            Err(ureq::Error::Status(404, _)) => bail!("not found on SteamGridDB"),
            Err(_) => match waits.next() {
                Some(s) => std::thread::sleep(std::time::Duration::from_secs(s)),
                None => bail!("cannot reach SteamGridDB (is the internet connection up?)"),
            },
        }
    };
    if !r.success {
        bail!("SteamGridDB: {}", r.errors.join(", "));
    }
    r.data.context("SteamGridDB sent nothing")
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn sgdb_search(term: &str) -> Result<Vec<SgdbGame>> {
    sgdb_get(&format!("/search/autocomplete/{}", encode(term.trim())), &[])
}

pub fn sgdb_for_steam(appid: u32) -> Result<SgdbGame> {
    sgdb_get(&format!("/games/steam/{appid}"), &[])
}

pub fn sgdb_images(game_id: u64, art: Art) -> Result<Vec<SgdbImage>> {
    let id = game_id.to_string();
    match art {
        Art::Cover => sgdb_get(&format!("/grids/game/{id}"), &[("dimensions", "600x900")]),
        Art::Wide => sgdb_get(&format!("/grids/game/{id}"), &[("dimensions", "920x430,460x215")]),
        Art::Hero => sgdb_get(&format!("/heroes/game/{id}"), &[]),
        Art::Logo => sgdb_get(&format!("/logos/game/{id}"), &[]),
        Art::Icon => sgdb_get(&format!("/icons/game/{id}"), &[]),
    }
}

/// Download a picture (at most 40 MB).
pub fn download(url: &str) -> Result<Vec<u8>> {
    // shown from a web page before: on this PC already
    let seen = seen_file(url);
    if seen.is_file() {
        return Ok(fs::read(seen)?);
    }
    let get = || ureq::get(url).set("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) Steam-Fan/0.1").timeout(std::time::Duration::from_secs(60)).call();
    let r = match get() {
        // a busy or briefly broken server (Cloudflare 52x): one more try
        Err(ureq::Error::Status(code, _)) if code >= 500 => {
            std::thread::sleep(std::time::Duration::from_secs(2));
            get()
        }
        r => r,
    };
    let r = r.map_err(|e| match e {
        ureq::Error::Status(code, _) => anyhow::anyhow!("{} ({code}{})", url, status_hint(code)),
        e => crate::source::net_error(url, e),
    })?;
    let mut buf = Vec::new();
    r.into_reader().take(40 << 20).read_to_end(&mut buf)?;
    Ok(buf)
}

fn status_hint(code: u16) -> &'static str {
    match code {
        403 => ": the site refuses it",
        404 => ": not there any more",
        520..=527 => ": the site's own server is broken behind Cloudflare; try later",
        500..=599 => ": the site has a problem; try later",
        _ => "",
    }
}

/// A name that finds the game on SteamGridDB: without disc ids like `[VBKP]` and version tags.
pub fn search_name(g: &Game) -> String {
    let mut n = g.name.clone();
    while let (Some(a), Some(b)) = (n.find(['[', '(']), n.rfind([']', ')'])) {
        if b <= a {
            break;
        }
        n.replace_range(a..=b, " ");
    }
    let n = n.replace('_', " ");
    // everything from a version tag on (v1, v2.2.13, 1.4) is left out, and platform words
    let is_version = |l: &str| {
        let d = l.strip_prefix('v').unwrap_or(l);
        d.chars().next().map_or(false, |c| c.is_ascii_digit()) && d.chars().all(|c| c.is_ascii_digit() || c == '.')
            && (l.starts_with('v') || d.contains('.'))
    };
    let words: Vec<&str> = n
        .split_whitespace()
        .take_while(|w| !is_version(&w.to_lowercase()))
        .filter(|w| !matches!(w.to_lowercase().as_str(), "demo" | "windows" | "win" | "win64" | "win32" | "linux" | "x64"))
        .collect();
    words.join(" ")
}

/// Pick the SteamGridDB entry for a game: the exact name if there is one, else the first result.
pub fn find_sgdb(g: &Game) -> Result<Option<SgdbGame>> {
    if g.kind == Kind::Steam {
        return Ok(sgdb_for_steam(g.appid).ok());
    }
    let term = search_name(g);
    if term.is_empty() {
        return Ok(None);
    }
    let hits = sgdb_search(&term)?;
    // Only take a result whose name really is this game. Fan games are often missing on
    // SteamGridDB, and the closest name is then a different game ("Adventure Pack Season 2
    // Demo" found a Taiko no Tatsujin pack). Better no picture than a wrong one; the user
    // can still pick any result by hand in the artwork picker.
    if let Some(hit) = best_hit(hits, &term, &g.group) {
        return Ok(Some(hit));
    }
    match other_and(&term) {
        Some(other) => Ok(best_hit(sgdb_search(&other)?, &term, &g.group)),
        None => Ok(None),
    }
}

/// The name with "&" for "and", or the other way round: SteamGridDB's search takes them for
/// different words ("Mario and Luigi" doesn't find "Mario & Luigi").
fn other_and(term: &str) -> Option<String> {
    let mut changed = false;
    let words: Vec<&str> = term
        .split_whitespace()
        .map(|w| match w {
            "&" => (changed = true, "and").1,
            w if w.eq_ignore_ascii_case("and") => (changed = true, "&").1,
            w => w,
        })
        .collect();
    changed.then(|| words.join(" "))
}

/// The result that is this game. "Breath of the Wild" in the group "Legend of Zelda" is there with
/// its series in front.
fn best_hit(hits: Vec<SgdbGame>, term: &str, group: &str) -> Option<SgdbGame> {
    let full = format!("{group} {term}");
    let at = hits.iter().position(|h| same_title(&h.name, term)).or_else(|| hits.iter().position(|h| !group.is_empty() && squash(&h.name) == squash(&full)))?;
    hits.into_iter().nth(at)
}

fn squash(s: &str) -> String {
    // "Mario & Luigi" is also "Mario and Luigi"
    let s = s.trim().to_lowercase().replace('&', " and ");
    // "The Legend of Zelda" is also written without its "The"
    s.strip_prefix("the ").unwrap_or(&s).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// "Sonic 3 A.I.R." ~ "Sonic 3: Angel Island Revisited"? No. "Sonic Robo Blast 2" ~ "Sonic Robo Blast 2"? Yes.
pub fn same_title(a: &str, b: &str) -> bool {
    let (a, b) = (squash(a), squash(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    // one inside the other, and nearly the same length ("Super Mario 63" / "Super Mario 63 Remake" is not)
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    long.contains(short.as_str()) && short.len() * 10 >= long.len() * 9
}

/// What `auto_fill` did.
#[derive(Debug, Default)]
pub struct Filled {
    /// SteamGridDB's entry for the game
    pub sgdb: Option<u64>,
    pub added: Vec<Art>,
    /// A picture that's there didn't get here (a weak connection): to be tried again
    pub unfinished: bool,
}

/// Keep a picture nobody picked. A guest's isn't a choice of its own: the shelf's goes before it.
fn store_found(cfg: &Config, g: &Game, art: Art, bytes: &[u8]) -> Result<PathBuf> {
    if !cfg.guest() {
        return store(cfg, g, art, bytes);
    }
    let (data, ext) = steam_picture(bytes)?;
    crate::mine::store_found(&cache_dir(g), art, &data, ext)
}

/// Fill in the pictures a game is missing from SteamGridDB, from the entry with its name.
pub fn auto_fill(cfg: &Config, g: &Game) -> Result<Filled> {
    let have: Vec<Art> = if cfg.server_mode() {
        // what the server says it has: its shelf's folder needn't be on this PC, and then every
        // picture would seem to be missing, and one picked by hand would be replaced
        crate::remote::art_kinds(g).context("the server hasn't said yet which pictures it has")?
    } else {
        shelf_pictures(cfg, g).into_iter().map(|(a, _)| a).collect()
    };
    let missing: Vec<Art> = Art::all().into_iter().filter(|a| !have.contains(a)).collect();
    // Steam games already have Steam's art
    if g.kind == Kind::Steam || missing.is_empty() {
        return Ok(Filled::default());
    }
    let missing: Vec<Art> = match cfg.guest() {
        true => missing.into_iter().filter(|a| local(g, *a).is_none()).collect(),
        false => missing,
    };
    if missing.is_empty() {
        return Ok(Filled::default());
    }
    let Some(id) = find_sgdb(g)?.map(|s| s.id) else { return Ok(Filled::default()) };
    let mut done = Filled { sgdb: Some(id), ..Default::default() };
    // adding a game waits for this: with a connection this slow, the rest comes another time
    let until = std::time::Instant::now() + std::time::Duration::from_secs(120);
    for art in missing {
        // the program's own icon is good enough when there is one
        if art == Art::Icon && crate::icons::icon_for(cfg, g).is_some() {
            continue;
        }
        let list = match sgdb_images(id, art) {
            Ok(l) => l,
            // no connection: this game isn't done, so it's looked up again next time
            Err(e) if e.to_string().contains("cannot reach") => return Err(e),
            Err(_) => continue,
        };
        // the best one of a usual size (some logos are 7858 pixels wide, 10 MB); when it
        // doesn't get here, the next
        let (usual, huge): (Vec<_>, Vec<_>) = list.iter().partition(|i| i.width <= 4096);
        let got = usual.into_iter().chain(huge).take(3).any(|img| {
            std::time::Instant::now() < until && download(&img.url).and_then(|b| store_found(cfg, g, art, &b)).is_ok()
        });
        if got {
            done.added.push(art);
        } else if !list.is_empty() {
            done.unfinished = true;
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::Platform;

    fn game(name: &str) -> Game {
        Game {
            id: format!("fan:G/{name}"),
            kind: Kind::Fan,
            rel: format!("G/{name}"),
            system: String::new(),
            name: name.into(),
            version: String::new(),
            group: "G".into(),
            program: String::new(),
            platform: Platform::Windows,
            appid: 0,
            buildid: String::new(),
            installdir: String::new(),
            size: 0,
            built: 0, packed: false,
        }
    }

    #[test]
    fn names_for_search() {
        assert_eq!(search_name(&game("Super Mario Galaxy [VBKP]")), "Super Mario Galaxy");
        assert_eq!(search_name(&game("RogAndRoll_Win_SAGE25_v1_3d")), "RogAndRoll SAGE25");
        assert_eq!(search_name(&game("Sonic 3 A.I.R.")), "Sonic 3 A.I.R.");
        assert_eq!(search_name(&game("Sonic Robo Blast 2 v2.2.13")), "Sonic Robo Blast 2");
        assert_eq!(encode("Kirby's Epic Yarn"), "Kirby%27s%20Epic%20Yarn");
        assert!(same_title("Sonic Robo Blast 2", "sonic robo-blast 2"));
        assert!(!same_title("Taiko no Tatsujin: Rhythmic Adventure Pack", "Adventure Pack Season 2 Demo"));
        assert!(!same_title("Super Mario 63 Remake", "Super Mario 63"));
        assert!(same_title("The Legend of Zelda: Ocarina of Time", "Legend of Zelda: Ocarina of Time"));
        assert!(!same_title("Sonic Advance", "Sonic Flow 2: Next Dimension"));
        assert!(same_title("Mario & Luigi: Brothership", "Mario and Luigi Brothership"));
        assert_eq!(other_and("Mario and Luigi Brothership").as_deref(), Some("Mario & Luigi Brothership"));
        assert_eq!(other_and("Sonic 3 & Knuckles").as_deref(), Some("Sonic 3 and Knuckles"));
        assert_eq!(other_and("Super Mario Land"), None);
    }

    #[test]
    fn a_game_is_found_with_its_series_in_front() {
        let hits = || -> Vec<SgdbGame> {
            serde_json::from_str(
                r#"[{"id":1,"name":"Breath of the Wild Manager"},{"id":2,"name":"The Legend of Zelda: Breath of the Wild"},{"id":3,"name":"The Legend of Zelda: Breath of the Wild - Second Wind"}]"#,
            )
            .unwrap()
        };
        let found = |group: &str| best_hit(hits(), "Breath of the Wild", group).map(|h| h.id);
        assert_eq!((found("Legend of Zelda"), found("Kirby"), found("")), (Some(2), None, None));
    }

    #[test]
    fn store_and_find() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", t.path());
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let shelf = t.path().join("shelf");
        fs::create_dir_all(shelf.join("fangames/G/Game")).unwrap();
        fs::write(shelf.join("fangames/G/Game/game.exe"), b"x").unwrap();
        let cfg = Config { shelf: shelf.to_string_lossy().into(), ..Default::default() };
        let g = game("Game");
        // a picture dropped into the game folder by hand is found
        let img = image::RgbaImage::from_pixel(4, 6, image::Rgba([10, 20, 30, 255]));
        img.save(shelf.join("fangames/G/Game/folder.png")).unwrap();
        assert!(on_shelf(&cfg, &g, Art::Cover).unwrap().ends_with("folder.png"));
        assert!(mirror(&cfg, &g));
        assert!(local(&g, Art::Cover).is_some());
        // one set in the app wins, and webp/bmp become png
        let mut bmp = std::io::Cursor::new(Vec::new());
        img.write_to(&mut bmp, image::ImageFormat::Bmp).unwrap();
        store(&cfg, &g, Art::Cover, &bmp.into_inner()).unwrap();
        assert!(on_shelf(&cfg, &g, Art::Cover).unwrap().ends_with("artwork/fangames/G/Game/cover.png"));
    }

    #[test]
    fn a_picture_chosen_for_a_steam_game_goes_into_steam_and_back_out() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", t.path());
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let shelf = t.path().join("shelf");
        fs::create_dir_all(shelf.join("steam/620")).unwrap();
        let config = t.path().join("steam/userdata/7/config");
        fs::create_dir_all(&config).unwrap();
        let s = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
        let cfg = Config { shelf: s(shelf.clone()), steam_root: s(t.path().join("steam")), ..Default::default() };
        let g = Game { id: "steam:620".into(), kind: Kind::Steam, rel: "620".into(), appid: 620, ..game("Portal 2") };
        let png = |c: u8| {
            let mut o = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(4, 6, image::Rgba([c, 0, 0, 255])).write_to(&mut o, image::ImageFormat::Png).unwrap();
            o.into_inner()
        };
        let grid = config.join("grid");
        // an icon found in its program isn't a choice: Steam keeps its own art
        fs::create_dir_all(cache_dir(&g)).unwrap();
        fs::write(cache_dir(&g).join("icon.png"), png(9)).unwrap();
        assert_eq!((chosen(&cfg, &g), apply_to_steam(&cfg, &g, 620).unwrap()), (vec![], 0));
        // a cover chosen in Steam-Fan: Steam shows it too
        store(&cfg, &g, Art::Cover, &png(1)).unwrap();
        assert_eq!((chosen(&cfg, &g), apply_to_steam(&cfg, &g, 620).unwrap()), (vec![Art::Cover], 1));
        assert_eq!(fs::read(grid.join("620p.png")).unwrap(), png(1));
        assert!(!grid.join("620_icon.png").exists());
        // taken away: Steam's own again, but not a picture that was set in Steam itself
        fs::write(grid.join("620_hero.png"), png(5)).unwrap();
        assert!(take_from_steam(&cfg, 620, Art::Cover, &png(1)).unwrap());
        assert!(!take_from_steam(&cfg, 620, Art::Hero, &png(1)).unwrap());
        assert!(!grid.join("620p.png").exists() && grid.join("620_hero.png").is_file());
        // with a server: what it says it has, its icon aside
        let server = Config { servers: vec!["http://127.0.0.1:9".into()], ..cfg };
        fs::write(cache_dir(&g).join("server-art.json"), r#"[["icon",5],["logo",6]]"#).unwrap();
        assert_eq!(chosen(&server, &g), [Art::Logo]);
        assert_eq!(chosen(&server, &game("Other")), []);
    }
}


// ---------------------------------------------------------------- thumbnails

/// A small copy of the cover for the library grid (about 300 px wide), made on first use.
/// Full covers are often 1 MB each; hundreds of them make scrolling slow.
pub fn thumb(g: &Game) -> Option<PathBuf> {
    let cover = local(g, Art::Cover)?;
    let out = cover.with_file_name("cover-thumb.jpg");
    let fresh = match (fs::metadata(&cover), fs::metadata(&out)) {
        (Ok(c), Ok(t)) => t.modified().ok() >= c.modified().ok(),
        _ => false,
    };
    if !fresh {
        let img = image::open(&cover).ok()?;
        let small = img.resize(320, 480, image::imageops::FilterType::Triangle).to_rgb8();
        let mut f = fs::File::create(&out).ok()?;
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 85).encode_image(&small).ok()?;
    }
    Some(out)
}

// ---------------------------------------------------------------- window-sized copies

/// Where the window-sized copies of the pictures in a folder are kept. Steam and the
/// shelf only ever see the originals; this folder is skipped when pictures are listed.
pub const VIEWS: &str = ".views";

/// How big a picture is ever shown in the window. `None`: a screenshot.
pub fn view_size(art: Option<Art>, thumb: bool) -> (u32, u32) {
    if thumb {
        return match art {
            Some(Art::Cover) => (320, 480),
            Some(Art::Icon) => (128, 128),
            _ => (480, 270),
        };
    }
    match art {
        Some(Art::Cover) => (600, 900),
        Some(Art::Hero) => (2560, 1440),
        Some(Art::Logo) => (1280, 720),
        Some(Art::Icon) => (256, 256),
        Some(Art::Wide) => (920, 430),
        None => (1920, 1080),
    }
}

/// Smaller than this, and not bigger than shown, a picture is used as it is.
const VIEW_AS_IS: u64 = 1_500_000;

/// At most this many big pictures are decoded at once: a page full of 25 MB banners
/// would otherwise take every core and all the memory at the same time.
const DECODERS: u32 = 3;
static DECODING: (std::sync::Mutex<u32>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());

struct Slot;
impl Slot {
    fn take() -> Slot {
        let (lock, cv) = &DECODING;
        let mut n = lock.lock().unwrap();
        while *n >= DECODERS {
            n = cv.wait(n).unwrap();
        }
        *n += 1;
        Slot
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        let (lock, cv) = &DECODING;
        *lock.lock().unwrap() -= 1;
        cv.notify_one();
    }
}

/// Forget the window-sized copies of one picture (it was replaced or removed).
pub fn forget_views(dir: &Path, stem: &str) {
    let Ok(rd) = fs::read_dir(dir.join(VIEWS)) else { return };
    let prefix = format!("{stem}.");
    for e in rd.flatten() {
        if e.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// The picture to show for `src` at most `max` big: `src` itself when it's small already,
/// else a copy made once in `.views/` beside it (JPEG; PNG when it's see-through, like a
/// logo). Made again when the original changes. When anything goes wrong: `src`.
pub fn view_copy(src: &Path, max: (u32, u32)) -> PathBuf {
    let Ok((w, h)) = image::image_dimensions(src) else { return src.to_path_buf() };
    let Ok(meta) = fs::metadata(src) else { return src.to_path_buf() };
    if w <= max.0 && h <= max.1 && meta.len() <= VIEW_AS_IS {
        return src.to_path_buf();
    }
    let (Some(dir), Some(name)) = (src.parent(), src.file_name()) else { return src.to_path_buf() };
    let stem = format!("{}@{}x{}", name.to_string_lossy(), max.0, max.1);
    let made = |p: &Path| fs::metadata(p).ok().and_then(|m| m.modified().ok()) >= meta.modified().ok();
    for ext in ["jpg", "png"] {
        let p = dir.join(VIEWS).join(format!("{stem}.{ext}"));
        if p.is_file() && made(&p) {
            return p;
        }
    }
    let _slot = Slot::take();
    // another request may have made it while this one waited
    for ext in ["jpg", "png"] {
        let p = dir.join(VIEWS).join(format!("{stem}.{ext}"));
        if p.is_file() && made(&p) {
            return p;
        }
    }
    make_view(src, dir, &stem, max).unwrap_or_else(|| src.to_path_buf())
}

fn make_view(src: &Path, dir: &Path, stem: &str, max: (u32, u32)) -> Option<PathBuf> {
    let img = image::ImageReader::open(src).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let img = if img.width() > max.0 || img.height() > max.1 { img.resize(max.0, max.1, image::imageops::FilterType::Triangle) } else { img };
    let see_through = img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p.0[3] < 250);
    let views = dir.join(VIEWS);
    fs::create_dir_all(&views).ok()?;
    let (out, ext) = if see_through { (img.to_rgba8().into(), "png") } else { (image::DynamicImage::from(img.to_rgb8()), "jpg") };
    let dst = views.join(format!("{stem}.{ext}"));
    // written beside it, then renamed: a picture shown at the same moment is never half written
    let tmp = views.join(format!(".{stem}.{}.tmp", std::process::id()));
    let mut f = std::io::BufWriter::new(fs::File::create(&tmp).ok()?);
    let ok = if see_through {
        let enc = image::codecs::png::PngEncoder::new_with_quality(&mut f, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive);
        out.write_with_encoder(enc).is_ok()
    } else {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 88).encode_image(&out).is_ok()
    };
    drop(f);
    if !ok || fs::rename(&tmp, &dst).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    Some(dst)
}

// ---------------------------------------------------------------- about the game

/// What a game is about, kept on the shelf in `artwork/<game>/info.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Info {
    pub description: String,
    pub developer: String,
    pub released: String,
    /// Web pages: SFGHQ, the game's site, a video...
    pub links: Vec<String>,
    /// The game's page (SFGHQ showcase, itch.io page...).
    pub page: String,
    /// Where the game's file can be downloaded (MEGA, Google Drive, a direct link).
    pub download: String,
    /// What the download link served last time (size, date), to notice a newer upload.
    pub download_stamp: String,
    /// The version Play uses, when the game is kept in several (its folder name).
    /// Empty: the newest.
    #[serde(default)]
    pub default_version: String,
    /// The version marked by hand as the newest (its folder name). Empty: worked out
    /// from the version names and program dates.
    #[serde(default)]
    pub newest_version: String,
    /// Soft groups: collections the game is in, without moving its folder.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Placed softly somewhere else: shown there, its folder stays where it is.
    #[serde(default, skip_serializing_if = "Place::is_empty")]
    pub place: Place,
    /// The name it's shown with, in Steam-Fan and in Steam, when that isn't its folder's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
}

/// Where a game is shown when it's placed softly (nothing moves on the shelf).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// the group it's shown in, as a path like a folder's: `Sonic The Hedgehog/Sonic - Infinity Engine`
    #[serde(default)]
    pub group: String,
    /// the name it's shown with (empty: its own)
    #[serde(default)]
    pub name: String,
    /// shown as a version of this game (its id; empty: a game of its own in `group`)
    #[serde(default)]
    pub version_of: String,
    /// its name in that game's version list
    #[serde(default)]
    pub label: String,
}

impl Place {
    pub fn is_empty(&self) -> bool {
        self.group.trim().is_empty() && self.version_of.trim().is_empty() && self.name.trim().is_empty()
    }
    /// The group it's shown under: the last part of `group`.
    pub fn shown_group(&self) -> &str {
        self.group.trim_matches('/').rsplit('/').next().unwrap_or("")
    }
}

/// The info on this PC (copied from the shelf, and what a guest changed for itself), or empty.
pub fn info(g: &Game) -> Info {
    crate::mine::over(&cache_dir(g), shelf_info(g))
}

/// Only what the shelf says.
pub(crate) fn shelf_info(g: &Game) -> Info {
    fs::read_to_string(cache_dir(g).join("info.toml")).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
}

/// Save a game's info on the shelf and on this PC. When the shelf can't be reached: on this
/// PC, and on the shelf once it's back. A guest's: only on its PC.
pub fn save_info(cfg: &Config, g: &Game, info: &Info) -> Result<()> {
    if cfg.guest() {
        return crate::mine::save_info(&cache_dir(g), &shelf_info(g), info);
    }
    let text = toml::to_string_pretty(info)?;
    if crate::pending::later(cfg) {
        fs::create_dir_all(cache_dir(g))?;
        fs::write(cache_dir(g).join("info.toml"), &text)?;
        return crate::pending::add(crate::pending::Change::Info { id: g.title_id() });
    }
    if cfg.server_mode() {
        crate::remote::require(cfg)?.send_json::<serde_json::Value>("PUT", &format!("/info?id={}", crate::remote::q(&g.title_id())), serde_json::to_value(info)?)?;
        fs::create_dir_all(cache_dir(g))?;
        fs::write(cache_dir(g).join("info.toml"), &text)?;
        return Ok(());
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let dir = shelf_dir(cfg, g);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("info.toml"), &text)?;
    fs::create_dir_all(cache_dir(g))?;
    fs::write(cache_dir(g).join("info.toml"), &text)?;
    Ok(())
}

// ---------------------------------------------------------------- screenshots

/// Whose screenshots: a game's (a game without versions; for one with versions, those from
/// before it was kept in versions), or one version's own (`<version>/own/screenshots` on the shelf).
#[derive(Clone, Copy)]
pub enum Shots<'a> {
    Game(&'a Game),
    Version(&'a Game),
}

impl<'a> Shots<'a> {
    /// A version's own when `own` (and it is a version), else the game's.
    pub fn of(g: &'a Game, own: bool) -> Shots<'a> {
        if own && !g.version.is_empty() { Shots::Version(g) } else { Shots::Game(g) }
    }
    pub fn game(&self) -> &'a Game {
        match self {
            Shots::Game(g) | Shots::Version(g) => g,
        }
    }
    /// The folder on the shelf.
    pub fn shelf(&self, cfg: &Config) -> PathBuf {
        match self {
            Shots::Game(g) => shelf_dir(cfg, g).join("screenshots"),
            Shots::Version(v) => crate::own::dir(cfg, v).join("screenshots"),
        }
    }
    /// The folder on this PC.
    pub fn cache(&self) -> PathBuf {
        match self {
            Shots::Game(g) => cache_dir(g).join("screenshots"),
            Shots::Version(v) => crate::own::cache(v).join("screenshots"),
        }
    }
    /// The game's (or version's) picture folder on this PC.
    pub fn home(&self) -> PathBuf {
        match self {
            Shots::Game(g) => cache_dir(g),
            Shots::Version(v) => crate::own::cache(v),
        }
    }
    /// With a server: the list of the ones it has.
    pub fn remote_list(&self) -> PathBuf {
        self.cache().with_file_name("server-screenshots.json")
    }
    /// How the server is asked about them: `id=...`, and `&own=1` for a version's.
    pub fn query(&self) -> String {
        match self {
            Shots::Game(g) => format!("id={}", crate::remote::q(&g.title_id())),
            Shots::Version(v) => format!("id={}&own=1", crate::remote::q(&v.id)),
        }
    }
    /// Whose they are, for changes kept until the shelf is back: (id, a version's own).
    fn owner(&self) -> (String, bool) {
        match self {
            Shots::Game(g) => (g.title_id(), false),
            Shots::Version(v) => (v.id.clone(), true),
        }
    }
    /// With a server: change its list on this PC (until the server sends it again).
    fn relist(&self, f: impl FnOnce(&mut Vec<String>)) {
        let p = self.remote_list();
        if let Some(mut names) = fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok()) {
            f(&mut names);
            let _ = fs::write(&p, serde_json::to_string(&names).unwrap_or_default());
        }
    }
    /// What the server knows about them changed: hear it again.
    fn reread(&self, cfg: &Config) -> Result<()> {
        match self {
            Shots::Game(g) => crate::remote::update_entry(cfg, g),
            Shots::Version(v) => crate::remote::update_own(cfg, v),
        }
    }
}

/// Screenshots on this PC (copied from the shelf), sorted by name.
pub fn screenshots(g: &Game) -> Vec<PathBuf> {
    shots_in(Shots::Game(g))
}

/// Screenshots on this PC, sorted by name. With a server: the ones it has (fetched when shown).
/// A guest's own come after them, without those it doesn't want to see.
pub fn shots_in(s: Shots) -> Vec<PathBuf> {
    let mut v = shelf_shots(s);
    if crate::mine::on() {
        let home = s.home();
        let hidden = crate::mine::hidden(&home);
        v.retain(|p| !p.file_name().is_some_and(|n| hidden.iter().any(|h| n.to_string_lossy() == *h)));
        let mut mine: Vec<PathBuf> = pictures_in(&crate::mine::shots_dir(&home)).into_iter().map(|(_, p)| p).collect();
        mine.sort();
        v.extend(mine);
    }
    v
}

fn shelf_shots(s: Shots) -> Vec<PathBuf> {
    let cache = s.cache();
    if let Ok(t) = fs::read_to_string(s.remote_list()) {
        let names: Vec<String> = serde_json::from_str(&t).unwrap_or_default();
        return names.into_iter().map(|n| cache.join(n)).collect();
    }
    let mut v: Vec<PathBuf> = pictures_in(&cache).into_iter().map(|(_, p)| p).collect();
    v.sort();
    v
}

/// Their file names (what the server tells a PC).
pub fn shot_names(s: Shots) -> Vec<String> {
    shots_in(s).into_iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect()
}

/// A name for a new screenshot: numbered, so they keep the order they were added in, and
/// never one used before (a picture shown under an old name would be the old picture).
/// `also`: names the server has that may not be on this PC yet.
fn new_shot_name(dir: &Path, ext: &str, also: &[String]) -> String {
    let stems = pictures_in(dir).into_iter().map(|(stem, _)| stem).chain(also.iter().cloned());
    let top = stems.filter_map(|stem| stem.split('-').next()?.split('.').next()?.parse::<u32>().ok()).max().unwrap_or(0);
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let micros = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as u64).unwrap_or(0);
    let stamp = (micros + COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) & 0xffff_ffff;
    let mut k = top + 1;
    loop {
        let name = format!("{k:03}-{stamp:x}.{ext}");
        if !dir.join(&name).exists() {
            return name;
        }
        k += 1;
    }
}

/// Add pictures as screenshots: on the shelf and on this PC. Returns how many were added.
pub fn add_screenshots(cfg: &Config, g: &Game, files: &[PathBuf]) -> Result<usize> {
    add_shots(cfg, Shots::Game(g), files)
}

/// Add pictures as screenshots. One that's there already isn't added twice.
/// When the shelf can't be reached: on this PC, and on the shelf once it's back.
pub fn add_shots(cfg: &Config, s: Shots, files: &[PathBuf]) -> Result<usize> {
    let guest = cfg.guest();
    if guest || crate::pending::later(cfg) {
        // (a guest's stay on its PC, beside the shelf's)
        let cache = if guest { crate::mine::shots_dir(&s.home()) } else { s.cache() };
        fs::create_dir_all(&cache)?;
        let mut have: std::collections::HashSet<Vec<u8>> = shots_in(s).into_iter().filter_map(|p| fs::read(p).ok()).map(|b| digest(&b)).collect();
        let (id, own) = s.owner();
        let mut n = 0;
        for f in files {
            let bytes = fs::read(f).with_context(|| format!("cannot read {}", f.display()))?;
            if !have.insert(digest(&bytes)) {
                continue;
            }
            let (data, ext) = steam_picture(&bytes).with_context(|| format!("{} isn't a picture", f.display()))?;
            let name = new_shot_name(&cache, ext, &shot_names(s));
            fs::write(cache.join(&name), &data)?;
            if guest {
                n += 1;
                continue;
            }
            s.relist(|l| l.push(name.clone()));
            crate::pending::add(crate::pending::Change::ShotAdd { id: id.clone(), own, name })?;
            n += 1;
        }
        return Ok(n);
    }
    if cfg.server_mode() {
        let srv = crate::remote::require(cfg)?;
        if matches!(s, Shots::Version(_)) {
            crate::remote::require_own_shots(cfg)?;
        }
        let mut n = 0;
        for f in files {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "screenshot.png".into());
            let bytes = fs::read(f).with_context(|| format!("cannot read {}", f.display()))?;
            let url = format!("/screenshot?{}&name={}", s.query(), crate::remote::q(&name));
            srv.post_bytes(&url, &bytes)?;
            n += 1;
        }
        s.reread(cfg)?;
        return Ok(n);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let dir = s.shelf(cfg);
    let cache = s.cache();
    fs::create_dir_all(&dir)?;
    fs::create_dir_all(&cache)?;
    let mut have: std::collections::HashSet<Vec<u8>> = pictures_in(&dir).into_iter().filter_map(|(_, p)| fs::read(p).ok()).map(|b| digest(&b)).collect();
    let mut n = 0;
    for f in files {
        let bytes = fs::read(f).with_context(|| format!("cannot read {}", f.display()))?;
        if !have.insert(digest(&bytes)) {
            continue;
        }
        let (data, ext) = steam_picture(&bytes).with_context(|| format!("{} isn't a picture", f.display()))?;
        let name = new_shot_name(&dir, ext, &[]);
        fs::write(dir.join(&name), &data)?;
        fs::write(cache.join(&name), &data)?;
        n += 1;
    }
    Ok(n)
}

pub fn remove_screenshot(cfg: &Config, g: &Game, name: &str) -> Result<()> {
    remove_shot(cfg, Shots::Game(g), name)
}

pub fn remove_shot(cfg: &Config, s: Shots, name: &str) -> Result<()> {
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        bail!("bad name");
    }
    if cfg.guest() {
        let home = s.home();
        let Some(mine) = crate::mine::shot(&home, name) else { return crate::mine::hide(&home, name) };
        fs::remove_file(mine)?;
        forget_views(&crate::mine::shots_dir(&home), name.rsplit_once('.').map_or(name, |(s, _)| s));
        return Ok(());
    }
    let cache = s.cache();
    let forget = || {
        let _ = fs::remove_file(cache.join(name));
        forget_views(&cache, name.rsplit_once('.').map_or(name, |(s, _)| s));
    };
    if crate::pending::later(cfg) {
        forget();
        s.relist(|l| l.retain(|n| n != name));
        let (id, own) = s.owner();
        return crate::pending::add(crate::pending::Change::ShotRemove { id, own, name: name.to_string() });
    }
    if cfg.server_mode() {
        if matches!(s, Shots::Version(_)) {
            crate::remote::require_own_shots(cfg)?;
        }
        crate::remote::require(cfg)?.delete(&format!("/screenshot?{}&name={}", s.query(), crate::remote::q(name)))?;
        forget();
        return s.reread(cfg);
    }
    let _ = fs::remove_file(s.shelf(cfg).join(name));
    forget();
    Ok(())
}

/// Bring screenshots from a folder on the shelf into the one on this PC (and take away the
/// ones removed there). True if anything changed.
pub(crate) fn mirror_shots(src: &Path, cache: &Path) -> bool {
    let mut changed = false;
    let shots = pictures_in(src);
    let have: Vec<String> = pictures_in(cache).into_iter().map(|(_, p)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    if !shots.is_empty() {
        let _ = fs::create_dir_all(cache);
    }
    let names: Vec<String> = shots.iter().map(|(_, p)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    for (_, p) in &shots {
        let dst = cache.join(p.file_name().unwrap());
        if !same_file(p, &dst) {
            forget_views(cache, &p.file_stem().unwrap().to_string_lossy());
            if fs::copy(p, &dst).is_ok() {
                changed = true;
            }
        }
    }
    // removed on the shelf (from another PC): remove here too
    let listed = listing(src).is_ok();
    for h in have {
        if listed && !names.contains(&h) {
            let _ = fs::remove_file(cache.join(&h));
            forget_views(cache, h.rsplit_once('.').map_or(&h[..], |(s, _)| s));
            changed = true;
        }
    }
    changed
}

/// Copy screenshots and info from the shelf. True if anything changed.
fn mirror_extras(cfg: &Config, g: &Game) -> bool {
    let mut changed = false;
    let sdir = shelf_dir(cfg, g);
    let info_src = sdir.join("info.toml");
    let info_dst = cache_dir(g).join("info.toml");
    if info_src.is_file() && !same_file(&info_src, &info_dst) && fs::copy(&info_src, &info_dst).is_ok() {
        changed = true;
    }
    changed |= mirror_shots(&sdir.join("screenshots"), &cache_dir(g).join("screenshots"));
    changed
}

// ---------------------------------------------------------------- pictures on a web page

/// Pictures shown from web pages are kept on this PC for a while, so using one later (as a cover,
/// a banner, a screenshot) doesn't fetch it again. Older than this: gone.
const SEEN_DAYS: u64 = 30;

fn seen_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| crate::config::home().join(".cache")).join("steam-fan/page-pictures")
}

fn seen_file(url: &str) -> PathBuf {
    let d = digest(url.as_bytes());
    seen_dir().join(d[..12].iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// A picture from a web page as a file on this PC: the one kept from before, or fetched now and kept.
pub fn page_picture(url: &str) -> Result<PathBuf> {
    let p = seen_file(url);
    if p.is_file() {
        return Ok(p);
    }
    let bytes = download(url)?;
    fs::create_dir_all(seen_dir())?;
    let part = p.with_extension("part");
    fs::write(&part, &bytes)?;
    fs::rename(&part, &p)?;
    Ok(p)
}

/// A page whose pictures were looked at, and those pictures.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SeenPage {
    pub page: String,
    /// When, seconds since 1970.
    pub at: u64,
    pub pictures: Vec<String>,
}

fn seen_index() -> PathBuf {
    seen_dir().join("pages.json")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Note the pictures a page has (when its pictures are listed), and forget what's old.
pub fn remember_page(page: &str, pictures: &[String]) {
    let mut pages: Vec<SeenPage> = fs::read(seen_index()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let now = now_secs();
    let old = now.saturating_sub(SEEN_DAYS * 86400);
    pages.retain(|p| p.page != page && p.at >= old);
    pages.insert(0, SeenPage { page: page.to_string(), at: now, pictures: pictures.to_vec() });
    pages.truncate(40);
    let _ = fs::create_dir_all(seen_dir());
    let _ = fs::write(seen_index(), serde_json::to_vec(&pages).unwrap_or_default());
    // pictures fetched more than SEEN_DAYS ago
    if let Ok(rd) = fs::read_dir(seen_dir()) {
        for e in rd.flatten() {
            let stale = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(false, |d| d.as_secs() < old);
            if stale && e.file_name() != "pages.json" {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

/// Pages looked at lately, newest first, with the pictures from them that are on this PC.
pub fn seen_pages() -> Vec<SeenPage> {
    let pages: Vec<SeenPage> = fs::read(seen_index()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    pages
        .into_iter()
        .map(|mut p| {
            p.pictures.retain(|u| seen_file(u).is_file());
            p
        })
        .filter(|p| !p.pictures.is_empty())
        .collect()
}

/// A part of a picture, as fractions of its width and height (what the frame in the window covered).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Cut a picture down to the part chosen. One with see-through parts stays PNG; others become JPEG.
pub fn crop(bytes: &[u8], c: Crop) -> Result<Vec<u8>> {
    let img = image::load_from_memory(bytes).context("cannot read that picture")?;
    let (w, h) = (img.width(), img.height());
    let at = |f: f64, of: u32| ((f.clamp(0.0, 1.0) * of as f64).round() as u32).min(of.saturating_sub(1));
    let (x, y) = (at(c.x, w), at(c.y, h));
    let cw = ((c.w.clamp(0.0, 1.0) * w as f64).round() as u32).clamp(1, w - x);
    let ch = ((c.h.clamp(0.0, 1.0) * h as f64).round() as u32).clamp(1, h - y);
    if (x, y, cw, ch) == (0, 0, w, h) {
        return Ok(bytes.to_vec());
    }
    let part = img.crop_imm(x, y, cw, ch);
    let mut out = std::io::Cursor::new(Vec::new());
    if part.color().has_alpha() {
        part.write_to(&mut out, image::ImageFormat::Png)?;
    } else {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).encode_image(&part.to_rgb8())?;
    }
    Ok(out.into_inner())
}

/// Every picture on a web page (a game's SFGHQ showcase, its itch.io page...): the page's
/// own preview picture first, then the images in it and links to images. Avatars and icons are left out.
pub fn page_images(url: &str) -> Result<Vec<String>> {
    // Game Jolt pages are built in the browser: ask its API instead
    if let Some(id) = crate::gamejolt::game_id(url) {
        return crate::gamejolt::images(id);
    }
    // GameBanana's too: its HTML has only a small preview and the site's icons
    if let Some((model, id)) = crate::gamebanana::item_of(url) {
        return crate::gamebanana::images(model, id);
    }
    let html = ureq::get(url)
        .set("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) Steam-Fan/0.1")
        .timeout(std::time::Duration::from_secs(20))
        .call()
        .map_err(|e| crate::source::net_error(url, e))?
        .into_string()?;
    Ok(images_in_html(url, &html))
}

fn absolute(base: &str, link: &str) -> Option<String> {
    let link = link.trim().replace("&amp;", "&");
    if link.starts_with("data:") || link.is_empty() {
        return None;
    }
    if link.starts_with("http://") || link.starts_with("https://") {
        return Some(link);
    }
    let scheme = if base.starts_with("http://") { "http:" } else { "https:" };
    if let Some(rest) = link.strip_prefix("//") {
        return Some(format!("{scheme}//{rest}"));
    }
    let after = base.split("//").nth(1)?;
    let host = after.split('/').next()?;
    if link.starts_with('/') {
        return Some(format!("{scheme}//{host}{link}"));
    }
    let dir = base.split(['?', '#']).next()?.rsplit_once('/').map(|(d, _)| d)?;
    Some(format!("{dir}/{link}"))
}

pub fn images_in_html(page: &str, html: &str) -> Vec<String> {
    use regex::Regex;
    let meta = Regex::new(r#"(?i)<meta[^>]+(?:property|name)=["'](?:og:image|twitter:image)["'][^>]*content=["']([^"']+)["']|<meta[^>]+content=["']([^"']+)["'][^>]*(?:property|name)=["'](?:og:image|twitter:image)["']"#).unwrap();
    let img = Regex::new(r#"(?i)<img[^>]+?(?:data-src|data-url|src)=["']([^"']+)["']"#).unwrap();
    let href = Regex::new(r#"(?i)<a[^>]+href=["']([^"']+?(?:\.(?:png|jpe?g|webp|gif)(?:\?[^"']*)?|/attachments/[^"']+))["']"#).unwrap();
    let mut out: Vec<String> = vec![];
    let mut push = |u: Option<String>| {
        if let Some(u) = u {
            let low = u.to_lowercase();
            let junk = ["avatar", "smilie", "emoji", "favicon", "/styles/", "gravatar", "spacer", "pixel", "logo.svg", "badge", ".svg"]
                .iter()
                .any(|j| low.contains(j));
            if !junk && !out.contains(&u) {
                out.push(u);
            }
        }
    };
    for c in meta.captures_iter(html) {
        push(c.get(1).or(c.get(2)).and_then(|m| absolute(page, m.as_str())));
    }
    for c in href.captures_iter(html) {
        push(absolute(page, &c[1]));
    }
    for c in img.captures_iter(html) {
        push(absolute(page, &c[1]));
    }
    // a forum attachment and its small preview are the same picture
    let full: Vec<String> = out.clone();
    out.retain(|u| {
        let t = u.trim_end_matches('/');
        !(t.ends_with("/thumb") && full.iter().any(|f| f.trim_end_matches('/') == t.trim_end_matches("/thumb")))
    });
    out.truncate(80);
    out
}

/// Pictures added, and the ones that couldn't be downloaded (with why).
#[derive(Debug, Default, serde::Serialize)]
pub struct Added {
    pub added: usize,
    pub failed: Vec<String>,
    /// Left out: icons and badges, and pictures the game already has.
    pub skipped: usize,
}

/// Smaller than this is a site's icon or badge, not a screenshot.
const MIN_SHOT: (u32, u32) = (200, 112);

fn digest(bytes: &[u8]) -> Vec<u8> {
    <sha2::Sha256 as sha2::Digest>::digest(bytes).to_vec()
}

/// Fingerprints of the pictures a game (or a version) has on the shelf: its cover, banner...
/// and screenshots.
/// When the shelf can't be reached: the ones on this PC.
fn known_pictures(cfg: &Config, s: Shots) -> std::collections::HashSet<Vec<u8>> {
    let here = cfg.guest() || crate::pending::later(cfg);
    let shots = if here { s.cache() } else { s.shelf(cfg) };
    let dir = shots.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut all: Vec<PathBuf> = pictures_in(&dir).into_iter().map(|(_, p)| p).collect();
    all.extend(if here { shots_in(s) } else { pictures_in(&shots).into_iter().map(|(_, p)| p).collect() });
    all.into_iter().filter_map(|p| fs::read(p).ok()).map(|b| digest(&b)).collect()
}

/// Is a downloaded picture worth adding as a screenshot? Not an icon, and readable.
fn shot_worth_adding(bytes: &[u8]) -> bool {
    let Ok(r) = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format() else { return false };
    match r.into_dimensions() {
        Ok((w, h)) => w >= MIN_SHOT.0 && h >= MIN_SHOT.1,
        Err(_) => false,
    }
}

/// Download pictures and add them as screenshots (onto the shelf). One that fails doesn't stop the others.
pub fn add_screenshots_from_urls(cfg: &Config, g: &Game, urls: &[String]) -> Result<Added> {
    add_shots_from_urls(cfg, Shots::Game(g), urls)
}

/// The same, as a game's screenshots or a version's own.
pub fn add_shots_from_urls(cfg: &Config, s: Shots, urls: &[String]) -> Result<Added> {
    // without the server: downloaded here, kept here until the shelf is back (a guest's stay here)
    if cfg.server_mode() && !cfg.guest() && !crate::pending::later(cfg) {
        if matches!(s, Shots::Version(_)) {
            crate::remote::require_own_shots(cfg)?;
        }
        return crate::remote::screenshots_from_urls(cfg, s, urls);
    }
    let dir = dirs::cache_dir().unwrap_or_else(|| crate::config::home().join(".cache")).join("steam-fan/shots");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let mut files = vec![];
    let mut out = Added::default();
    // the same picture under two addresses, or one the game has already
    let mut seen = known_pictures(cfg, s);
    for (i, u) in urls.iter().enumerate() {
        match download(u) {
            Ok(bytes) => {
                if !shot_worth_adding(&bytes) || !seen.insert(digest(&bytes)) {
                    out.skipped += 1;
                    continue;
                }
                let p = dir.join(format!("{i:03}"));
                fs::write(&p, bytes)?;
                files.push(p);
            }
            Err(e) => out.failed.push(format!("{e:#}")),
        }
    }
    let n = if files.is_empty() { Ok(0) } else { add_shots(cfg, s, &files) };
    let _ = fs::remove_dir_all(&dir);
    out.added = n?;
    if out.added == 0 && out.skipped == 0 && !out.failed.is_empty() {
        bail!("none of the pictures could be downloaded: {}", out.failed.join("; "));
    }
    Ok(out)
}

#[cfg(test)]
mod page_tests {
    use super::*;

    #[test]
    fn crop_takes_the_part_in_the_frame() {
        let mut img = image::RgbImage::new(200, 100);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = if x < 100 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 0, 255]) };
        }
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let png = png.into_inner();
        // the right half, as a square
        let out = crop(&png, Crop { x: 0.5, y: 0.0, w: 0.5, h: 1.0 }).unwrap();
        let got = image::load_from_memory(&out).unwrap().to_rgb8();
        assert_eq!((got.width(), got.height()), (100, 100));
        let px = got.get_pixel(50, 50);
        assert!(px[2] > 200 && px[0] < 60, "blue half: {px:?}");
        // the whole picture: left as it was
        assert_eq!(crop(&png, Crop { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }).unwrap(), png);
        // a frame past the edge is held inside the picture
        let out = crop(&png, Crop { x: 0.9, y: 0.5, w: 0.5, h: 0.9 }).unwrap();
        let got = image::load_from_memory(&out).unwrap();
        assert_eq!((got.width(), got.height()), (20, 50));
    }

    #[test]
    fn pages_seen_keep_their_pictures() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_CACHE_HOME", t.path());
        let u = "https://example.com/shot.png";
        fs::create_dir_all(seen_dir()).unwrap();
        fs::write(seen_file(u), b"png").unwrap();
        remember_page("https://example.com/game", &[u.to_string(), "https://example.com/never-shown.png".into()]);
        remember_page("https://example.com/empty", &["https://example.com/x.png".into()]);
        let pages = seen_pages();
        assert_eq!(pages.len(), 1, "a page none of whose pictures were shown isn't listed");
        assert_eq!(pages[0].pictures, [u]);
        assert_eq!(download(u).unwrap(), b"png", "kept: not fetched again");
        std::env::remove_var("XDG_CACHE_HOME");
    }
    #[test]
    fn images_from_a_showcase_page() {
        let html = r#"<html><head><meta property="og:image" content="https://sonicfangameshq.com/data/showcase/742.jpg?1700"></head>
        <body><img src="/data/avatars/s/1.jpg"><a href="/forums/attachments/shot1-png.1234/"><img src="/forums/attachments/shot1-png.1234/thumb"></a>
        <img data-src="//cdn.example.com/a.webp"><img src="data:image/gif;base64,xx"><img src="images/rel.png"></body></html>"#;
        let got = images_in_html("https://sonicfangameshq.com/forums/showcase/advpack.742/", html);
        assert_eq!(
            got,
            [
                "https://sonicfangameshq.com/data/showcase/742.jpg?1700",
                "https://sonicfangameshq.com/forums/attachments/shot1-png.1234/",
                "https://cdn.example.com/a.webp",
                "https://sonicfangameshq.com/forums/showcase/advpack.742/images/rel.png",
            ]
        );
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;

    #[test]
    fn big_pictures_get_a_window_sized_copy() {
        let t = tempfile::tempdir().unwrap();
        // a small picture is shown as it is
        let small = t.path().join("icon.png");
        image::RgbImage::from_pixel(64, 64, image::Rgb([9, 9, 9])).save(&small).unwrap();
        assert_eq!(view_copy(&small, view_size(Some(Art::Icon), false)), small);
        // a huge banner gets a copy once, at most as big as shown, and the original stays
        let hero = t.path().join("hero.png");
        image::RgbImage::from_fn(3840, 1240, |x, y| image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x ^ y) % 239) as u8])).save(&hero).unwrap();
        let v = view_copy(&hero, view_size(Some(Art::Hero), false));
        assert!(v.starts_with(t.path().join(VIEWS)) && v.extension().unwrap() == "jpg", "{v:?}");
        let (w, h) = image::image_dimensions(&v).unwrap();
        assert!(w <= 2560 && h <= 1440 && w == 2560, "{w}x{h}");
        assert_eq!(view_copy(&hero, view_size(Some(Art::Hero), false)), v, "made once");
        assert!(pictures_in(t.path()).iter().all(|(_, p)| !p.starts_with(t.path().join(VIEWS))), "copies aren't pictures of the game");
        // a see-through logo stays see-through
        let logo = t.path().join("logo.png");
        image::RgbaImage::from_fn(2000, 800, |x, _| image::Rgba([200, 10, 10, if x < 1000 { 0 } else { 255 }])).save(&logo).unwrap();
        let lv = view_copy(&logo, view_size(Some(Art::Logo), false));
        assert_eq!(lv.extension().unwrap(), "png");
        // a broken file: the original is shown (and the window says it can't)
        let bad = t.path().join("cover.png");
        fs::write(&bad, b"not a picture").unwrap();
        assert_eq!(view_copy(&bad, (10, 10)), bad);
        // replaced: its copies are forgotten
        forget_views(t.path(), "hero");
        assert!(!v.exists());
    }
}

#[cfg(test)]
mod shot_tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(w, h, image::Rgb([1, 2, 3])).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn icons_are_not_screenshots() {
        assert!(!shot_worth_adding(&png(64, 64)), "a site icon");
        assert!(!shot_worth_adding(&png(400, 60)), "a badge");
        assert!(shot_worth_adding(&png(400, 224)), "a small preview is still a picture of the game");
        assert!(!shot_worth_adding(b"<html>not a picture</html>"));
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;

    #[test]
    fn a_soft_place_is_kept_only_when_set() {
        let none = Info::default();
        assert!(!toml::to_string(&none).unwrap().contains("place"), "no placement: nothing written");
        let i = Info { place: Place { group: "Sonic The Hedgehog/Sonic - Infinity Engine/".into(), ..Default::default() }, ..Default::default() };
        let back: Info = toml::from_str(&toml::to_string(&i).unwrap()).unwrap();
        assert_eq!(back.place.shown_group(), "Sonic - Infinity Engine");
        // an info.toml from before placements reads fine
        let old: Info = toml::from_str("description = \"x\"").unwrap();
        assert!(old.place.is_empty());
    }
}
