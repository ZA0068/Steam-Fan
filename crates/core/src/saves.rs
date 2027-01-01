//! Save backups on the shelf. Nothing on the shelf is ever deleted by a backup.
//!
//! Fan and non-Steam games, in `saves/<fangames|nonsteam>/<game>/`:
//! * `game/`   files in the game folder that differ from the shelf original (saves, settings)
//! * `data/`   what a Linux game keeps outside its own folder (for the games `recomps` knows)
//! * `prefix/` the Windows user folder of the game's Proton prefix (AppData, Documents, Saved Games)
//!
//! Emulator games, in `saves/emulators/<system>/`:
//! * `<n>/`          the emulator's save folders from the settings, kept in sync both ways (the
//!   newest file wins)
//! * `games/<game>/` what's new or different in the game's own folder (some emulators save there).
//!   Until 28 December 2026 all games of a system shared one `game/`, so each got the others' files:
//!   that one stays where it is and isn't used any more (`PILE`).
//!
//! With Steam-Fan-Server the same layout lives in this PC's copy of the server's save
//! area (`Config::saves_root`): newer files come from the server first, and go back after.

use crate::config::{expand, Config};
use crate::shelf::{Game, Kind};
use crate::transfer;
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

/// Saves a Linux game keeps outside its own folder (`crate::recomps`).
const OUTSIDE: &str = "data";
/// What the games of an emulator's system shared before each had its own folder.
const PILE: &str = "game";
pub const MARKER: &str = ".steam-fan";
pub const OLD_MARKER: &str = ".nas-complete";
pub const PREFIX_FILE: &str = ".steam-fan-prefix";
pub const OLD_PREFIX_FILE: &str = ".nas-prefix";

fn our_files(rel: &Path) -> bool {
    let s = rel.to_string_lossy();
    [MARKER, OLD_MARKER, PREFIX_FILE, OLD_PREFIX_FILE, crate::mods::SEEN].contains(&s.as_ref()) || s.ends_with(".steam-fan-part")
}

fn temp_files(rel: &Path) -> bool {
    rel.components().any(|c| c.as_os_str().eq_ignore_ascii_case("Temp"))
}

/// A game itself, an update, DLC, or an archive: someone put it beside an emulator game. However
/// new it is here, it isn't a save.
fn game_file(rel: &Path) -> bool {
    #[rustfmt::skip]
    const TYPES: &[&str] = &[
        "nsp", "nsz", "xci", "xcz", "nca", "ncz", "nro",
        "iso", "gcm", "gcz", "ciso", "cso", "chd", "wbfs", "wad", "rvz", "wia", "wbf1", "dol",
        "wua", "wud", "wux", "rpx", "wuhb", "tmd", "tik", "app", "h3",
        "3ds", "3dsx", "cia", "cci", "cxi", "nds", "dsi", "srl",
        "gb", "gbc", "gba", "nes", "sfc", "smc", "n64", "z64", "v64",
        "pkg", "rap", "edat", "pbp", "cue", "mds", "mdf",
        "zip", "7z", "rar", "gz", "xz", "zst", "tar",
    ];
    let Some(e) = rel.extension().map(|e| e.to_string_lossy().to_lowercase()) else { return false };
    // (`.r00`: part of an old .rar)
    TYPES.contains(&e.as_str()) || (e.len() == 3 && e.starts_with('r') && e[1..].bytes().all(|b| b.is_ascii_digit()))
}

/// Bigger than any save an emulator writes beside a game.
const TOO_BIG: u64 = 64 << 20;

/// In a game's save area (`game/...`): sent by an earlier Steam-Fan, but nothing worth keeping. It
/// stays on the shelf, and doesn't travel any more.
pub fn not_a_save(g: &Game, rel: &str) -> bool {
    match g.kind {
        Kind::Recomp => rel.strip_prefix("game/").is_some_and(|r| crate::recomps::never_saves(Path::new(r))),
        // the area is the whole system's: the old pile, and what belongs to its other games
        Kind::Rom => {
            let mine = |r: &str| r.strip_prefix(&g.rel).is_some_and(|r| r.starts_with('/'));
            rel.starts_with(&format!("{PILE}/")) || rel.strip_prefix("games/").is_some_and(|r| !mine(r) || game_file(Path::new(r)))
        }
        _ => false,
    }
}

/// Where a game's changed files (from its own folder) are kept in the save area.
pub fn kept(cfg: &Config, g: &Game) -> PathBuf {
    let area = g.save_path(cfg);
    if g.kind == Kind::Rom { area.join("games").join(&g.rel) } else { area.join("game") }
}

/// What emulators call the saves they write beside a game.
pub(crate) fn named_like_a_save(rel: &Path) -> bool {
    const SAVES: &[&str] = &["sav", "srm", "dsv", "sra", "eep", "fla", "mcr", "mcd", "state", "ss0", "ss1", "ml1"];
    rel.extension().is_some_and(|e| SAVES.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// Which files of a game's folder on the shelf are its owner's own progress: a guest's PC doesn't
/// get those (`dirs`: where the game is on the shelf, when it can be looked at). Saves that came
/// with a fan game stay: nobody here made them, and some games don't start without.
pub fn owners(g: &Game, dirs: &[&Path]) -> impl Fn(&str) -> bool {
    let recomp = (g.kind == Kind::Recomp).then(|| crate::recomps::owners(dirs));
    let rom = g.kind == Kind::Rom;
    move |rel: &str| recomp.as_ref().is_some_and(|f| f(rel)) || (rom && !rel.contains('/') && named_like_a_save(Path::new(rel)))
}

/// A file that came out of the old pile, unchanged: some other game's, most likely.
fn from_the_pile(area: &Path, local: &Path, rel: &Path) -> bool {
    !named_like_a_save(rel) && transfer::same_file(&area.join(PILE).join(rel), &local.join(rel))
}

/// An emulator game's file that the shelf has too, just as big but with another date: one of the
/// game's own when it's older than this copy of the game (`came`). Someone put the game here by hand.
pub(crate) fn put_by_hand(g: &Game, rel: &Path, date: i64, came: i64) -> bool {
    g.kind == Kind::Rom && date < came && !named_like_a_save(rel)
}

/// The Proton prefix the game ran in last time, if any.
pub fn prefix_user_dir(local: &Path) -> Option<PathBuf> {
    let f = [PREFIX_FILE, OLD_PREFIX_FILE].iter().map(|f| local.join(f)).find(|p| p.exists())?;
    let pfx = std::fs::read_to_string(f).ok()?.trim().to_string();
    Some(Path::new(&pfx).join("pfx/drive_c/users/steamuser"))
}

/// The shelf original to compare against when looking for changed files.
fn original(cfg: &Config, g: &Game) -> PathBuf {
    let s = g.shelf_path(cfg);
    if s.is_file() { s.parent().unwrap().to_path_buf() } else { s }
}

pub fn backup(cfg: &Config, g: &Game) -> Result<()> {
    // (a guest's go nowhere: they're only put aside on this PC, so a game can be removed and an
    // earlier save can be gone back to)
    if !cfg.shelf_online() && !cfg.guest() {
        bail!("the shelf isn't reachable, so saves were not backed up");
    }
    let local = g.local_path(cfg);
    let saves = g.save_path(cfg);
    // the ones on the shelf are kept too, to go back to (a server does that itself)
    if g.kind != Kind::Steam && (cfg.guest() || !cfg.server_mode()) {
        crate::save_history::before_backup(&cfg.writable(), g);
    }
    match g.kind {
        Kind::Fan | Kind::NonSteam | Kind::Recomp => {
            // a mod that was removed from the shelf isn't something this PC's copy has new (when
            // that can't be told, the saves still get backed up)
            let _ = crate::mods::follow(cfg, g, false);
            let made = crate::recomps::not_saves(&local);
            let recomp = g.kind == Kind::Recomp;
            let skip = |rel: &Path| our_files(rel) || made(rel) || (recomp && crate::recomps::never_saves(rel));
            let changed = if cfg.server_mode() {
                crate::remote::changed_files(cfg, g, &local, &skip)?
            } else {
                transfer::changed_files(&local, &original(cfg, g), &skip)?
            };
            transfer::copy_listed(&local, &saves.join("game"), &changed)?;
            if let Some((dir, skip)) = crate::recomps::outside(cfg, g) {
                transfer::copy_newer(&dir, &saves.join(OUTSIDE), &skip)?;
            }
            if let Some(user) = prefix_user_dir(&local).filter(|p| p.is_dir()) {
                transfer::copy_newer(&user, &saves.join("prefix"), &temp_files)?;
            }
        }
        Kind::Rom => {
            // saves some emulators write beside the game file (mGBA, melonDS)
            if local.is_dir() {
                let big = |rel: &Path| !named_like_a_save(rel) && std::fs::metadata(local.join(rel)).is_ok_and(|m| m.is_file() && m.len() > TOO_BIG);
                let skip = |rel: &Path| our_files(rel) || game_file(rel) || big(rel) || from_the_pile(&saves, &local, rel);
                let changed = if cfg.server_mode() {
                    crate::remote::changed_files(cfg, g, &local, &skip)?
                } else {
                    let theirs = original(cfg, g);
                    let mut l = transfer::changed_files(&local, &theirs, &skip)?;
                    if let Some(came) = transfer::date(&local.join(MARKER)) {
                        let size = |p: PathBuf| std::fs::metadata(p).ok().map(|m| m.len());
                        l.retain(|rel| {
                            let here = local.join(rel);
                            let date = transfer::date(&here).unwrap_or(i64::MAX);
                            !(put_by_hand(g, rel, date, came) && size(theirs.join(rel)) == size(here))
                        });
                    }
                    l
                };
                transfer::copy_listed(&local, &kept(cfg, g), &changed)?;
            }
            if let Some(emu) = cfg.emulator(&g.system).filter(|e| e.uses.is_empty()) {
                for (i, d) in emu.save_dirs.iter().enumerate() {
                    transfer::copy_newer(&expand(d), &saves.join(i.to_string()), &|_| false)?;
                }
            }
        }
        Kind::Steam => {}
    }
    if cfg.server_mode() {
        crate::remote::push_saves(cfg, g)?;
    }
    Ok(())
}

/// With a server: bring its newer save files to this PC first.
fn pull(cfg: &Config, g: &Game) -> Result<()> {
    if cfg.server_mode() {
        crate::remote::pull_saves(cfg, g)?;
    }
    Ok(())
}

/// Put the game-folder saves back after a fresh download.
pub fn restore_game_folder(cfg: &Config, g: &Game) -> Result<u64> {
    pull(cfg, g)?;
    let src = kept(cfg, g);
    if !src.is_dir() {
        return Ok(0);
    }
    let skip = |rel: &Path| match g.kind {
        Kind::Recomp => crate::recomps::never_saves(rel),
        Kind::Rom => game_file(rel),
        _ => false,
    };
    let n = transfer::copy_tree(&src, &g.local_path(cfg), &skip, &transfer::Cancel::default(), &mut |_| {})?;
    Ok(n.total_files)
}

/// Where a file of the save area is in the game on this PC. None: the game isn't here (or never
/// ran here), so there's nothing to change.
fn in_the_game(cfg: &Config, g: &Game, rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    if !p.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return None;
    }
    let local = g.local_path(cfg);
    if g.kind == Kind::Rom {
        if let Ok(r) = p.strip_prefix(Path::new("games").join(&g.rel)) {
            return local.is_dir().then(|| local.join(r));
        }
        let (n, r) = rel.split_once('/')?;
        let dir = cfg.emulator(&g.system).filter(|e| e.uses.is_empty())?.save_dirs.get(n.parse::<usize>().ok()?)?;
        return Some(expand(dir)).filter(|d| d.is_dir()).map(|d| d.join(r));
    }
    let (top, r) = rel.split_once('/')?;
    match top {
        "game" => local.is_dir().then(|| local.join(r)),
        OUTSIDE => crate::recomps::outside(cfg, g).map(|(d, _)| d.join(r)),
        "prefix" => prefix_user_dir(&local).filter(|d| d.is_dir()).map(|d| d.join(r)),
        _ => None,
    }
}

/// After going back to an earlier save (`save_history`): the files that changed in the save area
/// go into the game on this PC, and those that came after that save go away.
pub(crate) fn put_back(cfg: &Config, g: &Game, put: &[String], gone: &[String]) -> Result<()> {
    let area = g.save_path(cfg);
    for rel in put {
        if let Some(to) = in_the_game(cfg, g, rel) {
            std::fs::create_dir_all(to.parent().unwrap())?;
            transfer::copy_one(&area.join(rel), &to)?;
        }
    }
    for rel in gone.iter().filter(|r| Path::new(r).components().all(|c| matches!(c, std::path::Component::Normal(_)))) {
        // (also from this PC's copy of the save area, or the next backup sends it again)
        for at in in_the_game(cfg, g, rel).into_iter().chain([area.join(rel)]) {
            let _ = std::fs::remove_file(at);
        }
    }
    Ok(())
}

/// Before a game starts that keeps its saves outside its own folder: newer ones from the shelf.
pub fn restore_outside(cfg: &Config, g: &Game) -> Result<u64> {
    let Some((dir, skip)) = crate::recomps::outside(cfg, g).filter(|_| cfg.shelf_online()) else { return Ok(0) };
    pull(cfg, g)?;
    transfer::copy_newer(&g.save_path(cfg).join(OUTSIDE), &dir, &skip)
}

/// Put the saves from the shelf into a Proton prefix.
pub fn restore_prefix(cfg: &Config, g: &Game, user_dir: &Path) -> Result<u64> {
    transfer::copy_newer(&g.save_path(cfg).join("prefix"), user_dir, &|_| false)
}

pub fn has_prefix_saves(cfg: &Config, g: &Game) -> bool {
    let _ = pull(cfg, g);
    g.save_path(cfg).join("prefix").is_dir()
}

/// Before an emulator starts: bring newer saves from the shelf.
pub fn restore_emulator(cfg: &Config, g: &Game) -> Result<u64> {
    let Some(emu) = cfg.emulator(&g.system) else { return Ok(0) };
    pull(cfg, g)?;
    let mut n = 0;
    for (i, d) in emu.save_dirs.iter().enumerate() {
        n += transfer::copy_newer(&g.save_path(cfg).join(i.to_string()), &expand(d), &|_| false)?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::Platform;
    use std::fs;
    use std::time::{Duration, UNIX_EPOCH};

    fn game(rel: &str) -> Game {
        Game {
            id: Game::make_id(Kind::Rom, "WIIU", rel),
            kind: Kind::Rom,
            rel: rel.into(),
            system: "WIIU".into(),
            name: rel.into(),
            version: String::new(),
            group: "WIIU".into(),
            program: "code/a.rpx".into(),
            platform: Platform::Linux,
            appid: 0,
            buildid: String::new(),
            installdir: String::new(),
            size: 0,
            built: 0, packed: false,
        }
    }

    fn put(p: &Path, text: &str, at: u64) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
        fs::File::options().write(true).open(p).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(at)).unwrap();
    }

    fn files(d: &Path) -> Vec<String> {
        let mut l: Vec<String> = walkdir::WalkDir::new(d)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| e.path().strip_prefix(d).unwrap().to_string_lossy().into_owned())
            .collect();
        l.sort();
        l
    }

    /// An update put beside a game after it was downloaded isn't a save, and the ones an earlier
    /// Steam-Fan took for saves don't come back.
    #[test]
    fn updates_beside_a_game_arent_saves() {
        let t = tempfile::tempdir().unwrap();
        let text = |d: &str| t.path().join(d).to_string_lossy().into_owned();
        let cfg = Config { shelf: text("shelf"), rom_local: text("pc"), ..Default::default() };
        fs::create_dir_all(t.path().join("shelf/fangames")).unwrap();
        let g = game("Three");
        put(&g.shelf_path(&cfg).join("Three.xci"), "game", 1_000);
        let pc = g.local_path(&cfg);
        put(&pc.join("Three.xci"), "game", 1_000);
        put(&pc.join(MARKER), "now", 10_000);
        for f in ["Three [v2].nsp", "DLC/pack.NSZ", "update/part.r01", "Three.sav", "notes.txt"] {
            put(&pc.join(f), "x", 20_000);
        }
        fs::File::create(pc.join("unknown.pak")).unwrap().set_len(TOO_BIG + 1).unwrap();
        fs::File::create(pc.join("big.sav")).unwrap().set_len(TOO_BIG + 1).unwrap();
        backup(&cfg, &g).unwrap();
        assert_eq!(files(&kept(&cfg, &g)), ["Three.sav", "big.sav", "notes.txt"]);

        // one sent before
        put(&kept(&cfg, &g).join("Three [v1].nsp"), "old", 20_000);
        assert!(not_a_save(&g, "games/Three/Three [v1].nsp") && !not_a_save(&g, "games/Three/Three.sav"));
        fs::remove_dir_all(&pc).unwrap();
        restore_game_folder(&cfg, &g).unwrap();
        assert_eq!(files(&pc), ["Three.sav", "big.sav", "notes.txt"]);
    }

    /// Two games of one system: what one keeps in its folder never gets into the other's.
    #[test]
    fn emulator_games_dont_get_each_others_files() {
        let t = tempfile::tempdir().unwrap();
        let text = |d: &str| t.path().join(d).to_string_lossy().into_owned();
        let cfg = Config { shelf: text("shelf"), rom_local: text("pc"), ..Default::default() };
        fs::create_dir_all(t.path().join("shelf/fangames")).unwrap();
        let (maker, toad) = (game("Maker"), game("Mario/Toad"));
        for g in [&maker, &toad] {
            put(&g.shelf_path(&cfg).join("meta/meta.xml"), &g.name, 9_000);
            put(&g.local_path(&cfg).join("meta/meta.xml"), &g.name, 9_000);
            put(&g.local_path(&cfg).join(MARKER), "now", 10_000);
        }
        // put on this PC by hand, with its real date
        put(&maker.local_path(&cfg).join("meta/meta.xml"), "Maker", 5_000);
        put(&maker.local_path(&cfg).join("maker.sav"), "level", 20_000);
        backup(&cfg, &maker).unwrap();
        assert_eq!(files(&kept(&cfg, &maker)), ["maker.sav"]);
        assert_eq!(restore_game_folder(&cfg, &toad).unwrap(), 0);

        // an earlier Steam-Fan had put the first one's files with both
        let pile = toad.save_path(&cfg).join(PILE);
        put(&pile.join("content/Sound.pack"), "big", 5_000);
        put(&pile.join("meta/meta.xml"), "Maker", 5_000);
        put(&toad.local_path(&cfg).join("content/Sound.pack"), "big", 5_000);
        put(&toad.local_path(&cfg).join("meta/meta.xml"), "Maker", 5_000);
        put(&toad.local_path(&cfg).join("content/cheat.txt"), "mine", 5_000);
        backup(&cfg, &toad).unwrap();
        assert_eq!(files(&kept(&cfg, &toad)), ["content/cheat.txt"]);
        // a new copy gets its own back, and nothing else
        fs::remove_dir_all(toad.local_path(&cfg)).unwrap();
        assert_eq!(restore_game_folder(&cfg, &toad).unwrap(), 1);
        assert_eq!(files(&toad.local_path(&cfg)), ["content/cheat.txt"]);

        // the save area is the whole system's: only a game's own part travels with it
        for (rel, not) in [
            ("game/meta/meta.xml", true),
            ("games/Maker/maker.sav", true),
            ("games/Mario/Toad 2/a.sav", true),
            ("games/Mario/Toad/content/cheat.txt", false),
            ("0/80000001/user.dat", false),
        ] {
            assert_eq!(not_a_save(&toad, rel), not, "{rel}");
        }
    }
}
