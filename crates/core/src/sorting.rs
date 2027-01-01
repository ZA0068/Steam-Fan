//! Sorting a download by itself: what in it is the game, what's only clutter, what the game is
//! called, and which folder on the shelf it belongs in.
//!
//! Where it belongs comes from the shelf as it is: a folder called like the game's series
//! (`Sonic The Hedgehog` for `Sonic Robo Blast 2`), or the folder its sisters are in. When that
//! isn't clear it says so, with the likely ones: then the one adding it is asked.

use crate::db::Db;
use crate::folders;
use crate::shelf::Kind;
use anyhow::Result;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

// ---------------------------------------------------------------- clutter

/// Never part of a game: what Windows and macOS leave in folders, links to web pages, shortcuts
/// to another PC's files, the torrent it came with.
fn litter(rel: &str) -> bool {
    let low = rel.to_lowercase();
    let name = low.rsplit('/').next().unwrap_or(&low);
    low.split('/').any(|p| p == "__macosx" || p == "@eadir")
        || ["thumbs.db", "desktop.ini", ".ds_store"].contains(&name)
        || name.starts_with("._")
        || ["url", "webloc", "lnk", "torrent"].contains(&ext(name))
}

fn ext(name: &str) -> &str {
    Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("")
}

/// Beside a console game in one file: notes of who put it up, covers, checksum lists, and
/// programs (a game for an emulator has none of its own).
const BESIDE_A_ROM: [&str; 36] = [
    "txt", "nfo", "diz", "md", "rtf", "doc", "docx", "htm", "html", "mht", "xps", "jpg", "jpeg", "png", "gif", "bmp", "webp", "ico", "sfv", "md5", "sha1", "sha256", "crc", "par2", "exe", "bat", "cmd", "com", "msi",
    "scr", "vbs", "ps1", "js", "jar", "apk", "dmg",
];

/// Console programs that may have files of their own beside them (pictures, texts they show).
const WITH_FILES: [&str; 4] = ["rpx", "dol", "elf", "nro"];

/// What in a download isn't part of the game: by its files (path, size), what kind of game it is,
/// and the types of console games (`roms`). Only what's surely clutter.
pub fn clutter(kind: Kind, roms: &[String], files: &[(String, u64)]) -> Vec<(String, u64)> {
    let low: Vec<String> = files.iter().map(|(n, _)| n.to_lowercase()).collect();
    let games: Vec<&str> = low.iter().map(|n| ext(n)).filter(|e| roms.iter().any(|r| r == e)).collect();
    let whole = kind == Kind::Rom && !games.is_empty() && !games.iter().any(|e| WITH_FILES.contains(e));
    let out: Vec<(String, u64)> = files.iter().zip(&low).filter(|((n, _), l)| litter(n) || (whole && BESIDE_A_ROM.contains(&ext(l)))).map(|(f, _)| f.clone()).collect();
    // (nothing but that: then it's what was meant)
    if out.len() == files.len() { vec![] } else { out }
}

// ---------------------------------------------------------------- names

/// A console game's name without what download sites put behind it:
/// `Pikmin 4 (World) (En,Ja) [0100B7C00933A000][v0].xci` is `Pikmin 4`.
pub fn rom_name(name: &str) -> String {
    let mut out = String::new();
    let mut deep = 0usize;
    for c in name.chars() {
        match c {
            '[' | '(' | '{' => deep += 1,
            ']' | ')' | '}' => deep = deep.saturating_sub(1),
            _ if deep == 0 => out.push(c),
            _ => {}
        }
    }
    // dots between words instead of spaces
    if !out.trim().contains(' ') && out.matches('.').count() > 1 {
        out = out.replace('.', " ");
    }
    let out = out.replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let out = out.trim_end_matches([' ', '-', '.', ',']).to_string();
    if out.chars().any(char::is_alphanumeric) { out } else { name.trim().to_string() }
}

/// A browser's second download of the same: `Game (1)`.
pub fn without_copy_number(name: &str) -> String {
    let n = name.trim();
    match n.rsplit_once(" (") {
        Some((a, b)) if b.len() <= 3 && b.ends_with(')') && b[..b.len() - 1].chars().all(|c| c.is_ascii_digit()) && !a.trim().is_empty() => a.trim().to_string(),
        _ => n.to_string(),
    }
}

// ---------------------------------------------------------------- where it belongs

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Belongs {
    /// The folder (`Sonic The Hedgehog`, `Sonic/Classic`; for an emulator game the system first:
    /// `Switch/Mario`). Empty: nothing fits.
    pub group: String,
    /// Clear enough to put it there without asking.
    pub sure: bool,
    /// The folders to choose from, the likeliest first.
    pub likely: Vec<String>,
}

/// Words that say nothing about which series a game is.
const EMPTY: [&str; 44] = [
    "the", "of", "and", "a", "an", "in", "on", "for", "to", "at", "vs", "with", "game", "games", "fan", "fangame", "fangames", "super", "new", "project", "deluxe", "edition", "ultimate", "legend", "legends", "story",
    "remake", "remastered", "hd", "dx", "online", "demo", "beta", "alpha", "plus", "classic", "collection", "series", "other", "misc", "version", "full", "pc", "recomp",
];

fn words(s: &str) -> Vec<String> {
    let all = s.to_lowercase();
    let w: Vec<String> = all.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 1 && !w.chars().all(|c| c.is_ascii_digit()) && !EMPTY.contains(w)).map(str::to_string).collect();
    w
}

/// `sonicworld` starts with `sonic`.
fn says(name: &[String], word: &str) -> bool {
    name.iter().any(|n| n == word || (word.len() >= 4 && n.starts_with(word)))
}

/// How well a folder's own name fits a game's: how many of its words are in it. 0: it doesn't.
fn fits(name: &[String], folder: &[String]) -> usize {
    let hits = folder.iter().filter(|w| says(name, w)).count();
    // `Fire Emblem`: its first word, and half of them at least
    if folder.first().is_some_and(|f| says(name, f)) && hits * 2 >= folder.len() { hits } else { 0 }
}

/// Where a new game belongs, from the folders and games that are on the shelf. `system`: an
/// emulator game's.
pub fn belongs(db: &Db, kind: Kind, system: &str, name: &str) -> Result<Belongs> {
    let all: Vec<String> = folders::list(db)?.into_iter().filter(|f| f.kind == kind).map(|f| f.path).collect();
    let games: Vec<(String, String)> = db.games()?.into_iter().filter(|g| g.kind == kind).map(|g| (folders::place_of(&g), g.name)).collect();
    Ok(pick(kind, system, name, &all, &games))
}

/// (`games`: where each is, and its name.)
fn pick(kind: Kind, system: &str, name: &str, all: &[String], games: &[(String, String)]) -> Belongs {
    let name = words(name);
    if kind == Kind::Rom {
        // the system's folder as it's written on the shelf
        let tops: Vec<String> = all.iter().filter(|p| !p.contains('/')).cloned().collect();
        let Some(top) = tops.iter().find(|t| t.eq_ignore_ascii_case(system)).cloned().or_else(|| (!system.is_empty()).then(|| system.to_string())) else {
            return Belongs { likely: tops, ..Default::default() };
        };
        let inner = sub(&name, &top, all);
        let mut likely = vec![inner.clone().unwrap_or_else(|| top.clone())];
        likely.extend(all.iter().filter(|p| **p == top || p.starts_with(&format!("{top}/"))).filter(|p| **p != likely[0]).cloned().collect::<Vec<_>>());
        return Belongs { group: likely[0].clone(), sure: true, likely };
    }
    struct Top<'a> {
        path: &'a str,
        fits: usize,
        sisters: usize,
        games: usize,
    }
    let mut by: HashMap<&str, Vec<&str>> = HashMap::new();
    for (place, n) in games {
        by.entry(place.split('/').next().unwrap_or("")).or_default().push(n);
    }
    let first = name.first().cloned().unwrap_or_default();
    let mut tops: Vec<Top> = all
        .iter()
        .filter(|p| !p.contains('/'))
        .map(|p| {
            let mine = by.get(p.as_str()).cloned().unwrap_or_default();
            // games of the same series there
            let sisters = if first.is_empty() { 0 } else { mine.iter().filter(|n| words(n).first() == Some(&first)).collect::<std::collections::BTreeSet<_>>().len() };
            Top { path: p, fits: fits(&name, &words(p)), sisters, games: mine.len() }
        })
        .collect();
    tops.sort_by(|a, b| (b.fits, b.sisters.min(1), b.sisters, b.games).cmp(&(a.fits, a.sisters.min(1), a.sisters, a.games)).then_with(|| a.path.cmp(b.path)));
    let named = tops.iter().filter(|t| t.fits > 0).count();
    let kin = tops.iter().filter(|t| t.sisters > 0).count();
    let sure = match named {
        1 => true,
        // called like none of them, but two or more of its series are in one, and in no other
        0 => kin == 1 && tops[0].sisters >= 2,
        // in several (`Mario & Sonic`): one is meant only when it says more of the name
        _ => tops[0].fits > tops[1].fits && tops[0].fits >= 2,
    };
    let fitting = named > 0 || kin > 0;
    let group = tops.first().filter(|_| fitting).map(|t| sub(&name, t.path, all).unwrap_or_else(|| t.path.to_string())).unwrap_or_default();
    let mut likely: Vec<String> = if group.is_empty() { vec![] } else { vec![group.clone()] };
    likely.extend(tops.iter().map(|t| t.path.to_string()).filter(|p| *p != group));
    likely.truncate(12);
    Belongs { group, sure, likely }
}

/// A folder inside `top` that the name says too: `Switch/Mario` for a Mario game,
/// `Sonic/Infinity Engine` only for one with both words.
fn sub(name: &[String], top: &str, all: &[String]) -> Option<String> {
    let outer = words(top);
    let pre = format!("{top}/");
    let mut best: Option<(usize, String)> = None;
    for p in all.iter().filter(|p| p.starts_with(&pre)) {
        let own: Vec<String> = words(&p[pre.len()..]).into_iter().filter(|w| !outer.contains(w)).collect();
        if !own.is_empty() && own.iter().all(|w| says(name, w)) && best.as_ref().is_none_or(|b| own.len() > b.0) {
            best = Some((own.len(), p.clone()));
        }
    }
    best.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roms() -> Vec<String> {
        ["nsp", "xci", "iso", "rpx", "wua"].map(String::from).to_vec()
    }
    fn files(n: &[&str]) -> Vec<(String, u64)> {
        n.iter().map(|n| (n.to_string(), 10)).collect()
    }
    fn names(v: Vec<(String, u64)>) -> Vec<String> {
        v.into_iter().map(|f| f.0).collect()
    }

    #[test]
    fn a_console_game_without_what_came_along() {
        let got = clutter(Kind::Rom, &roms(), &files(&["Game/Game.xci", "Game/Update/up.nsp", "Game/visit us.url", "Game/README.txt", "Game/cover.JPG", "Game/setup.exe", "Game/manual.pdf", "Game/Thumbs.db"]));
        assert_eq!(names(got), ["Game/visit us.url", "Game/README.txt", "Game/cover.JPG", "Game/setup.exe", "Game/Thumbs.db"]);
        // a Wii U game in its folders: its pictures and texts are its own
        assert!(clutter(Kind::Rom, &roms(), &files(&["Game/code/game.rpx", "Game/meta/icon.png", "Game/content/text.txt"])).is_empty());
    }

    #[test]
    fn a_pc_game_keeps_all_but_the_obvious() {
        let got = clutter(Kind::Fan, &roms(), &files(&["SRB2/srb2.exe", "SRB2/readme.txt", "SRB2/logo.png", "SRB2/More games.url", "__MACOSX/._x", "SRB2/.DS_Store", "SRB2/Play.lnk"]));
        assert_eq!(names(got), ["SRB2/More games.url", "__MACOSX/._x", "SRB2/.DS_Store", "SRB2/Play.lnk"]);
        assert!(clutter(Kind::Fan, &roms(), &files(&["x.url"])).is_empty(), "nothing else in it: that's what was meant");
    }

    #[test]
    fn names_without_tags() {
        for (a, b) in [
            ("Pikmin 4 (World) (En,Ja,Fr) (Rev 1)", "Pikmin 4"),
            ("Pikmin 4 [0100B7C00933A000][v393216]", "Pikmin 4"),
            ("Super_Mario_RPG", "Super Mario RPG"),
            ("Fire.Emblem.Engage", "Fire Emblem Engage"),
            ("Mario vs. Donkey Kong [NSP]", "Mario vs. Donkey Kong"),
            ("Dr. Mario", "Dr. Mario"),
            ("(no name)", "(no name)"),
        ] {
            assert_eq!(rom_name(a), b);
        }
        assert_eq!(without_copy_number("Sonic World (1)"), "Sonic World");
        assert_eq!(without_copy_number("Sonic (Demo)"), "Sonic (Demo)");
        assert_eq!(without_copy_number("Game (2024)"), "Game (2024)");
    }

    fn shelf() -> (Vec<String>, Vec<(String, String)>) {
        let f = ["Sonic The Hedgehog", "Sonic The Hedgehog/Infinity Engine", "Kirby", "Super Mario", "Crossover", "Fire Emblem"].map(String::from).to_vec();
        let g = [("Crossover/Mugen One", "Mugen One"), ("Crossover/Mugen Two", "Mugen Two"), ("Kirby/SRB2", "SRB2"), ("Sonic The Hedgehog/Sonic World", "Sonic World")].map(|(a, b)| (a.to_string(), b.to_string())).to_vec();
        (f, g)
    }

    #[test]
    fn a_game_finds_its_folder() {
        let (f, g) = shelf();
        let at = |n: &str| {
            let b = pick(Kind::Fan, "", n, &f, &g);
            (b.group, b.sure)
        };
        let yes = |s: &str| (s.to_string(), true);
        assert_eq!(at("Sonic Robo Blast 2"), yes("Sonic The Hedgehog"));
        assert_eq!(at("SonicBoll v0.6"), yes("Sonic The Hedgehog"));
        assert_eq!(at("New Super Mario Bros. X"), yes("Super Mario"));
        assert_eq!(at("Sonic Infinity Engine Demo"), yes("Sonic The Hedgehog/Infinity Engine"));
        assert_eq!(at("Fire Emblem Engage"), yes("Fire Emblem"));
        // its sisters are there, though the folder is called something else
        assert_eq!(at("Mugen Three"), yes("Crossover"));
        // both, or none: asked
        assert!(!at("Mario & Sonic at the Olympics").1);
        assert_eq!(at("Undertale Yellow"), (String::new(), false));
        let b = pick(Kind::Fan, "", "Undertale Yellow", &f, &g);
        assert_eq!(b.likely.len(), 5, "the folders to choose from: {b:?}");
        assert!(!b.likely.iter().any(|p| p.contains('/')));
    }

    #[test]
    fn an_emulator_game_goes_to_its_system() {
        let f = ["Switch", "Switch/Mario", "WIIU"].map(String::from).to_vec();
        let at = |sys: &str, n: &str| pick(Kind::Rom, sys, n, &f, &[]);
        assert_eq!((at("switch", "Super Mario RPG").group.as_str(), at("switch", "Super Mario RPG").sure), ("Switch/Mario", true));
        assert_eq!(at("switch", "Pikmin 4").group, "Switch");
        assert_eq!(at("wiiu", "Bayonetta").group, "WIIU");
        assert_eq!(at("ps2", "Okami").group, "ps2", "a system that has no folder yet");
        let none = at("", "Okami");
        assert!(!none.sure && none.group.is_empty() && none.likely == ["Switch", "WIIU"]);
    }
}
