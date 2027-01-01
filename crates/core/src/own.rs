//! What one version of a game keeps for itself: its own pictures and its own info
//! (description, made by, released, links, download link).
//!
//! A version is a member of its game; the game is the group. Text and screenshots a version
//! leaves empty come from the newest version; pictures from the newest version, then the game
//! (the game's pictures are also Steam's library entry). The game's own text, from before it was
//! kept in versions, isn't shown on any version: it's often one version's (see `series`).
//! Changing one version's text changes only that version: when the newest one's changes, the
//! versions that showed it keep what they showed, as their own. The download link is the
//! exception: an older version without its own link has none (the game's link brings the newest).
//! Changes made while the shelf can't be reached are kept on this PC until it's back (`pending`).
//!
//! On the shelf: `artwork/<kind>/<game>/<version folder>/own/`. Pictures lying in the version's
//! folder itself are from before versions were one game (each was a game then, with pictures
//! found for it automatically); they don't count as its own, so every version shows the newest
//! version's or the game's until you give it something of its own.
//! Info and screenshots lying there do count: they were added for that game by hand (its
//! description, its page), so a version without `own/info.toml` keeps that info, and its
//! screenshots move into `own/screenshots`.
//! On this PC: `<the game's picture cache>/versions/<crc of the folder name>/`.

use crate::artwork::{self, Art, Info, EXTS};
use crate::config::Config;
use crate::library::Title;
use crate::shelf::Game;
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::PathBuf;

const INFO: &str = "info.toml";
/// With a server: which pictures it has for this version, with their dates.
const REMOTE_ART: &str = "server-art.json";

/// The version's own folder on the shelf.
pub fn dir(cfg: &Config, v: &Game) -> PathBuf {
    artwork::version_dir(cfg, v).join("own")
}

/// The version's own folder on this PC.
pub fn cache(v: &Game) -> PathBuf {
    cache_for(&v.title_id(), &v.version)
}

/// The same, from the game's id and the version's folder name (all a picture address carries).
pub fn cache_for(title_id: &str, folder: &str) -> PathBuf {
    crate::config::data_dir()
        .join("art")
        .join(format!("{:08x}", crc32fast::hash(title_id.as_bytes())))
        .join("versions")
        .join(format!("{:08x}", crc32fast::hash(folder.as_bytes())))
}

/// Only what a version can have for itself.
fn content(i: &Info) -> Info {
    Info {
        description: i.description.trim().to_string(),
        developer: i.developer.trim().to_string(),
        released: i.released.trim().to_string(),
        links: i.links.iter().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect(),
        page: i.page.trim().to_string(),
        download: i.download.trim().to_string(),
        ..Default::default()
    }
}

/// The version's own info (empty fields: it has none of its own).
pub fn info(v: &Game) -> Info {
    crate::mine::over(&cache(v), cached_info(v))
}

/// The same, only what the shelf says.
fn cached_info(v: &Game) -> Info {
    fs::read_to_string(cache(v).join(INFO)).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
}

/// The info a version had when it was a game of its own (in its folder, beside `own/`).
fn earlier_info(cfg: &Config, v: &Game) -> Info {
    let i: Info = fs::read_to_string(artwork::version_dir(cfg, v).join(INFO)).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default();
    content(&i)
}

/// The version's own info on the shelf: `own/info.toml`, else what it had as a game of its own.
fn shelf_info(cfg: &Config, v: &Game) -> Info {
    match fs::read_to_string(dir(cfg, v).join(INFO)) {
        Ok(s) => toml::from_str(&s).unwrap_or_default(),
        Err(_) => earlier_info(cfg, v),
    }
}

fn write_info(dir: &std::path::Path, i: &Info) -> Result<()> {
    write_info_keep(dir, i, false)
}

/// `keep`: write the file even when it's empty (it hides the info from before versions).
fn write_info_keep(dir: &std::path::Path, i: &Info, keep: bool) -> Result<()> {
    let p = dir.join(INFO);
    if *i == Info::default() && !keep {
        let _ = fs::remove_file(p);
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    fs::write(p, toml::to_string_pretty(i)?)?;
    Ok(())
}

/// Save the version's own info. Empty fields go back to being inherited.
pub fn save_info(cfg: &Config, v: &Game, i: &Info) -> Result<()> {
    if v.version.is_empty() {
        bail!("{} isn't kept in versions", v.name);
    }
    let i = content(i);
    if cfg.guest() {
        return crate::mine::save_info(&cache(v), &cached_info(v), &i);
    }
    if crate::pending::later(cfg) {
        write_info(&cache(v), &i)?;
        return crate::pending::add(crate::pending::Change::OwnInfo { id: v.id.clone() });
    }
    if cfg.server_mode() {
        crate::remote::require(cfg)?.send_json::<serde_json::Value>("PUT", &format!("/info?id={}&own=1", crate::remote::q(&v.id)), serde_json::to_value(&i)?)?;
        return crate::remote::update_own(cfg, v);
    } else {
        if !cfg.shelf_online() {
            bail!("the shelf isn't reachable");
        }
        // emptied by hand: the info from before versions must not come back
        let keep = earlier_info(cfg, v) != Info::default();
        write_info_keep(&dir(cfg, v), &i, keep)?;
    }
    write_info(&cache(v), &i)
}

/// Save a version's own info, changing no other version: when it's the newest, the versions
/// that showed its text (having none of their own) keep that text, as their own.
pub fn save_info_alone(cfg: &Config, t: &Title, v: &Game, i: &Info) -> Result<()> {
    let new = content(i);
    if newest(t).map_or(false, |n| n.id == v.id) {
        let old = info(v);
        for w in t.versions.iter().filter(|w| w.id != v.id) {
            let mut own = info(w);
            let mut changed = false;
            for (mine, was, now) in [
                (&mut own.description, &old.description, &new.description),
                (&mut own.developer, &old.developer, &new.developer),
                (&mut own.released, &old.released, &new.released),
                (&mut own.page, &old.page, &new.page),
            ] {
                if mine.trim().is_empty() && !was.trim().is_empty() && was != now {
                    *mine = was.clone();
                    changed = true;
                }
            }
            if own.links.is_empty() && !old.links.is_empty() && old.links != new.links {
                own.links = old.links.clone();
                changed = true;
            }
            if changed {
                save_info(cfg, w, &own)?;
            }
        }
    }
    save_info(cfg, v, &new)
}

/// The version's own picture on this PC.
pub fn local(v: &Game, art: Art) -> Option<PathBuf> {
    artwork::shown_in(&cache(v), art)
}

/// Which pictures the version has for itself.
pub fn arts(v: &Game) -> Vec<Art> {
    Art::all().into_iter().filter(|a| local(v, *a).is_some()).collect()
}

fn clear(dir: &std::path::Path, art: Art) {
    for e in EXTS {
        let _ = fs::remove_file(dir.join(format!("{}.{e}", art.name())));
    }
    artwork::forget_views(dir, art.name());
}

/// Give the version a picture of its own.
pub fn store(cfg: &Config, v: &Game, art: Art, bytes: &[u8]) -> Result<PathBuf> {
    if v.version.is_empty() {
        bail!("{} isn't kept in versions", v.name);
    }
    let (data, ext) = artwork::steam_picture(bytes)?;
    if cfg.guest() {
        return crate::mine::store(&cache(v), art, &data, ext);
    }
    let later = crate::pending::later(cfg);
    if later {
        // kept here until the shelf is back
    } else if cfg.server_mode() {
        crate::remote::require(cfg)?.put_bytes(&format!("/art?id={}&kind={}&own=1", crate::remote::q(&v.id), art.name()), &data)?;
    } else {
        if !cfg.shelf_online() {
            bail!("the shelf isn't reachable, so the picture can't be saved there");
        }
        let d = dir(cfg, v);
        fs::create_dir_all(&d).with_context(|| format!("cannot write to {}", d.display()))?;
        clear(&d, art);
        fs::write(d.join(format!("{}.{ext}", art.name())), &data)?;
    }
    let c = cache(v);
    fs::create_dir_all(&c)?;
    clear(&c, art);
    let p = c.join(format!("{}.{ext}", art.name()));
    fs::write(&p, &data)?;
    if later {
        crate::pending::add(crate::pending::Change::Art { id: v.id.clone(), own: true, art })?;
    } else if cfg.server_mode() {
        crate::remote::update_own(cfg, v)?;
    }
    Ok(p)
}

/// Take a version's own picture away: it uses the newest version's, or the game's, again.
/// (A guest's own: the one the shelf has for it.)
pub fn remove(cfg: &Config, v: &Game, art: Art) -> Result<()> {
    if cfg.guest() {
        crate::mine::remove(&cache(v), art);
        return Ok(());
    }
    if crate::pending::later(cfg) {
        clear(&cache(v), art);
        return crate::pending::add(crate::pending::Change::Art { id: v.id.clone(), own: true, art });
    }
    if cfg.server_mode() {
        crate::remote::require(cfg)?.delete(&format!("/art?id={}&kind={}&own=1", crate::remote::q(&v.id), art.name()))?;
        clear(&cache(v), art);
        return crate::remote::update_own(cfg, v);
    }
    clear(&dir(cfg, v), art);
    clear(&cache(v), art);
    Ok(())
}

/// Bring the version's own pictures and info from the shelf to this PC.
/// With a server: from the list the server sent (pictures come when shown).
/// Not while a change made here waits for the shelf (it would be undone).
pub fn mirror(cfg: &Config, v: &Game) -> bool {
    if v.version.is_empty() || crate::pending::waiting(&v.id) {
        return false;
    }
    if cfg.server_mode() {
        return fetch(cfg, v).unwrap_or(false);
    }
    let (src, dst) = (dir(cfg, v), cache(v));
    let mut changed = false;
    let found = artwork::pictures_in(&src);
    for a in Art::all() {
        match artwork::pick(&found, &[a.name()]) {
            Some(p) => {
                let ext = artwork::is_image(&p.to_string_lossy()).unwrap_or("png");
                let d = dst.join(format!("{}.{ext}", a.name()));
                if !artwork::same_file(&p, &d) {
                    let _ = fs::create_dir_all(&dst);
                    clear(&dst, a);
                    changed |= fs::copy(&p, &d).is_ok();
                }
            }
            None if local(v, a).is_some() => {
                clear(&dst, a);
                changed = true;
            }
            None => {}
        }
    }
    let i = shelf_info(cfg, v);
    if i != info(v) {
        let _ = write_info(&dst, &i);
        changed = true;
    }
    // screenshots added when it was a game of its own become its own
    let shots = artwork::Shots::Version(v).shelf(cfg);
    let before = artwork::version_dir(cfg, v).join("screenshots");
    if !shots.exists() && !artwork::pictures_in(&before).is_empty() {
        let _ = fs::create_dir_all(shots.parent().unwrap());
        let _ = fs::rename(&before, &shots);
    }
    changed |= artwork::mirror_shots(&shots, &artwork::Shots::Version(v).cache());
    changed
}

/// What the server says this version has (from the library snapshot or after a change).
/// Not while a change made here waits for the server (it would be undone).
pub fn remember_remote(v: &Game, i: &Info, art: &[(Art, i64)], shots: &[String]) -> Result<()> {
    if crate::pending::waiting(&v.id) {
        return Ok(());
    }
    let c = cache(v);
    fs::create_dir_all(&c)?;
    write_info(&c, i)?;
    fs::write(c.join(REMOTE_ART), serde_json::to_string(art)?)?;
    let s = artwork::Shots::Version(v);
    fs::write(s.remote_list(), serde_json::to_string(shots)?)?;
    // screenshots the server no longer has
    for (stem, p) in artwork::pictures_in(&s.cache()) {
        if !shots.iter().any(|n| p.file_name().map_or(false, |f| f.to_string_lossy() == *n)) {
            let _ = fs::remove_file(&p);
            artwork::forget_views(&s.cache(), &stem);
        }
    }
    // pictures the server no longer has
    for a in Art::all() {
        if !art.iter().any(|(k, _)| *k == a) {
            clear(&c, a);
        }
    }
    Ok(())
}

/// What a version shows as screenshots: its own, else the newest version's.
/// With whose they are: None its own (or, for a game without versions, the game's),
/// Some(version folder) the newest version's.
pub fn shown_shots<'a>(t: &'a Title, v: &'a Game) -> (artwork::Shots<'a>, Option<String>) {
    let own = artwork::Shots::of(v, true);
    if v.version.is_empty() || !artwork::shots_in(own).is_empty() {
        return (own, None);
    }
    if let Some(n) = newest(t).filter(|n| n.id != v.id) {
        let theirs = artwork::Shots::Version(n);
        if !artwork::shots_in(theirs).is_empty() {
            return (theirs, Some(n.version.clone()));
        }
    }
    (own, None)
}

/// With a server: fetch this version's pictures that are new or changed.
pub fn fetch(cfg: &Config, v: &Game) -> Result<bool> {
    if crate::pending::waiting(&v.id) {
        return Ok(false);
    }
    let c = cache(v);
    let mut changed = false;
    for (a, mtime) in crate::remote::listed(&c).unwrap_or_default() {
        let have = artwork::pick_in(&c, a);
        if have.as_ref().map_or(false, |p| crate::shelf::mtime(p) / 1_000_000_000 >= mtime) {
            continue;
        }
        let bytes = crate::remote::require(cfg)?.get_bytes(&format!("/art?id={}&kind={}&own=1", crate::remote::q(&v.id), a.name()))?;
        crate::remote::keep_picture(&c, a.name(), &bytes, mtime)?;
        changed = true;
    }
    Ok(changed)
}

/// For the server: a version's own info and pictures (with dates), as a PC keeps them.
pub fn parts(v: &Game) -> (Info, Vec<(Art, i64)>) {
    let pics = Art::all().into_iter().filter_map(|a| local(v, a).map(|p| (a, crate::shelf::mtime(&p) / 1_000_000_000))).collect();
    (info(v), pics)
}

// ---------------------------------------------------------------- what is shown

/// The newest version of the game `v` belongs to (`v` itself for a game without versions).
fn newest<'a>(t: &'a Title) -> Option<&'a Game> {
    t.versions.first()
}

/// What a version shows: its own info, else the newest version's.
pub fn effective_info(t: &Title, v: &Game) -> Info {
    merged(t, v, info(v))
}

/// What a version would show without anything of its own (shown as hints while editing).
pub fn inherited_info(t: &Title, v: &Game) -> Info {
    merged(t, v, Info::default())
}

/// The game's own text (from before it was kept in versions) isn't shown on a version: it's
/// often one version's, which every other one would show as its own (see `series`).
fn merged(t: &Title, v: &Game, own: Info) -> Info {
    let game = artwork::info(&t.game);
    if v.version.is_empty() {
        return game;
    }
    let top = newest(t).filter(|n| n.id != v.id).map(info).unwrap_or_default();
    let pick = |a: &str, b: &str| [a, b].into_iter().find(|s| !s.trim().is_empty()).unwrap_or("").to_string();
    let is_newest = newest(t).map_or(true, |n| n.id == v.id);
    Info {
        description: pick(&own.description, &top.description),
        developer: pick(&own.developer, &top.developer),
        released: pick(&own.released, &top.released),
        page: pick(&own.page, &top.page),
        links: [own.links, top.links].into_iter().find(|l| !l.is_empty()).unwrap_or_default(),
        // a link brings one particular file: an older version doesn't get the newest's; the
        // newest uses the game's (Check for update and Re-download do too)
        download: if !own.download.is_empty() {
            own.download
        } else if is_newest {
            game.download.clone()
        } else {
            String::new()
        },
        ..game
    }
}

/// The game's own text, from before it was kept in versions (only the text; None: it has none,
/// or a version has taken its description as its own already).
/// Not shown on any version: offered for one to take as its own.
pub fn series(t: &Title) -> Option<Info> {
    if t.versions.is_empty() {
        return None;
    }
    let mut i = content(&artwork::info(&t.game));
    i.download.clear();
    let d = i.description.trim();
    if i == Info::default() || (!d.is_empty() && t.versions.iter().any(|v| info(v).description.trim() == d)) {
        return None;
    }
    Some(i)
}

/// Where a picture shown for a version comes from: its own, the newest version's, or the game's.
/// The folder name says which version's own picture it is (None: the game's).
pub fn effective_art(t: &Title, v: &Game, a: Art) -> Option<(PathBuf, Option<String>)> {
    if !v.version.is_empty() {
        if let Some(p) = local(v, a) {
            return Some((p, Some(v.version.clone())));
        }
        if let Some(n) = newest(t).filter(|n| n.id != v.id) {
            if let Some(p) = local(n, a) {
                return Some((p, Some(n.version.clone())));
            }
        }
    }
    artwork::local(&t.game, a).map(|p| (p, None))
}

/// Every picture a game and its versions show, with each picture folder read once
/// (the library asks for hundreds of games at a time).
pub struct Shown {
    game: Pictures,
    /// each version's own pictures, newest version first
    versions: Vec<(String, String, Pictures)>,
}

/// The pictures in one picture folder, and what the server has beside them.
struct Pictures {
    /// a guest's own, then the shelf's
    here: Vec<(String, PathBuf)>,
    there: Vec<(Art, i64)>,
    /// what a guest's Steam-Fan found where the shelf has none
    found: Vec<(String, PathBuf)>,
}

/// One picture to show.
#[derive(Debug, PartialEq)]
pub struct Picture {
    /// None: it isn't on this PC yet, the server has it.
    pub path: Option<PathBuf>,
    /// Its date (Unix seconds): the same before and after it's fetched.
    pub date: u64,
    /// The version folder it comes from (None: the game's own).
    pub from: Option<String>,
}

impl Pictures {
    fn of(dir: &std::path::Path, server: bool) -> Pictures {
        let mut here = crate::mine::pictures(dir);
        here.extend(artwork::pictures_in(dir));
        // (the list is only needed when something isn't here)
        let whole = Art::all().into_iter().all(|a| artwork::pick(&here, &[a.name()]).is_some());
        let there = if server && !whole { crate::remote::listed(dir).unwrap_or_default() } else { vec![] };
        Pictures { here, there, found: if whole { vec![] } else { crate::mine::found(dir) } }
    }

    fn get(&self, a: Art) -> Option<(Option<PathBuf>, u64)> {
        let shown = |p: PathBuf| {
            let date = (crate::shelf::mtime(&p) / 1_000_000_000).max(0) as u64;
            (Some(p), date)
        };
        if let Some(p) = artwork::pick(&self.here, &[a.name()]) {
            return Some(shown(p));
        }
        let there = self.there.iter().find(|(k, _)| *k == a).map(|(_, date)| (None, (*date).max(0) as u64));
        there.or_else(|| artwork::pick(&self.found, &[a.name()]).map(shown))
    }
}

impl Shown {
    /// `server`: the games come from a server. Pictures it has and this PC doesn't yet are
    /// shown too: the window fetches those when they're on screen.
    pub fn of(t: &Title, server: bool) -> Shown {
        Shown {
            game: Pictures::of(&artwork::cache_dir(&t.game), server),
            versions: t.versions.iter().map(|v| (v.id.clone(), v.version.clone(), Pictures::of(&cache(v), server))).collect(),
        }
    }

    /// The picture shown for the game (`version` None) or one version: its own, the newest
    /// version's, the game's.
    pub fn pick(&self, version: Option<&str>, a: Art) -> Option<Picture> {
        if let Some(id) = version {
            let mut chain: Vec<&(String, String, Pictures)> = self.versions.iter().filter(|(vid, _, _)| vid == id).collect();
            if let Some(n) = self.versions.first().filter(|(vid, _, _)| vid != id) {
                chain.push(n);
            }
            for (_, folder, pics) in chain {
                if let Some((path, date)) = pics.get(a) {
                    return Some(Picture { path, date, from: Some(folder.clone()) });
                }
            }
        }
        self.game.get(a).map(|(path, date)| Picture { path, date, from: None })
    }

    /// The pictures a version has of its own.
    pub fn own(&self, id: &str) -> Vec<Art> {
        self.versions
            .iter()
            .find(|(vid, _, _)| vid == id)
            .map(|(_, _, pics)| Art::all().into_iter().filter(|a| pics.get(*a).is_some()).collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::{Kind, Platform};

    fn game(rel: &str, version: &str) -> Game {
        Game {
            id: Game::make_id(Kind::Fan, "", rel),
            kind: Kind::Fan,
            rel: rel.into(),
            system: String::new(),
            name: "Sonic Boll".into(),
            version: version.into(),
            group: "Sonic".into(),
            program: "boll.exe".into(),
            platform: Platform::Windows,
            appid: 0,
            buildid: String::new(),
            installdir: String::new(),
            size: 0,
            built: 0, packed: false,
        }
    }

    #[test]
    fn versions_borrow_text_from_the_newest_not_the_game() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let old = game("Sonic/Sonic Boll/0.0.1", "0.0.1");
        let new = game("Sonic/Sonic Boll/3.2.1", "3.2.1");
        let title = Title { game: new.clone(), versions: vec![new.clone(), old.clone()], pinned: false, newest_marked: false };
        // the game's own info
        fs::create_dir_all(artwork::cache_dir(&new)).unwrap();
        let g = Info { description: "A ball game".into(), developer: "Fans".into(), download: "https://x/3.2.1.zip".into(), ..Default::default() };
        fs::write(artwork::cache_dir(&new).join("info.toml"), toml::to_string(&g).unwrap()).unwrap();
        assert_eq!(effective_info(&title, &old).description, "", "the game's text is no version's");
        assert_eq!(effective_info(&title, &new).description, "");
        let offered = series(&title).unwrap();
        assert_eq!((offered.description.as_str(), offered.developer.as_str(), offered.download.as_str()), ("A ball game", "Fans", ""));
        // taken by a version as its own: no longer offered
        write_info(&cache(&old), &Info { description: "A ball game ".into(), ..Default::default() }).unwrap();
        assert!(series(&title).is_none(), "the old version took it");
        write_info(&cache(&old), &Info::default()).unwrap();
        assert!(series(&title).is_some());
        assert_eq!(effective_info(&title, &old).download, "", "an old version doesn't get the newest's link");
        assert_eq!(effective_info(&title, &new).download, "https://x/3.2.1.zip", "the newest uses the game's link");
        // the newest version says something of its own: older ones show it too
        write_info(&cache(&new), &Info { description: "Boll 3".into(), ..Default::default() }).unwrap();
        assert_eq!(effective_info(&title, &old).description, "Boll 3");
        // the old one has its own
        write_info(&cache(&old), &Info { description: "The first demo".into(), download: "https://x/0.0.1.zip".into(), ..Default::default() }).unwrap();
        let e = effective_info(&title, &old);
        assert_eq!((e.description.as_str(), e.developer.as_str(), e.download.as_str()), ("The first demo", "", "https://x/0.0.1.zip"));
        // pictures the same way
        let png = |dir: &PathBuf, n: &str| {
            fs::create_dir_all(dir).unwrap();
            image::RgbImage::new(2, 2).save(dir.join(format!("{n}.png"))).unwrap();
        };
        assert!(effective_art(&title, &old, Art::Logo).is_none());
        png(&artwork::cache_dir(&new), "logo");
        assert_eq!(effective_art(&title, &old, Art::Logo).unwrap().1, None);
        png(&cache(&new), "logo");
        assert_eq!(effective_art(&title, &old, Art::Logo).unwrap().1.as_deref(), Some("3.2.1"));
        png(&cache(&old), "logo");
        assert_eq!(effective_art(&title, &old, Art::Logo).unwrap().1.as_deref(), Some("0.0.1"));
        assert_eq!(arts(&old), vec![Art::Logo]);
        let shown = Shown::of(&title, false);
        assert_eq!(shown.pick(Some(&old.id), Art::Logo).unwrap().from.as_deref(), Some("0.0.1"));
        assert_eq!(shown.pick(Some(&old.id), Art::Cover), None);
        assert_eq!(shown.pick(None, Art::Logo).unwrap().from, None);
        assert_eq!(shown.own(&old.id), vec![Art::Logo]);

        // the server has more than this PC: shown too, with the date it'll have here
        fs::write(cache(&new).join(REMOTE_ART), r#"[["logo", 5], ["cover", 1700000000]]"#).unwrap();
        assert_eq!(Shown::of(&title, false).pick(Some(&old.id), Art::Cover), None, "no server is set up");
        let shown = Shown::of(&title, true);
        assert_eq!(shown.pick(Some(&old.id), Art::Cover), Some(Picture { path: None, date: 1_700_000_000, from: Some("3.2.1".into()) }));
        assert!(shown.pick(Some(&new.id), Art::Logo).unwrap().path.is_some(), "what's here is used");
        assert_eq!(shown.own(&new.id), vec![Art::Cover, Art::Logo]);
        assert_eq!(shown.pick(None, Art::Cover), None);
    }

    /// Poker Boll was a game of its own with a description, then became a version of the series.
    #[test]
    fn info_from_before_versions_counts_as_its_own() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let cfg = Config { shelf: t.path().join("shelf").to_string_lossy().into_owned(), ..Default::default() };
        fs::create_dir_all(cfg.shelf().join("fangames")).unwrap();
        let v = game("Sonic/Sonic Boll/Poker Boll", "Poker Boll");
        let before = Info { description: "Poker!".into(), page: "https://gamebanana.com/mods/548177".into(), default_version: "x".into(), ..Default::default() };
        fs::create_dir_all(artwork::version_dir(&cfg, &v)).unwrap();
        fs::write(artwork::version_dir(&cfg, &v).join(INFO), toml::to_string(&before).unwrap()).unwrap();
        assert!(mirror(&cfg, &v));
        assert_eq!((info(&v).description.as_str(), info(&v).page.as_str(), info(&v).default_version.as_str()), ("Poker!", "https://gamebanana.com/mods/548177", ""));
        // written by hand: that wins
        save_info(&cfg, &v, &Info { description: "Poker Boll, cancelled".into(), ..Default::default() }).unwrap();
        mirror(&cfg, &v);
        assert_eq!(info(&v).description, "Poker Boll, cancelled");
        // emptied by hand: empty it stays
        save_info(&cfg, &v, &Info::default()).unwrap();
        mirror(&cfg, &v);
        assert_eq!(info(&v), Info::default());
    }

    /// Editing the newest version's text leaves the others as they were; screenshots are a
    /// version's own, else the newest's.
    #[test]
    fn one_version_changes_alone() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let cfg = Config { shelf: t.path().join("shelf").to_string_lossy().into_owned(), ..Default::default() };
        fs::create_dir_all(cfg.shelf().join("fangames")).unwrap();
        let old = game("Sonic/Sonic Boll/Poker Boll", "Poker Boll");
        let new = game("Sonic/Sonic Boll/Boll Deluxe", "Boll Deluxe");
        let title = Title { game: new.clone(), versions: vec![new.clone(), old.clone()], pinned: false, newest_marked: false };
        save_info(&cfg, &new, &Info { description: "Deluxe".into(), developer: "Boll Team".into(), ..Default::default() }).unwrap();
        assert_eq!(effective_info(&title, &old).description, "Deluxe", "nothing of its own: the newest's");
        save_info_alone(&cfg, &title, &new, &Info { description: "Deluxe 2".into(), developer: "Boll Team".into(), ..Default::default() }).unwrap();
        assert_eq!(effective_info(&title, &new).description, "Deluxe 2");
        assert_eq!(effective_info(&title, &old).description, "Deluxe", "kept what it showed");
        assert_eq!(info(&old).developer, "", "unchanged fields still borrowed");
        save_info_alone(&cfg, &title, &old, &Info { description: "Poker".into(), ..Default::default() }).unwrap();
        assert_eq!(effective_info(&title, &new).description, "Deluxe 2");

        // screenshots
        let png = |dir: &std::path::Path, n: &str, c: u8| {
            fs::create_dir_all(dir).unwrap();
            image::RgbImage::from_pixel(4, 4, image::Rgb([c, 0, 0])).save(dir.join(n)).unwrap();
        };
        let src = t.path().join("in");
        png(&src, "a.png", 1);
        png(&src, "b.png", 2);
        artwork::add_shots(&cfg, artwork::Shots::Game(&new), &[src.join("a.png")]).unwrap();
        let (s, from) = shown_shots(&title, &old);
        assert!(matches!(s, artwork::Shots::Version(v) if v.id == old.id) && from.is_none(), "the game's aren't shown on a version");
        assert_eq!(artwork::add_shots(&cfg, artwork::Shots::Version(&new), &[src.join("a.png"), src.join("a.png")]).unwrap(), 1, "the same picture once");
        let (s, from) = shown_shots(&title, &old);
        assert!(matches!(s, artwork::Shots::Version(v) if v.id == new.id) && from.as_deref() == Some("Boll Deluxe"));
        // names are never used twice: a picture shown under an old name would be the old one
        let first = artwork::shot_names(artwork::Shots::Version(&new));
        artwork::remove_shot(&cfg, artwork::Shots::Version(&new), &first[0]).unwrap();
        artwork::add_shots(&cfg, artwork::Shots::Version(&new), &[src.join("b.png")]).unwrap();
        let second = artwork::shot_names(artwork::Shots::Version(&new));
        assert_eq!(second.len(), 1);
        assert_ne!(first[0], second[0]);
        // the old one's screenshots from when it was a game of its own become its own
        png(&artwork::version_dir(&cfg, &old).join("screenshots"), "001.png", 3);
        assert!(mirror(&cfg, &old));
        assert_eq!(artwork::shot_names(artwork::Shots::Version(&old)), ["001.png"]);
        assert!(artwork::Shots::Version(&old).shelf(&cfg).join("001.png").is_file());
        let (_, from) = shown_shots(&title, &old);
        assert_eq!(from, None, "its own");
    }

    /// The shelf can't be reached: changes are kept on this PC (and shown), and sent when it's back.
    #[test]
    fn changes_wait_for_the_shelf() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let cfg = Config { shelf: t.path().join("shelf").to_string_lossy().into_owned(), ..Default::default() };
        let old = game("Sonic/Sonic Boll/Poker Boll", "Poker Boll");
        let new = game("Sonic/Sonic Boll/Boll Deluxe", "Boll Deluxe");
        let title = Title { game: new.clone(), versions: vec![new.clone(), old.clone()], pinned: false, newest_marked: false };
        let mut db = crate::Db::open(&t.path().join("library.db")).unwrap();
        let mut groups = std::collections::HashMap::new();
        groups.insert("x".to_string(), crate::shelf::GroupScan { path: "fangames/Sonic".into(), mtime: 0, form: crate::shelf::FORM, subgroups: vec![], games: vec![new.clone(), old.clone()], folders: vec![] });
        db.save_groups(&groups).unwrap();
        crate::pending::TEST_ON.with(|c| c.set(true));

        // offline: kept here, shown at once
        save_info_alone(&cfg, &title, &old, &Info { description: "Poker".into(), ..Default::default() }).unwrap();
        assert_eq!(effective_info(&title, &old).description, "Poker");
        let src = t.path().join("in");
        fs::create_dir_all(&src).unwrap();
        image::RgbImage::from_pixel(4, 4, image::Rgb([9, 0, 0])).save(src.join("a.png")).unwrap();
        image::RgbImage::from_pixel(4, 4, image::Rgb([8, 0, 0])).save(src.join("c.png")).unwrap();
        assert_eq!(artwork::add_shots(&cfg, artwork::Shots::Version(&old), &[src.join("a.png"), src.join("a.png")]).unwrap(), 1);
        store(&cfg, &old, Art::Logo, &fs::read(src.join("a.png")).unwrap()).unwrap();
        crate::library::set_version(&cfg, &title, "Poker Boll").unwrap();
        assert_eq!(artwork::info(&title.game).default_version, "Poker Boll", "Play's choice holds on this PC");
        assert_eq!(artwork::shot_names(artwork::Shots::Version(&old)).len(), 1);
        assert!(crate::pending::waiting(&old.id) && crate::pending::waiting(&title.id()));
        assert!(!mirror(&cfg, &old), "the shelf's copy doesn't undo it");
        assert_eq!(crate::pending::flush(&cfg, &db).unwrap(), 0, "nothing sent while it's away");

        // the shelf is back: everything goes there
        fs::create_dir_all(cfg.shelf().join("fangames")).unwrap();
        assert!(crate::pending::flush(&cfg, &db).unwrap() >= 4);
        assert_eq!(crate::pending::count(), 0, "all sent");
        assert_eq!(shelf_info(&cfg, &old).description, "Poker");
        assert!(dir(&cfg, &old).join("logo.png").is_file());
        assert_eq!(artwork::pictures_in(&artwork::Shots::Version(&old).shelf(&cfg)).len(), 1);
        assert_eq!(artwork::shot_names(artwork::Shots::Version(&old)).len(), 1, "no copy twice on this PC");
        let on_shelf: Info = toml::from_str(&fs::read_to_string(artwork::shelf_dir(&cfg, &title.game).join(INFO)).unwrap()).unwrap();
        assert_eq!(on_shelf.default_version, "Poker Boll");

        // taken away offline, then sent
        fs::rename(cfg.shelf().join("fangames"), t.path().join("away")).unwrap();
        let name = artwork::shot_names(artwork::Shots::Version(&old)).remove(0);
        artwork::remove_shot(&cfg, artwork::Shots::Version(&old), &name).unwrap();
        artwork::add_shots(&cfg, artwork::Shots::Version(&old), &[src.join("c.png")]).unwrap();
        fs::rename(t.path().join("away"), cfg.shelf().join("fangames")).unwrap();
        crate::pending::flush(&cfg, &db).unwrap();
        let left = artwork::pictures_in(&artwork::Shots::Version(&old).shelf(&cfg));
        assert_eq!(left.len(), 1);
        assert_eq!(fs::read(&left[0].1).unwrap(), fs::read(src.join("c.png")).unwrap());
        crate::pending::TEST_ON.with(|c| c.set(false));
    }
}
