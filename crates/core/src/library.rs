//! The whole library: reading the shelf, installing on the box, keeping Steam in step.

use crate::config::Config;
use crate::artwork;
use crate::db::Db;
use crate::saves;
use crate::shelf::{self, Game, GroupScan, Kind, Platform};
use crate::steam::{self, Wanted};
use crate::transfer::{self, Cancel, Progress};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct RefreshReport {
    /// Top folders read again because they were new or changed.
    pub read: Vec<String>,
    pub errors: Vec<String>,
    /// False if a folder could not be read: then nothing is removed from Steam.
    pub complete: bool,
    pub games: usize,
}

/// Read the shelf. Folders unchanged since last time come from the database.
pub fn refresh(cfg: &Config, db: &mut Db, full: bool, mut on_read: impl FnMut(&str)) -> Result<RefreshReport> {
    if cfg.server_mode() {
        on_read("Steam-Fan-Server");
        return crate::remote::refresh(cfg, db);
    }
    let old = if full { HashMap::new() } else { db.groups()? };
    let shelf = cfg.shelf();
    let sources = shelf::sources(cfg).with_context(|| format!("cannot read the shelf at {}", shelf.display()))?;
    // changes made here while the shelf was away go first; any still waiting aren't undone
    if let Err(e) = crate::pending::flush(cfg, db) {
        eprintln!("changes kept on this PC weren't all sent: {e:#}");
    }
    let mut new: HashMap<String, GroupScan> = HashMap::new();
    let mut rep = RefreshReport { complete: true, ..Default::default() };
    for src in sources {
        let key = src.key();
        match old.get(&key) {
            Some(g) if g.unchanged(&shelf) => {
                new.insert(key, g.clone());
            }
            _ => {
                on_read(&key);
                let started = std::time::SystemTime::now();
                match shelf::read_source(cfg, &src) {
                    Ok(mut g) => {
                        g.distrust_fresh(started);
                        new.insert(key.clone(), g);
                        rep.read.push(key);
                    }
                    Err(e) => {
                        rep.complete = false;
                        rep.errors.push(format!("{key}: {e}"));
                        if let Some(g) = old.get(&key) {
                            new.insert(key, g.clone());
                        }
                    }
                }
            }
        }
    }
    rep.games = new.values().map(|g| g.games.len()).sum();
    db.save_groups(&new)?;
    Ok(rep)
}

/// The shelf group a game is read with (`fangames/Sonic`, `roms/gba`, `steam`).
fn group_key(g: &Game) -> String {
    match g.kind {
        Kind::Rom => format!("roms/{}", g.system),
        Kind::Steam => "steam".into(),
        _ => format!("{}/{}", g.kind.folder(), g.rel.split('/').next().unwrap_or_default()),
    }
}

/// Read the shelf again after changing it: the groups of `changed` are always read, since a
/// folder's time can look unchanged when the change happened in the same instant.
fn reread(cfg: &Config, db: &mut Db, changed: &[&Game]) -> Result<RefreshReport> {
    let mut cached = db.groups()?;
    let before = cached.len();
    for g in changed {
        cached.remove(&group_key(g));
    }
    if cached.len() != before {
        db.save_groups(&cached)?;
    }
    refresh(cfg, db, false, |_| {})
}

/// Read the shelf again after something landed at `path` on it (its group is always read).
pub fn refresh_after_adding(cfg: &Config, db: &mut Db, path: &Path) -> Result<RefreshReport> {
    let shelf = cfg.shelf();
    let key = path.strip_prefix(&shelf).ok().map(|r| {
        let parts: Vec<String> = r.components().take(2).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        if parts.first().map(String::as_str) == Some("steam") { "steam".to_string() } else { parts.join("/") }
    });
    let mut cached = db.groups()?;
    if let Some(k) = key {
        if cached.remove(&k).is_some() {
            db.save_groups(&cached)?;
        }
    }
    let rep = refresh(cfg, db, false, |_| {})?;
    if !cfg.server_mode() {
        // an earlier copy with this name may have had another program, or none: look again
        for g in db.games()?.iter().filter(|g| g.kind != Kind::Steam) {
            let p = g.shelf_path(cfg);
            if p.starts_with(path) && (g.program.is_empty() || !(p.is_file() || p.join(&g.program).exists())) {
                db.forget_program(&g.id)?;
            }
        }
    }
    Ok(rep)
}

// ---------------------------------------------------------------- soft placement

/// Where a game is placed softly, if it is.
pub fn placement(g: &Game) -> Option<crate::artwork::Place> {
    let p = crate::artwork::info(g).place;
    (!p.is_empty()).then_some(p)
}

/// The group a game is shown under (and Steam's collection): its soft group, else its own.
pub fn shown_group(g: &Game) -> String {
    match placement(g) {
        Some(p) if !p.shown_group().is_empty() => p.shown_group().to_string(),
        _ => g.group.clone(),
    }
}

/// The name a game is shown with, in Steam-Fan and Steam: the title it was given, else its
/// folder's name.
pub fn title_of(g: &Game) -> String {
    let t = crate::artwork::info(g).title;
    if t.trim().is_empty() { g.name.clone() } else { t.trim().to_string() }
}

/// Give a game a title of its own (shown in Steam-Fan and Steam; its folder keeps its name).
/// Its folder's name, or nothing: no title of its own any more. It takes the place of a name
/// it was placed softly under.
pub fn set_title(cfg: &Config, t: &Title, title: &str) -> Result<()> {
    if t.game.kind == Kind::Steam {
        bail!("Steam games are named by Steam");
    }
    let title = title.trim();
    let own = if title == t.game.name { "" } else { title };
    titles_kept(cfg, own)?;
    let mut info = crate::artwork::info(&t.game);
    if info.title == own && info.place.name.is_empty() {
        return Ok(());
    }
    info.title = own.to_string();
    info.place.name.clear();
    crate::artwork::save_info(cfg, &t.game, &info)
}

/// A server older than titles drops them: shown on this PC for a moment, then gone. Refused.
fn titles_kept(cfg: &Config, own: &str) -> Result<()> {
    if !own.is_empty() && cfg.server_mode() && !cfg.guest() && !crate::remote::server_can(cfg, "titles")? {
        bail!("Steam-Fan-Server is too old to keep a title that isn't the folder's name: update it first (Settings › Update server, or: steam-fan server update). Renaming the folder works now: give it the same name as the title");
    }
    Ok(())
}

/// Rename a game where it is: its versions' folders (`versions`: version id → new folder
/// name), its own folder, and its title. Nothing moves to another group. Returns its new id.
pub fn rename(cfg: &Config, db: &mut Db, t: &Title, title: &str, folder: &str, versions: &[(String, String)]) -> Result<String> {
    if t.game.kind == Kind::Steam {
        bail!("Steam games can't be renamed");
    }
    if cfg.guest() {
        // the folders are the shelf's: a guest gives it another name on its own PC
        set_title(cfg, t, title)?;
        return Ok(t.id());
    }
    let folder = folder.trim();
    if folder.is_empty() {
        bail!("give its folder a name");
    }
    // before anything moves: a title the server can't keep stops it all
    let stem = |s: &str| std::path::Path::new(s).file_stem().map_or(s.to_string(), |x| x.to_string_lossy().into_owned());
    titles_kept(cfg, if title.trim() == folder || title.trim() == stem(folder) { "" } else { title.trim() })?;
    // where it is: its group (an emulator game: its system, and the folder in it)
    let rel = t.game.title_rel();
    let (parent, current) = match rel.rsplit_once('/') {
        Some((p, c)) => (p.to_string(), c.to_string()),
        None => (String::new(), rel.clone()),
    };
    let group = match t.game.kind {
        Kind::Rom if parent.is_empty() => t.game.system.clone(),
        Kind::Rom => format!("{}/{parent}", t.game.system),
        _ => parent,
    };
    // the versions first, while their ids still hold
    for (vid, new) in versions {
        let new = new.trim();
        let Some(v) = t.versions.iter().find(|v| &v.id == vid) else { bail!("{vid} isn't a version of {}", t.game.name) };
        if new.is_empty() {
            bail!("give each version a name");
        }
        if new != v.version {
            relocate(cfg, db, v, v.kind, &group, &current, new)?;
        }
    }
    // a single program file keeps its file type: compare without it
    let same_folder = folder == current || (t.game.shelf_path(cfg).is_file() && stem(folder) == stem(&current));
    let id = if same_folder {
        t.id()
    } else {
        let fresh = titles(db.games()?).into_iter().find(|x| x.id() == t.id()).context("the game can't be found any more")?;
        relocate_title(cfg, db, &fresh, t.game.kind, &group, folder)?
    };
    let now = titles(db.games()?).into_iter().find(|x| x.id() == id || x.versions.iter().any(|v| v.id == id)).context("the renamed game can't be found")?;
    set_title(cfg, &now, title)?;
    Ok(now.id())
}

/// Place a game softly (nothing moves on the shelf), or take the placement away (`None`).
pub fn set_place(cfg: &Config, t: &Title, place: Option<crate::artwork::Place>) -> Result<()> {
    if t.game.kind == Kind::Steam {
        bail!("Steam games are placed by Steam");
    }
    let mut info = crate::artwork::info(&t.game);
    let mut p = place.unwrap_or_default();
    p.group = p.group.trim().trim_matches('/').to_string();
    p.name = p.name.trim().to_string();
    p.label = p.label.trim().to_string();
    if p.version_of == t.id() {
        bail!("a game can't be a version of itself");
    }
    if !p.version_of.is_empty() && !t.versions.is_empty() {
        bail!("{} has versions of its own: it can be placed in a group, not as a version", t.game.name);
    }
    info.place = p;
    crate::artwork::save_info(cfg, &t.game, &info)
}

/// Put `guest` into `host`'s version list without moving anything: both keep their folder, saves,
/// pictures and Steam entry. The way for recomps: many a project's own tools look for their folder
/// where it was.
pub fn list_as_version(cfg: &Config, all: &[Title], host: &Title, guest: &Title, label: &str) -> Result<()> {
    let name = |t: &Title| title_of(&t.game);
    if host.game.kind != guest.game.kind || !host.game.kind.is_program() {
        bail!("{} and {} are different kinds of games", name(host), name(guest));
    }
    if let Some(p) = placement(&host.game).filter(|p| !p.version_of.is_empty()) {
        bail!("{} is a version of another game itself ({})", name(host), p.version_of);
    }
    if let Some(x) = listed(all, &guest.id()).first() {
        bail!("{} has versions of its own ({})", name(guest), name(x));
    }
    let mut place = placement(&guest.game).unwrap_or_default();
    place.version_of = host.id();
    place.label = label.to_string();
    set_place(cfg, guest, Some(place))
}

/// The games in a game's version list that keep their own folders.
pub fn listed<'a>(all: &'a [Title], host: &str) -> Vec<&'a Title> {
    all.iter().filter(|t| placement(&t.game).is_some_and(|p| p.version_of == host)).collect()
}

/// What a game is called in the version list it's in.
pub fn listed_label(g: &Game) -> String {
    placement(g).map(|p| p.label).filter(|l| !l.is_empty()).unwrap_or_else(|| title_of(g))
}

/// Which game of a version list was played last, when it's one with a folder of its own: its tile
/// and its page come first then. `started`: what was played lately, the last first.
pub fn played_last<'a>(started: &[String], host: &str, listed: &'a [String]) -> Option<&'a String> {
    let of_host = |id: &str| id == host || id.strip_prefix(host).is_some_and(|r| r.starts_with('/'));
    let last = started.iter().find(|id| of_host(id) || listed.contains(id))?;
    listed.iter().find(|l| *l == last)
}

/// Make a soft placement real: the folder moves there. Returns the game's new id.
pub fn make_place_real(cfg: &Config, db: &mut Db, t: &Title) -> Result<String> {
    let p = placement(&t.game).context("it isn't placed anywhere softly")?;
    let kind = t.game.kind;
    let new_id = if !p.version_of.is_empty() {
        // into the other game's folder, as one of its versions (a single game becomes the first)
        let host = titles(db.games()?).into_iter().find(|x| x.id() == p.version_of).with_context(|| format!("{} isn't in the library", p.version_of))?;
        let label = if p.label.is_empty() { t.game.name.clone() } else { p.label.clone() };
        let numbered = label.trim().strip_prefix(['v', 'V']).map_or(false, |r| r.trim_start().starts_with(|c: char| c.is_ascii_digit()));
        let host_name = host.game.title_rel().rsplit('/').next().unwrap_or(&host.game.name).to_string();
        // make_versions takes the placement away
        return make_versions(cfg, db, &host, t, &host_name, if numbered { "V1" } else { "Original" }, &label);
    } else {
        let name = if p.name.is_empty() { t.game.title_rel().rsplit('/').next().unwrap_or(&t.game.name).to_string() } else { p.name.clone() };
        relocate_title(cfg, db, t, kind, &p.group, &name)?
    };
    // it's where it was shown now: no placement left
    if let Some(moved) = titles(db.games()?).into_iter().find(|x| x.id() == new_id || x.versions.iter().any(|v| v.id == new_id)) {
        let mut info = crate::artwork::info(&moved.game);
        if !info.place.is_empty() {
            info.place = Default::default();
            crate::artwork::save_info(cfg, &moved.game, &info)?;
        }
    }
    Ok(new_id)
}

pub fn matches(g: &Game, only: &[String]) -> bool {
    only.is_empty() || only.iter().any(|o| g.id.to_lowercase().contains(&o.to_lowercase()) || g.name.to_lowercase().contains(&o.to_lowercase()))
}

/// Find the program (or ROM file) of games that don't have one yet. Deep walk, once per game.
pub fn find_programs(cfg: &Config, db: &Db, games: &mut [Game], only: &[String], again: bool, mut on_game: impl FnMut(&Game)) -> Result<()> {
    if cfg.server_mode() {
        // the server found the programs; they came with the library
        return Ok(());
    }
    let known = db.programs()?;
    for g in games.iter_mut() {
        if g.kind == Kind::Steam || !matches(g, only) {
            continue;
        }
        if !again {
            if let Some((p, plat)) = known.get(&g.id) {
                g.program = p.clone();
                g.platform = *plat;
                // versions need their program's date to tell which is newest (one look each, once)
                if !g.version.is_empty() && g.built == 0 && !p.is_empty() {
                    g.built = program_date(cfg, g);
                    db.set_built(&g.id, g.built)?;
                }
                continue;
            }
        }
        on_game(g);
        let path = g.shelf_path(cfg);
        let found = match g.kind {
            Kind::Rom => cfg.emulator(&g.system).and_then(|e| shelf::pick_rom(&path, e)).map(|p| (p, Platform::Emulator)),
            _ => shelf::pick_program(&path, &g.name),
        };
        let (p, plat) = found.unwrap_or((String::new(), g.platform));
        db.set_program(&g.id, &p, plat)?;
        g.program = p;
        g.platform = plat;
        g.packed &= g.program.is_empty();
        if !g.program.is_empty() {
            g.built = program_date(cfg, g);
            db.set_built(&g.id, g.built)?;
        }
    }
    Ok(())
}

/// The program file's date (Unix seconds): when that version was built.
fn program_date(cfg: &Config, g: &Game) -> i64 {
    let p = g.shelf_path(cfg);
    let exe = if p.is_file() { p } else { p.join(&g.program) };
    shelf::mtime(&exe) / 1_000_000_000
}

// ---------------------------------------------------------------- titles: one entry per game

/// One entry in the library: a game, or one game kept in several versions
/// (`Sonic World/{Release 1 ... Release 10, DX 1.2.4}`), shown once with the version Play uses.
#[derive(Debug, Clone)]
pub struct Title {
    /// The version Play uses (or the game itself).
    pub game: Game,
    /// Every version, newest first. Empty: a game without versions.
    pub versions: Vec<Game>,
    /// The version was chosen by hand, not just the newest.
    pub pinned: bool,
    /// The newest version was marked by hand.
    pub newest_marked: bool,
}

impl Title {
    pub fn id(&self) -> String {
        self.game.title_id()
    }
}

/// Group games into library entries. Keeps the order of `games`.
pub fn titles(games: Vec<Game>) -> Vec<Title> {
    let mut out: Vec<Title> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    for g in games {
        if g.version.is_empty() {
            out.push(Title { game: g, versions: vec![], pinned: false, newest_marked: false });
            continue;
        }
        let key = g.title_id();
        match at.get(&key) {
            Some(&i) => out[i].versions.push(g),
            None => {
                at.insert(key, out.len());
                out.push(Title { game: g.clone(), versions: vec![g], pinned: false, newest_marked: false });
            }
        }
    }
    for t in out.iter_mut().filter(|t| !t.versions.is_empty()) {
        shelf::sort_versions(&mut t.versions);
        let info = crate::artwork::info(&t.versions[0]);
        // marked by hand as the newest: first, whatever the names and dates say
        if let Some(i) = t.versions.iter().position(|v| !info.newest_version.is_empty() && v.version == info.newest_version) {
            let v = t.versions.remove(i);
            t.versions.insert(0, v);
            t.newest_marked = true;
        }
        let pick = info.default_version;
        let chosen = t.versions.iter().find(|v| !pick.is_empty() && v.version == pick);
        t.pinned = chosen.is_some();
        t.game = chosen.unwrap_or(&t.versions[0]).clone();
    }
    out
}

/// The games played lately, newest first, each game once (a game kept in versions: the version
/// Play uses). What the tray menu offers.
pub fn recently_played(db: &Db, n: usize) -> Vec<Game> {
    let ids = db.recently_started(50);
    if ids.is_empty() {
        return vec![];
    }
    db.games().map(|games| recent(&games, &ids, n)).unwrap_or_default()
}

fn recent(games: &[Game], ids: &[String], n: usize) -> Vec<Game> {
    let mut out: Vec<Game> = Vec::new();
    for id in ids {
        let Some(tid) = resolve(games, id).map(|g| g.title_id()) else { continue }; // no longer in the library
        if out.iter().any(|g| g.title_id() == tid) {
            continue;
        }
        if let Some(g) = resolve(games, &tid) {
            out.push(g);
        }
        if out.len() == n {
            break;
        }
    }
    out
}

/// A game by id: a version's own id gives that version, an entry's id gives the version Play uses.
pub fn resolve(games: &[Game], id: &str) -> Option<Game> {
    if let Some(g) = games.iter().find(|g| g.id == id) {
        return Some(g.clone());
    }
    let mine: Vec<Game> = games.iter().filter(|g| !g.version.is_empty() && g.title_id() == id).cloned().collect();
    titles(mine).into_iter().next().map(|t| t.game)
}

/// Mark a version as the newest (its folder name; empty: work it out again).
/// Play uses the newest unless another version was chosen for it.
pub fn set_newest(cfg: &Config, t: &Title, version: &str) -> Result<()> {
    if t.versions.is_empty() {
        bail!("{} isn't kept in versions", t.game.name);
    }
    if !version.is_empty() && !t.versions.iter().any(|v| v.version == version) {
        bail!("{} has no version {version}", t.game.name);
    }
    let mut info = crate::artwork::info(&t.game);
    info.newest_version = version.to_string();
    crate::artwork::save_info(cfg, &t.game, &info)
}

/// Choose the version Play uses (its folder name; empty: always the newest).
/// It's kept with the game's info on the shelf, so every PC and the server agree.
pub fn set_version(cfg: &Config, t: &Title, version: &str) -> Result<()> {
    if t.versions.is_empty() {
        bail!("{} isn't kept in versions", t.game.name);
    }
    if !version.is_empty() && !t.versions.iter().any(|v| v.version == version) {
        bail!("{} has no version {version}", t.game.name);
    }
    let mut info = if cfg.guest() { crate::artwork::shelf_info(&t.game) } else { crate::artwork::info(&t.game) };
    info.default_version = version.to_string();
    if cfg.guest() {
        // only for this PC: `remote::refresh` keeps it, in its copy of what the shelf says
        let dir = crate::artwork::cache_dir(&t.game);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(VERSION_HERE), version)?;
        std::fs::write(dir.join("info.toml"), toml::to_string_pretty(&info)?)?;
        return Ok(());
    }
    crate::artwork::save_info(cfg, &t.game, &info)
}

const VERSION_HERE: &str = "version-here";

/// The version a guest chose for Play on this PC ("": the newest).
pub(crate) fn version_here(g: &Game) -> Option<String> {
    std::fs::read_to_string(crate::artwork::cache_dir(g).join(VERSION_HERE)).ok()
}

/// Where the saves are of a game that was just taken off this PC, for telling.
pub fn saves_are(cfg: &Config) -> &'static str {
    if cfg.guest() { "its saves stay on this PC" } else { "its saves are on the shelf" }
}

/// Is the game on this PC?
pub fn is_installed(cfg: &Config, g: &Game) -> bool {
    match g.kind {
        Kind::Steam => steam::installed(&cfg.steam_root(), g.appid).is_some(),
        _ => {
            let l = g.local_path(cfg);
            l.join(saves::MARKER).exists() || l.join(saves::OLD_MARKER).exists()
        }
    }
}

/// Path to this program, for Steam launch options.
pub fn self_exe() -> PathBuf {
    let installed = crate::config::home().join(".local/bin/steam-fan");
    if crate::platform::LINUX && installed.exists() {
        return installed;
    }
    // the window program (steam-fan-app) sits next to steam-fan, which is what Steam must run
    let me = std::env::current_exe().unwrap_or_else(|_| installed.clone());
    let beside = me.with_file_name(crate::platform::exe_name("steam-fan"));
    if beside.exists() { beside } else { me }
}

/// The Steam library entry for a game.
pub fn wanted(cfg: &Config, g: &Game, icon: Option<PathBuf>) -> Option<Wanted> {
    if g.kind == Kind::Steam || !crate::programs::plays(g) {
        return None;
    }
    let bin = self_exe();
    let local = g.local_path(cfg);
    let icon = icon.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    match g.kind {
        Kind::Rom => Some(Wanted {
            id: g.title_id(),
            name: title_of(g),
            exe: bin.to_string_lossy().into_owned(),
            start_dir: start_in(&bin, &local, crate::platform::LINUX),
            launch_options: steam::launch_options(&bin, &g.title_id(), false),
            tag: shown_group(g),
            icon,
            proton: false,
        }),
        // Windows and macOS: Steam runs Steam-Fan, which starts the program (on a Mac through Wine)
        _ if !crate::platform::LINUX => Some(Wanted {
            id: g.title_id(),
            name: title_of(g),
            exe: bin.to_string_lossy().into_owned(),
            start_dir: start_in(&bin, &local, false),
            launch_options: steam::launch_options(&bin, &g.title_id(), false),
            tag: shown_group(g),
            icon,
            proton: false,
        }),
        _ => {
            let exe = local.join(&g.program);
            // one Steam entry per game: switching versions keeps its playtime and artwork
            Some(Wanted {
                id: g.title_id(),
                name: title_of(g),
                exe: exe.to_string_lossy().into_owned(),
                start_dir: exe.parent().unwrap_or(&local).to_string_lossy().into_owned(),
                launch_options: steam::launch_options(&bin, &g.title_id(), true),
                tag: shown_group(g),
                icon,
                proton: g.platform == Platform::Windows,
            })
        }
    }
}

/// The folder Steam starts Steam-Fan in for a game. The game's own folder only comes with the
/// first Play (and can be a single file); Windows doesn't start a program in a folder that isn't
/// there, so nothing would happen. Steam-Fan's own folder always is, and Steam-Fan starts the game
/// in the game's. Steam on Linux takes another folder by itself: entries there stay as they are.
fn start_in(bin: &Path, local: &Path, linux: bool) -> String {
    let dir = if linux { local } else { bin.parent().unwrap_or(local) };
    dir.to_string_lossy().into_owned()
}

#[derive(Debug, Default)]
pub struct SyncOutcome {
    pub refresh: RefreshReport,
    pub steam: steam::SyncReport,
    pub not_playable: Vec<String>,
}

/// Read the shelf and update Steam's library. Steam must be closed (unless dry run).
pub fn sync_to_steam(
    cfg: &Config,
    db: &mut Db,
    only: &[String],
    again: bool,
    dry_run: bool,
    mut status: impl FnMut(&str),
) -> Result<SyncOutcome> {
    if !dry_run && steam::running() {
        bail!("Steam is running. Quit Steam (Steam > Exit) first, then try again.");
    }
    // one at a time: games added side by side each end with a sync, and Steam's shortcut
    // list is read, changed and written whole (a second one at once would undo the first)
    static SYNCING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = if dry_run { None } else { Some(SYNCING.lock().unwrap_or_else(|e| e.into_inner())) };
    // and one Steam-Fan program at a time: the window, `steam-fan steam` from Steam's menu
    // entry, install.sh's sync (each its own program; the lock goes when the file closes)
    let _across = if dry_run {
        None
    } else {
        let dir = crate::config::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("steam-sync.lock")).ok().filter(|f| f.lock().is_ok())
    };
    let refresh = refresh(cfg, db, again, |k| status(&format!("reading {k}")))?;
    let mut games = db.games()?;
    find_programs(cfg, db, &mut games, only, again, |g| status(&format!("looking for the program in {}", g.name)))?;
    let mut list = vec![];
    let mut not_playable = vec![];
    // a version's old Steam entry becomes the whole game's (keeps playtime and pictures)
    let mut renames = db.renames().unwrap_or_default();
    let all = titles(games.clone());
    for t in &all {
        for v in &t.versions {
            renames.entry(v.id.clone()).or_insert_with(|| t.id());
        }
    }
    let games: Vec<Game> = all.into_iter().map(|t| t.game).collect();
    for g in games.iter().filter(|g| g.kind != Kind::Steam && matches(g, only)) {
        let icon = if dry_run {
            None
        } else {
            if !crate::artwork::mirrored(g) {
                crate::artwork::mirror(cfg, g);
            }
            crate::artwork::local(g, crate::artwork::Art::Icon).or_else(|| crate::icons::icon_for(cfg, g))
        };
        match wanted(cfg, g, icon) {
            Some(w) => list.push(w),
            None => not_playable.push(g.id.clone()),
        }
    }
    let prune = only.is_empty() && refresh.complete && !list.is_empty();
    let report = steam::sync_shortcuts_renamed(cfg, &list, &renames, prune, dry_run)?;
    if !dry_run && !renames.is_empty() {
        let _ = db.clear_renames();
    }
    if !dry_run {
        art_into_steam(cfg, games.iter().filter(|g| matches(g, only)));
        for id in &report.added {
            db.log(id, "added to Steam");
        }
        for id in &report.removed {
            db.log(id, "removed from Steam (no longer on the shelf)");
        }
    }
    Ok(SyncOutcome { refresh, steam: report, not_playable })
}

/// A folder holding several games: show them as separate games (`separate`), or as one game
/// in versions. `g` is one of them. A marker file in the folder remembers the choice.
pub fn set_separate(cfg: &Config, db: &mut Db, g: &Game, separate: bool) -> Result<()> {
    if cfg.server_mode() {
        return crate::remote::set_separate(cfg, db, g, separate);
    }
    if !g.kind.is_program() {
        bail!("emulator and Steam games are not kept in versions");
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    if g.rel.split('/').count() < 3 {
        bail!("{} isn't inside another game's folder", g.name);
    }
    let folder = g.shelf_path(cfg).parent().context("no folder")?.to_path_buf();
    let (put, drop) = if separate { (shelf::COLLECTION_MARKER, shelf::VERSIONS_MARKER) } else { (shelf::VERSIONS_MARKER, shelf::COLLECTION_MARKER) };
    let _ = fs::remove_file(folder.join(drop));
    fs::write(folder.join(put), "")?;
    // each one's pictures go where they're read from now
    let names: Vec<String> = shelf::listing(&folder)?.into_iter().filter(|e| e.is_dir).map(|e| e.name).collect();
    let art = artwork::shelf_dir(cfg, g);
    let art = if g.version.is_empty() { art.parent().map(Path::to_path_buf).unwrap_or(art) } else { art };
    artwork::split_art(&art, &names, separate)?;
    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    db.log(&g.id, &if separate { format!("{name}: its folders are separate games") } else { format!("{name}: its folders are versions of one game") });
    reread(cfg, db, &[g])?;
    Ok(())
}

/// Move a file or folder (nothing to move: fine). Into a folder inside itself works too.
pub(crate) fn move_path(a: &Path, b: &Path) -> Result<()> {
    if !a.exists() {
        return Ok(());
    }
    let err = || format!("cannot move {} to {}", a.display(), b.display());
    if b.starts_with(a) {
        // into a folder inside itself (a game becoming one of its own versions): step aside first
        let tmp = a.with_file_name(format!("{}.steam-fan-moving", a.file_name().unwrap().to_string_lossy()));
        fs::rename(a, &tmp).with_context(err)?;
        fs::create_dir_all(b.parent().unwrap())?;
        fs::rename(&tmp, b).with_context(err)?;
    } else {
        fs::create_dir_all(b.parent().unwrap())?;
        fs::rename(a, b).with_context(err)?;
    }
    Ok(())
}

/// Move or rename a whole game with all its versions (its folder of versions).
/// Returns the game's new id.
pub fn relocate_title(cfg: &Config, db: &mut Db, t: &Title, kind: Kind, group: &str, name: &str) -> Result<String> {
    if cfg.server_mode() {
        return crate::remote::relocate(cfg, db, &t.game, kind, group, name, "", !t.versions.is_empty());
    }
    if t.versions.is_empty() {
        return relocate(cfg, db, &t.game, kind, group, name, "");
    }
    if kind == Kind::Rom || t.game.kind == Kind::Rom {
        bail!("emulator games aren't kept in versions");
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let clean = |s: &str| s.split('/').map(shelf::safe_name).filter(|p| !p.is_empty() && p != "." && p != "..").collect::<Vec<_>>().join("/");
    let (group, name) = (clean(group), clean(name).replace('/', "-"));
    if group.is_empty() || name.is_empty() {
        bail!("give the game a name and a group");
    }
    // the folder of versions, as if it were one game
    let mut old = t.game.clone();
    old.rel = t.game.title_rel();
    old.version.clear();
    old.id = Game::make_id(old.kind, "", &old.rel);
    let mut new = old.clone();
    new.kind = kind;
    new.rel = format!("{group}/{name}");
    new.name = name.clone();
    new.id = Game::make_id(kind, "", &new.rel);
    if new.id == old.id {
        return Ok(new.id);
    }
    if new.shelf_path(cfg).exists() {
        bail!("{} already exists on the shelf", new.shelf_path(cfg).display());
    }
    for v in &t.versions {
        let l = v.local_path(cfg);
        if l.exists() && crate::launch::game_running(&l) {
            bail!("{} seems to be running; close it first", v.full_name());
        }
    }
    crate::folders::ready(cfg, kind, &new.shelf_path(cfg).parent().unwrap().to_path_buf())?;
    move_path(&old.shelf_path(cfg), &new.shelf_path(cfg))?;
    if group.contains('/') {
        // inside a folder of games, a folder of versions says so
        fs::write(new.shelf_path(cfg).join(shelf::VERSIONS_MARKER), "")?;
    }
    move_path(&old.save_path(cfg), &new.save_path(cfg))?;
    crate::kept::carry(cfg, &old, &new)?;
    crate::save_history::carry(cfg, &old, &new)?;
    crate::programs::carry(cfg, &old, &new)?;
    move_path(&artwork::shelf_dir(cfg, &old), &artwork::shelf_dir(cfg, &new))?;
    let _ = move_path(&artwork::cache_dir(&old), &artwork::cache_dir(&new));
    let local_old = old.local_path(cfg);
    move_path(&local_old, &new.local_path(cfg))?;
    for p in [old.shelf_path(cfg).parent().map(Path::to_path_buf), local_old.parent().map(Path::to_path_buf)].into_iter().flatten() {
        let _ = fs::remove_dir(p);
    }
    for v in &t.versions {
        db.rename_game(&v.id, &Game::make_id(kind, "", &format!("{}/{}", new.rel, v.version)))?;
    }
    // Steam knows the game by this one
    db.rename_game(&old.id, &new.id)?;
    db.log(&new.id, &format!("moved from {} with its {} versions", old.id, t.versions.len()));
    reread(cfg, db, &[&old, &new])?;
    Ok(new.id)
}

/// Two games become one game in versions, in `host`'s place: `name` is the game's name. A host
/// that is a single game becomes its first version (`host_label`); a single `guest` becomes the
/// version `guest_label`, a guest in versions brings them along with their names. Saves, pictures
/// and the copies on this PC go with each version. The host's Steam entry stays (it's the
/// game's, play time and all); the guest's is removed the next time Steam's library is updated.
/// Returns the game's id.
pub fn make_versions(cfg: &Config, db: &mut Db, host: &Title, guest: &Title, name: &str, host_label: &str, guest_label: &str) -> Result<String> {
    if cfg.server_mode() && !crate::remote::server_can(cfg, "make-versions")? {
        bail!("Steam-Fan-Server on the NAS is older than this: press Update server (Settings > Steam-Fan-Server) first");
    }
    let kind = host.game.kind;
    if !kind.is_program() || !guest.game.kind.is_program() {
        bail!("emulator and Steam games are not kept in versions");
    }
    if host.id() == guest.id() {
        bail!("that's the same game");
    }
    let tid = host.game.title_rel();
    let Some((group, folder)) = tid.rsplit_once('/') else { bail!("{} isn't in a folder", host.game.name) };
    let (group, folder) = (group.to_string(), folder.to_string());
    let name = match shelf::safe_name(name.trim()).replace('/', "-") {
        n if n.is_empty() => folder.clone(),
        n => n,
    };
    let label = |l: &str| shelf::safe_name(l.trim()).replace('/', "-");
    if host.versions.is_empty() && label(host_label).is_empty() {
        bail!("give {} a version name", host.game.name);
    }
    if guest.versions.is_empty() && label(guest_label).is_empty() {
        bail!("give {} a version name", guest.game.name);
    }
    // shown softly as a version somewhere: not any more, it's a real one now
    let mut info = artwork::info(&guest.game);
    if info.place != artwork::Place::default() {
        info.place = artwork::Place::default();
        artwork::save_info(cfg, &guest.game, &info)?;
    }
    let host_old = host.id();
    let title = if host.versions.is_empty() {
        // a single game becomes the first version of itself
        relocate(cfg, db, &host.game, kind, &group, &name, &label(host_label))?;
        let title = Game::make_id(kind, "", &format!("{group}/{name}"));
        // Steam's entry is the game's, not its first version's
        db.point_rename(&host_old, &title)?;
        title
    } else if name != folder {
        relocate_title(cfg, db, host, kind, &group, &name)?
    } else {
        host_old.clone()
    };
    let moving: Vec<(Game, String)> = if guest.versions.is_empty() {
        vec![(guest.game.clone(), label(guest_label))]
    } else {
        guest.versions.iter().map(|v| (v.clone(), v.version.clone())).collect()
    };
    for (v, wanted) in moving {
        // a version name the game has already gets a number
        let taken: Vec<String> = titles(db.games()?).into_iter().find(|t| t.id() == title).map(|t| t.versions.iter().map(|x| x.version.to_lowercase()).collect()).unwrap_or_default();
        let mut l = wanted.clone();
        let mut n = 2;
        while taken.contains(&l.to_lowercase()) {
            l = format!("{wanted} ({n})");
            n += 1;
        }
        let now = resolve(&db.games()?, &v.id).unwrap_or(v);
        relocate(cfg, db, &now, kind, &group, &name, &l)?;
    }
    db.log(&title, &format!("{} joined as {}", guest.game.name, if guest.versions.is_empty() { "a version" } else { "versions" }));
    Ok(title)
}

/// Copy a game from the shelf to this PC and put its saves back.
pub fn install(cfg: &Config, db: &Db, g: &Game, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    install_game(cfg, db, g, cancel, cb)?;
    crate::extras::with_game(cfg, db, g, cancel, cb);
    Ok(())
}

fn install_game(cfg: &Config, db: &Db, g: &Game, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    if cfg.server_mode() && g.kind != Kind::Steam {
        return crate::remote::install(cfg, db, g, cancel, cb);
    }
    if g.kind == Kind::Steam {
        return crate::archive::restore(cfg, g.appid, None, cancel, cb);
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let src = g.shelf_path(cfg);
    if !src.exists() {
        bail!("{} is no longer on the shelf", g.name);
    }
    let dst = g.local_path(cfg);
    let need = transfer::dir_size(&src);
    if let Some(free) = transfer::free_space(&dst) {
        if need > free {
            bail!("not enough space: {} needs {}, {} free", g.name, transfer::human(need), transfer::human(free));
        }
    }
    std::fs::create_dir_all(&dst)?;
    db.log(&g.id, "download started");
    transfer::copy_tree(&src, &dst, &|r: &Path| r.to_string_lossy().ends_with(".steam-fan-part"), cancel, cb)?;
    // check what arrived against the checksums, when the game has them; copy bad files once more
    if let Some(m) = crate::integrity::read(&crate::integrity::manifest_path(cfg, g)) {
        let c = crate::integrity::check(&m, &dst, false, cancel, cb)?;
        if !c.ok() {
            let again: Vec<std::path::PathBuf> = c.missing.iter().chain(&c.damaged).map(Into::into).collect();
            let base = if src.is_file() { src.parent().unwrap().to_path_buf() } else { src.clone() };
            transfer::copy_listed(&base, &dst, &again)?;
            let c2 = crate::integrity::check(&m, &dst, false, cancel, cb)?;
            if !c2.ok() {
                db.log(&g.id, "copy doesn't match its checksums: the shelf copy may be damaged");
                bail!(
                    "{} files of {} don't match their checksums, also after copying them again. The shelf copy may be damaged: use Verify on the game's page.",
                    c2.missing.len() + c2.damaged.len(),
                    g.full_name()
                );
            }
        }
        db.log(&g.id, "copy checked against its checksums");
    }
    if g.kind != Kind::Steam {
        crate::mods::fresh_copy(cfg, g)?;
        let n = saves::restore_game_folder(cfg, g)?;
        if n > 0 {
            db.log(&g.id, &format!("{n} saved files restored"));
        }
    }
    std::fs::write(dst.join(saves::MARKER), crate::now_stamp())?;
    db.log(&g.id, "on this PC");
    Ok(())
}

/// Back up the saves, then delete the copy on this PC. The game stays on the shelf and in Steam.
pub fn remove(cfg: &Config, db: &Db, g: &Game) -> Result<()> {
    if g.kind == Kind::Steam {
        bail!("uninstall Steam games in Steam (the shelf copy stays)");
    }
    let local = g.local_path(cfg);
    if !local.exists() {
        return Ok(());
    }
    if crate::launch::game_running(&local) {
        bail!("{} seems to be running (or a program is open in its folder); close it first", g.name);
    }
    saves::backup(cfg, g).with_context(|| format!("{} was NOT removed", g.name))?;
    let id = crate::extras::title_id(cfg, g);
    std::fs::remove_dir_all(&local)?;
    crate::extras::forget(cfg, g, id);
    db.log(&g.id, &format!("removed from this PC ({})", saves_are(cfg)));
    Ok(())
}

/// Put a game folder from this PC onto the shelf (`fangames/<group>/<name>` and so on).
pub fn upload(cfg: &Config, db: &Db, folder: &Path, kind: Kind, group: &str, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<PathBuf> {
    if cfg.server_mode() {
        bail!("with Steam-Fan-Server, add games with Add game (the server stores them)");
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let name = folder.file_name().context("pick a folder")?;
    let base = match kind {
        Kind::Fan | Kind::NonSteam | Kind::Recomp => cfg.shelf().join(kind.folder()).join(group),
        Kind::Rom => shelf::rom_games_root(&cfg.shelf().join("roms").join(group), cfg.emulator(group)),
        Kind::Steam => bail!("Steam games are archived by the NAS"),
    };
    let dst = base.join(name);
    transfer::copy_tree(folder, &dst, &|_| false, cancel, cb)?;
    db.log(&Game::make_id(kind, group, &format!("{group}/{}", name.to_string_lossy())), "uploaded to the shelf");
    Ok(dst)
}

#[derive(Debug, Default, Clone)]
pub struct ArtReport {
    /// Games whose pictures were copied to this PC.
    pub copied: usize,
    pub fetched: usize,
    pub not_found: usize,
    /// Pictures that were new in Steam's artwork folder.
    pub in_steam: usize,
    pub errors: Vec<String>,
}

/// Put the pictures on this PC into Steam's artwork folder, each game's under its entry in
/// Steam's library (one for all its versions). Steam reads them when it starts. Returns how
/// many were new there.
fn art_into_steam<'a>(cfg: &Config, games: impl IntoIterator<Item = &'a Game>) -> usize {
    let ids = steam::shortcut_ids(cfg);
    let appid = |g: &Game| if g.kind == Kind::Steam { Some(g.appid) } else { ids.get(&g.title_id()).copied() };
    games.into_iter().filter_map(|g| crate::artwork::apply_to_steam(cfg, g, appid(g)?).ok()).sum()
}

/// "Artwork" and `steam-fan art`: every game's artwork, up to and including Steam's folder. With
/// a server, it's first asked which pictures it has by now (some may come from another PC).
pub fn update_art(cfg: &Config, db: &mut Db, again: bool, mut status: impl FnMut(&str)) -> Result<ArtReport> {
    if cfg.server_mode() {
        if let Err(e) = refresh(cfg, db, false, |k| status(&format!("reading {k}"))) {
            // the server is away: what's on this PC already can still go into Steam
            let games: Vec<Game> = titles(db.games()?).into_iter().map(|t| t.game).collect();
            return Ok(ArtReport { in_steam: art_into_steam(cfg, &games), errors: vec![format!("{e:#}")], ..Default::default() });
        }
    }
    let games = db.games()?;
    Ok(refresh_art(cfg, db, &games, true, again, status))
}

/// Bring artwork up to date: copy pictures from the shelf (or the server) to this PC, fetch
/// missing ones from SteamGridDB (each game is looked up once; `again` looks up
/// again), and copy them into Steam's artwork folder.
pub fn refresh_art(cfg: &Config, db: &Db, games: &[Game], fetch: bool, again: bool, mut status: impl FnMut(&str)) -> ArtReport {
    use crate::artwork;
    if cfg.server_mode() {
        let mut rep = ArtReport::default();
        status("artwork from the server");
        let ts = titles(games.to_vec());
        let got = crate::remote::fetch_all(cfg, &ts, &mut status);
        let games: Vec<Game> = ts.into_iter().map(|t| t.game).collect();
        let mut in_step = vec![];
        for (g, got) in games.iter().zip(got) {
            match got {
                Ok(new) => {
                    rep.copied += new as usize;
                    in_step.push(g);
                }
                Err(e) => rep.errors.push(format!("{}: {e:#}", g.name)),
            }
        }
        // the server looks pictures up only when it has a SteamGridDB key itself; what's
        // missing then is found with this PC's, and goes to the server for every PC
        // (a guest's stay on its own)
        if fetch && !artwork::sgdb_key().is_empty() && crate::remote::active(cfg).is_some() {
            look_up_art(cfg, db, in_step, again, &mut rep, &mut status);
        }
        rep.in_steam = art_into_steam(cfg, &games);
        return rep;
    }
    let mut rep = ArtReport::default();
    let online = cfg.shelf_online();
    // pictures belong to the game, not to each of its versions
    let ts = titles(games.to_vec());
    if online {
        for t in ts.iter().filter(|t| !t.versions.is_empty()) {
            crate::artwork::adopt_version_art(cfg, &t.game, &t.versions);
            // each version's own pictures and info
            for v in &t.versions {
                if crate::own::mirror(cfg, v) {
                    rep.copied += 1;
                }
            }
        }
    }
    let games: Vec<Game> = ts.into_iter().map(|t| t.game).collect();
    let games = &games[..];
    let can_fetch = fetch && online && !artwork::sgdb_key().is_empty();
    // copying from the shelf waits on the network, not the CPU: do 8 games at a time
    if online {
        status("copying artwork from the shelf");
        let copied = std::sync::atomic::AtomicUsize::new(0);
        let chunk = games.len().div_ceil(8).max(1);
        std::thread::scope(|sc| {
            for part in games.chunks(chunk) {
                let copied = &copied;
                sc.spawn(move || {
                    for g in part {
                        if artwork::mirror(cfg, g) {
                            copied.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                });
            }
        });
        rep.copied = copied.into_inner();
    }
    if can_fetch {
        look_up_art(cfg, db, games, again, &mut rep, &mut status);
    }
    rep.in_steam = art_into_steam(cfg, games);
    rep
}

/// Look the games without a cover up on SteamGridDB, with this program's key, and keep what's
/// found on the shelf (each game once; `again`: also those looked up before).
fn look_up_art<'a>(cfg: &Config, db: &Db, games: impl IntoIterator<Item = &'a Game>, again: bool, rep: &mut ArtReport, status: &mut dyn FnMut(&str)) {
    use crate::artwork::{self, Art};
    for g in games {
        // (a change made here that waits to be sent may be that its cover was taken away)
        let id = g.title_id();
        if g.kind == Kind::Steam || crate::pending::waiting(&id) {
            continue;
        }
        let missing = artwork::local(g, Art::Cover).is_none() && (again || db.art_lookup(&id).is_none());
        if !missing && !db.art_unfinished(&id) {
            continue;
        }
        status(&format!("looking up {} on SteamGridDB", g.name));
        // (again: by its name again; what was found long ago may be another game, from when
        // the first result was taken whatever its name)
        match artwork::auto_fill(cfg, g) {
            Ok(done) => {
                let _ = if done.unfinished { db.set_art_unfinished(&id, done.sgdb) } else { db.set_art_lookup(&id, done.sgdb) };
                if done.unfinished {
                    rep.errors.push(format!("{}: not every picture got here; Artwork tries the rest again", g.name));
                }
                if done.added.is_empty() {
                    rep.not_found += !done.unfinished as usize;
                } else {
                    rep.fetched += 1;
                    db.log(&g.id, &format!("artwork from SteamGridDB: {}", done.added.iter().map(|a| a.name()).collect::<Vec<_>>().join(", ")));
                }
            }
            Err(e) => {
                let msg = format!("{e:#}");
                // a bad key or no connection: stop asking for every game
                let gone = msg.contains("cannot reach");
                let fatal = gone || msg.contains("API key");
                if gone {
                    // (its cover may have got here already)
                    let _ = db.set_art_unfinished(&id, None);
                }
                rep.errors.push(format!("{}: {msg}", g.name));
                if fatal {
                    break;
                }
            }
        }
    }
}


/// Move or rename a game on the shelf: its folder, its saves, its artwork, the copy
/// on this PC, and its history all follow. Its Steam entry is kept (with its play
/// time and artwork) and updated the next time Steam's library is updated.
/// `group` may be "Group/Subgroup". A `version` keeps the game as one of several
/// versions side by side (`<group>/<name>/<version>`). Returns the game's new id.
pub fn relocate(cfg: &Config, db: &mut Db, g: &Game, kind: Kind, group: &str, name: &str, version: &str) -> Result<String> {
    if cfg.server_mode() {
        return crate::remote::relocate(cfg, db, g, kind, group, name, version, false);
    }
    use crate::artwork;
    use std::fs;
    if g.kind == Kind::Steam || kind == Kind::Steam {
        bail!("Steam games can't be moved");
    }
    if (g.kind == Kind::Rom) != (kind == Kind::Rom) {
        bail!("an emulator game can only move to another emulator system, and other games can't become emulator games");
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let clean = |s: &str| s.split('/').map(shelf::safe_name).filter(|p| !p.is_empty() && p != "." && p != "..").collect::<Vec<_>>().join("/");
    let (group, mut name) = (clean(group), clean(name).replace('/', "-"));
    if group.is_empty() || name.is_empty() {
        bail!("give the game a name and a group");
    }
    let old_shelf = g.shelf_path(cfg);
    // a single program file keeps its file type
    if old_shelf.is_file() {
        if let Some(ext) = old_shelf.extension() {
            let ext = format!(".{}", ext.to_string_lossy());
            if !name.to_lowercase().ends_with(&ext.to_lowercase()) {
                name.push_str(&ext);
            }
        }
    }
    let version = clean(version).replace('/', "-");
    let (rel, system) = match kind {
        // the system, and maybe a folder in it: SWITCH/Mario
        Kind::Rom => match group.split_once('/') {
            Some((system, sub)) => (format!("{sub}/{name}"), system.to_string()),
            None => (name.clone(), group.clone()),
        },
        _ if !version.is_empty() => (format!("{group}/{name}/{version}"), String::new()),
        _ => (format!("{group}/{name}"), String::new()),
    };
    let mut ng = g.clone();
    ng.kind = kind;
    ng.rel = rel.clone();
    ng.system = system.clone();
    ng.version = if kind == Kind::Rom { String::new() } else { version.clone() };
    ng.id = Game::make_id(kind, &system, &rel);
    if ng.id == g.id {
        return Ok(ng.id);
    }
    let new_shelf = ng.shelf_path(cfg);
    if new_shelf.exists() {
        bail!("{} already exists on the shelf", new_shelf.display());
    }
    let local_old = g.local_path(cfg);
    if local_old.exists() && crate::launch::game_running(&local_old) {
        bail!("{} seems to be running (or a program is open in its folder); close it first", g.name);
    }

    let mv = move_path;
    if !ng.version.is_empty() {
        crate::import::check_version_parent(&new_shelf.parent().unwrap(), Some(&old_shelf))?;
    }
    // where its pictures go: a version of a game that's already there gets them as its own
    let title_there = !ng.version.is_empty()
        && new_shelf.parent().map_or(false, |p| p.exists() && p != old_shelf.as_path() && !old_shelf.starts_with(p));
    let last = !g.version.is_empty()
        && old_shelf.parent().map_or(true, |p| shelf::listing(p).map_or(true, |l| l.iter().filter(|e| e.is_dir && e.name != g.version).count() == 0));
    match (kind, group.split_once('/')) {
        (Kind::Rom, Some((system, sub))) => crate::folders::ready_rom(cfg, system, sub)?,
        (Kind::Rom, None) => {}
        _ => crate::folders::ready(cfg, kind, &cfg.shelf().join(kind.folder()).join(&group))?,
    }
    mv(&old_shelf, &new_shelf)?;
    if !ng.version.is_empty() {
        let _ = fs::write(new_shelf.parent().unwrap().join(crate::shelf::VERSIONS_MARKER), "");
    }
    // emulator saves belong to the whole system, so they stay where they are; what it kept in its
    // own folder is the game's
    if kind == Kind::Rom {
        mv(&saves::kept(cfg, g), &saves::kept(cfg, &ng))?;
    } else {
        mv(&g.save_path(cfg), &ng.save_path(cfg))?;
    }
    crate::kept::carry(cfg, g, &ng)?;
    crate::save_history::carry(cfg, g, &ng)?;
    crate::programs::carry(cfg, g, &ng)?;
    artwork::carry(cfg, g, &ng, title_there, last)?;
    if local_old.exists() {
        mv(&local_old, &ng.local_path(cfg))?;
    }
    // leave no empty group folders behind
    for p in [old_shelf.parent(), local_old.parent()].into_iter().flatten() {
        // a versions folder whose last version moved out: only the marker is left
        if fs::read_dir(p).map(|d| d.flatten().all(|e| e.file_name() == crate::shelf::VERSIONS_MARKER)).unwrap_or(false) {
            let _ = fs::remove_file(p.join(crate::shelf::VERSIONS_MARKER));
        }
        let _ = fs::remove_dir(p);
    }
    db.rename_game(&g.id, &ng.id)?;
    db.log(&ng.id, &format!("moved from {}", g.id));
    reread(cfg, db, &[g, &ng])?;
    Ok(ng.id)
}

/// Download a game again from its link and put it on the shelf.
/// * `as_version` given: the download is added beside it as another version.
/// * otherwise it replaces the shelf copy (the old one is kept until the new one is in place);
///   the copy on this PC is removed after its saves are backed up, so the next Play gets the new files.
/// Returns where it went.
pub fn redownload(
    cfg: &Config,
    db: &mut Db,
    g: &Game,
    as_version: Option<&str>,
    // a file you downloaded yourself (when the link needs a browser): used instead of the link
    file: Option<&Path>,
    cancel: &Cancel,
    status: &mut dyn FnMut(&str),
    cb: &mut dyn FnMut(&Progress),
) -> Result<PathBuf> {
    if cfg.server_mode() {
        return crate::remote::redownload(cfg, db, g, as_version, file, cancel, status, cb);
    }
    use crate::{artwork, import, integrity, recomp_update, source};
    use std::fs;
    if g.kind == Kind::Steam {
        bail!("Steam games are updated by Steam and the NAS");
    }
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let mut info = artwork::info(g);
    let url = info.download.trim().to_string();
    let from_link = file.is_none();
    let file = match file {
        Some(f) => {
            if !f.exists() {
                bail!("{} doesn't exist", f.display());
            }
            f.to_path_buf()
        }
        None => {
            if url.is_empty() {
                bail!("no download link: add it under About > Edit, or use a file you downloaded");
            }
            status("downloading");
            source::fetch_game(&url, g, cancel, cb)?
        }
    };
    let result = (|| -> Result<PathBuf> {
        if let Some(v) = as_version.filter(|v| !v.trim().is_empty()) {
            let group = match g.kind {
                Kind::Rom => g.system.clone(),
                _ => {
                    // the group is the path without the name (and version)
                    let parts: Vec<&str> = g.rel.split('/').collect();
                    let keep = parts.len().saturating_sub(if g.version.is_empty() { 1 } else { 2 });
                    parts[..keep].join("/")
                }
            };
            let (dst, m) = import::place(cfg, &file, g.kind, &group, &g.name, v, "", cancel, status, cb)?;
            reread(cfg, db, &[g])?;
            if let Some(ng) = db.games()?.into_iter().find(|x| x.shelf_path(cfg) == dst) {
                let _ = integrity::write(&integrity::manifest_path(cfg, &ng), &m);
                let mut ni = info.clone();
                if from_link {
                    source::save_stamp(cfg, &ng, &mut ni);
                }
                db.log(&ng.id, if from_link { "downloaded from its link" } else { "added from a downloaded file" });
            }
            return Ok(dst);
        }
        let shelf = g.shelf_path(cfg);
        if shelf.is_file() {
            bail!("this game is a single program file; download it by hand and replace it");
        }
        // a recomp: what it built, saves and mods stay (`recomp_update`)
        let update = g.kind == Kind::Recomp;
        let mut before = None;
        if is_installed(cfg, g) {
            if update {
                if crate::launch::game_running(&g.local_path(cfg)) {
                    bail!("{} is running: close it first", g.name);
                }
                before = Some(recomp_update::list(&shelf)?);
            } else {
                status("backing up saves");
                remove(cfg, db, g)?;
            }
        }
        let aside = shelf.with_file_name(format!("{}.steam-fan-old", shelf.file_name().unwrap().to_string_lossy()));
        if update {
            recomp_update::heal(&shelf, &aside)?;
        }
        let _ = fs::remove_dir_all(&aside);
        fs::rename(&shelf, &aside).context("cannot move the old copy aside")?;
        let placed = import::place_at(cfg, &file, &shelf, g.kind, cancel, status, cb).and_then(|mut m| {
            if update {
                recomp_update::fits(g, &aside, &shelf)?;
            }
            let mods = crate::mods::carry_over(cfg, g, &aside, &mut m).context("its mods couldn't be put into the new copy")?;
            // (the last step: after it nothing puts the old copy back)
            if update {
                let had = integrity::read(&integrity::manifest_path(cfg, g));
                recomp_update::keep(&aside, &shelf, &g.program, &mut m, had.as_ref()).context("what was set up couldn't be put into the new copy")?;
            }
            Ok((m, mods))
        });
        match placed {
            Ok((m, mods)) => {
                let _ = fs::remove_dir_all(&aside);
                if mods > 0 {
                    db.log(&g.id, &format!("its mods came along ({mods} files)"));
                }
                integrity::write(&integrity::manifest_path(cfg, g), &m)?;
                if from_link {
                    source::save_stamp(cfg, g, &mut info);
                }
                db.log(&g.id, if from_link { "downloaded again from its link; the shelf copy was replaced" } else { "the shelf copy was replaced from a downloaded file" });
                // the program may have a new name
                let _ = db.set_program(&g.id, "", g.platform);
                let mut v = vec![g.clone()];
                find_programs(cfg, db, &mut v, &[], true, |_| {})?;
                reread(cfg, db, &[g])?;
                if let Some(before) = before {
                    status("updating the copy on this PC");
                    let here = g.local_path(cfg);
                    let p = recomp_update::plan(&here, &before, &recomp_update::list(&shelf)?)?;
                    let waiting = recomp_update::waiting(&here)?;
                    let files: Vec<PathBuf> = p.get.iter().map(|f| PathBuf::from(&f.path)).collect();
                    transfer::copy_listed(&shelf, &waiting, &files)?;
                    recomp_update::finish(&here, &waiting, &p)?;
                }
                Ok(shelf)
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&shelf);
                let _ = fs::rename(&aside, &shelf);
                Err(e.context("the old copy was put back"))
            }
        }
    })();
    if from_link {
        source::downloads_dir_clean();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Mario Kart Wii and its Retro Rewind: one version list, and no folder moves.
    #[test]
    fn a_recomp_in_anothers_version_list_keeps_its_folder() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let shelf = t.path().join("shelf");
        for (at, name) in [("recomps/Mario/Kart", "kart"), ("recomps/Mario/Kart Rewind", "rewind"), ("recomps/Mario/Maker", "maker"), ("fangames/Sonic/Dash", "dash")] {
            fs::create_dir_all(shelf.join(at)).unwrap();
            fs::write(shelf.join(at).join(format!("{name}.exe")), "MZ").unwrap();
        }
        let cfg = Config { shelf: shelf.display().to_string(), recomp_local: t.path().join("rec").display().to_string(), ..Default::default() };
        let mut db = Db::open(&t.path().join("x.db")).unwrap();
        refresh(&cfg, &mut db, true, |_| {}).unwrap();
        let all = |db: &Db| titles(db.games().unwrap());
        let get = |db: &Db, id: &str| all(db).into_iter().find(|t| t.id() == id).unwrap();
        let (kart, rewind, maker) = ("recomp:Mario/Kart", "recomp:Mario/Kart Rewind", "recomp:Mario/Maker");
        let put = |db: &Db, host: &str, guest: &str, label: &str| list_as_version(&cfg, &all(db), &get(db, host), &get(db, guest), label);

        put(&db, kart, rewind, "Rewind").unwrap();
        let (now, in_list) = (all(&db), |now: &[Title], id: &str| listed(now, id).iter().map(|t| t.id()).collect::<Vec<_>>());
        assert_eq!(in_list(&now, kart), [rewind]);
        assert_eq!(listed_label(&get(&db, rewind).game), "Rewind");
        assert!(shelf.join("recomps/Mario/Kart Rewind/rewind.exe").is_file() && shelf.join("recomps/Mario/Kart/kart.exe").is_file(), "nothing moved");
        refresh(&cfg, &mut db, true, |_| {}).unwrap();
        assert_eq!(in_list(&all(&db), kart), [rewind], "still so when the shelf is read again");

        // one list only, of games of one kind
        assert!(put(&db, rewind, maker, "x").unwrap_err().to_string().contains("is a version of another game itself"));
        assert!(put(&db, maker, kart, "x").unwrap_err().to_string().contains("has versions of its own"));
        assert!(put(&db, kart, kart, "x").is_err());
        assert!(put(&db, kart, "fan:Sonic/Dash", "x").unwrap_err().to_string().contains("different kinds"));

        set_place(&cfg, &get(&db, rewind), None).unwrap();
        assert!(in_list(&all(&db), kart).is_empty(), "out of the list again");
    }

    #[test]
    fn the_version_played_last_comes_first() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let list = s(&["recomp:M/Kart Rewind"]);
        let last = |started: &[&str]| played_last(&s(started), "recomp:M/Kart", &list).cloned();
        assert_eq!(last(&["fan:x", "recomp:M/Kart Rewind", "recomp:M/Kart"]).as_deref(), Some("recomp:M/Kart Rewind"));
        assert_eq!(last(&["recomp:M/Kart", "recomp:M/Kart Rewind"]), None, "the game itself");
        assert_eq!(last(&["recomp:M/Kart/V2", "recomp:M/Kart Rewind"]), None, "one of its real versions");
        assert_eq!(last(&["recomp:M/Kart 8", "recomp:M/Kart Rewind"]).as_deref(), Some("recomp:M/Kart Rewind"), "another game with a name like it");
        assert_eq!(last(&[]), None);
    }

    #[test]
    fn played_lately_each_game_once_newest_first() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let game = |rel: &str, version: &str, name: &str| Game {
            id: Game::make_id(Kind::Fan, "", rel),
            kind: Kind::Fan,
            rel: rel.into(),
            system: String::new(),
            name: name.into(),
            version: version.into(),
            group: "Sonic".into(),
            program: "game.exe".into(),
            platform: Platform::Windows,
            appid: 0,
            buildid: String::new(),
            installdir: String::new(),
            size: 0,
            built: 0, packed: false,
        };
        let games = vec![
            game("Sonic/Arcadia Coast", "", "Arcadia Coast"),
            game("Sonic/Sonic Boll/0.1", "0.1", "Sonic Boll"),
            game("Sonic/Sonic Boll/0.2", "0.2", "Sonic Boll"),
            game("Sonic/Poker Boll", "", "Poker Boll"),
        ];
        let db = Db::in_memory().unwrap();
        for id in ["fan:Sonic/Poker Boll", "fan:Sonic/Sonic Boll/0.1", "fan:Gone/Deleted", "fan:Sonic/Arcadia Coast", "fan:Sonic/Sonic Boll/0.2"] {
            db.log(id, "started");
            db.log(id, "exited (0)");
        }
        let ids = db.recently_started(50);
        assert_eq!(ids[0], "fan:Sonic/Sonic Boll/0.2", "newest first, only starts");
        assert_eq!(ids.len(), 5);
        let got: Vec<String> = recent(&games, &ids, 5).iter().map(|g| g.name.clone()).collect();
        assert_eq!(got, ["Sonic Boll", "Arcadia Coast", "Poker Boll"], "both versions are one game; a deleted game is left out");
        let first = &recent(&games, &ids, 5)[0];
        assert!(!first.version.is_empty(), "a game kept in versions plays the version Play uses");
        assert_eq!(recent(&games, &ids, 2).len(), 2);
        std::env::remove_var("XDG_DATA_HOME");
    }

    #[test]
    fn move_keeps_saves_art_and_steam_entry() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        std::env::set_var("XDG_DATA_HOME", r.join("data"));
        let s = |p: &str| r.join(p).to_string_lossy().into_owned();
        fs::create_dir_all(r.join("shelf/fangames/Mario/SM63")).unwrap();
        fs::write(r.join("shelf/fangames/Mario/SM63/sm63.exe"), b"MZ").unwrap();
        fs::create_dir_all(r.join("shelf/saves/fangames/Mario/SM63/game")).unwrap();
        fs::write(r.join("shelf/saves/fangames/Mario/SM63/game/save.dat"), b"1").unwrap();
        fs::create_dir_all(r.join("steam/userdata/7/config")).unwrap();
        let cfg = Config {
            shelf: s("shelf"),
            fan_local: s("pc/NonSteam"),
            steam_root: s("steam"),
            ..Default::default()
        };
        let mut db = Db::in_memory().unwrap();
        let out = sync_to_steam(&cfg, &mut db, &[], false, false, |_| {}).unwrap();
        assert_eq!(out.steam.added, ["fan:Mario/SM63"]);
        let before = steam::shortcut_ids(&cfg)["fan:Mario/SM63"];
        let g = db.games().unwrap().into_iter().find(|g| g.id == "fan:Mario/SM63").unwrap();
        crate::artwork::store(&cfg, &g, crate::artwork::Art::Cover, &{
            let mut b = std::io::Cursor::new(Vec::new());
            image::RgbImage::new(2, 3).write_to(&mut b, image::ImageFormat::Png).unwrap();
            b.into_inner()
        })
        .unwrap();

        let new = relocate(&cfg, &mut db, &g, Kind::Fan, "Super Mario Bros", "Super Mario 63", "").unwrap();
        assert_eq!(new, "fan:Super Mario Bros/Super Mario 63");
        assert!(r.join("shelf/fangames/Super Mario Bros/Super Mario 63/sm63.exe").exists());
        assert!(!r.join("shelf/fangames/Mario").exists(), "empty old group removed");
        assert!(r.join("shelf/saves/fangames/Super Mario Bros/Super Mario 63/game/save.dat").exists());
        assert!(r.join("shelf/artwork/fangames/Super Mario Bros/Super Mario 63/cover.png").exists());
        assert_eq!(db.programs().unwrap()[&new].0, "sm63.exe");

        // Steam keeps the same entry (same id, so play time and artwork stay)
        let out = sync_to_steam(&cfg, &mut db, &[], false, false, |_| {}).unwrap();
        assert!(out.steam.added.is_empty() && out.steam.removed.is_empty(), "{out:?}");
        assert_eq!(steam::shortcut_ids(&cfg)[&new], before);
        assert!(db.renames().unwrap().is_empty());
    }

    /// Updating artwork goes all the way: a picture that came to the shelf from elsewhere is in
    /// Steam's folder afterwards, under the game's one entry (this game is kept in versions).
    /// With the server away, what's on this PC still gets there.
    #[test]
    fn updated_artwork_is_in_steam() {
        use crate::vdf::{binary_dump, BMap, BValue};
        use std::io::{BufRead, BufReader, Write};
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let r = t.path().to_path_buf();
        std::env::set_var("XDG_DATA_HOME", r.join("data"));
        std::env::set_var("XDG_CONFIG_HOME", r.join("config"));
        let s = |p: &str| r.join(p).to_string_lossy().into_owned();
        for v in ["V1", "V2"] {
            fs::create_dir_all(r.join("shelf/fangames/Sonic/World").join(v)).unwrap();
            fs::write(r.join("shelf/fangames/Sonic/World").join(v).join("sw.exe"), b"MZ").unwrap();
        }
        fs::write(r.join("shelf/fangames/Sonic/World").join(shelf::VERSIONS_MARKER), "").unwrap();
        // Steam has the game, and an entry a version once had for itself
        let mut list = BMap::default();
        for (n, id) in [(7, "fan:Sonic/World"), (8, "fan:Sonic/World/V2")] {
            let mut e = BMap::default();
            e.set("appid", BValue::I32(n));
            e.set("LaunchOptions", BValue::Str(steam::launch_options(Path::new("/bin/steam-fan"), id, true)));
            list.set(&n.to_string(), BValue::Map(e));
        }
        let mut all = BMap::default();
        *all.map_mut("shortcuts") = list;
        fs::create_dir_all(r.join("steam/userdata/7/config")).unwrap();
        fs::write(r.join("steam/userdata/7/config/shortcuts.vdf"), binary_dump(&all)).unwrap();
        let grid = r.join("steam/userdata/7/config/grid");
        let in_grid = || {
            let mut l: Vec<String> = fs::read_dir(&grid).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
            l.sort();
            l
        };
        let png = {
            let mut b = std::io::Cursor::new(Vec::new());
            image::RgbImage::new(2, 3).write_to(&mut b, image::ImageFormat::Png).unwrap();
            b.into_inner()
        };

        // a shelf folder
        let folder = Config { shelf: s("shelf"), fan_local: s("pc"), steam_root: s("steam"), ..Default::default() };
        let mut db = Db::in_memory().unwrap();
        refresh(&folder, &mut db, false, |_| {}).unwrap();
        let games = db.games().unwrap();
        assert_eq!(games.len(), 2);
        fs::create_dir_all(r.join("shelf/artwork/fangames/Sonic/World")).unwrap();
        fs::write(r.join("shelf/artwork/fangames/Sonic/World/hero.png"), &png).unwrap();
        assert_eq!(update_art(&folder, &mut db, false, |_| {}).unwrap().in_steam, 1);
        assert_eq!(in_grid(), ["7_hero.png"]);
        assert_eq!(update_art(&folder, &mut db, false, |_| {}).unwrap().in_steam, 0, "it's there already");

        // a server: this PC last heard of no pictures, then one was added from another PC
        fs::remove_dir_all(&grid).unwrap();
        std::env::set_var("XDG_DATA_HOME", r.join("data2"));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let added = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (now, pic) = (added.clone(), png.clone());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut r = BufReader::new(c.try_clone().unwrap());
                let (mut first, mut line) = (String::new(), String::new());
                r.read_line(&mut first).unwrap();
                while r.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let art = if now.load(std::sync::atomic::Ordering::SeqCst) { serde_json::json!({ "fan:Sonic/World": [["cover", 1_700_000_000]] }) } else { serde_json::json!({}) };
                let body = if first.contains("/api/health") {
                    b"Steam-Fan-Server".to_vec()
                } else if first.contains("/api/snapshot") {
                    serde_json::json!({ "games": games, "art": art }).to_string().into_bytes()
                } else {
                    assert!(first.contains("/api/art?id=fan%3ASonic%2FWorld&kind=cover"), "{first}");
                    pic.clone()
                };
                write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                c.write_all(&body).unwrap();
            }
        });
        let server = Config { shelf: s("none"), servers: vec![base], ..folder.clone() };
        let mut db = Db::in_memory().unwrap();
        let rep = update_art(&server, &mut db, false, |_| {}).unwrap();
        assert_eq!((rep.copied, rep.in_steam, rep.errors), (0, 0, vec![]));
        added.store(true, std::sync::atomic::Ordering::SeqCst);
        let rep = update_art(&server, &mut db, false, |_| {}).unwrap();
        assert_eq!((rep.copied, rep.in_steam, rep.errors), (1, 1, vec![]));
        assert_eq!(in_grid(), ["7p.png"]);
        assert_eq!(fs::read(grid.join("7p.png")).unwrap(), png);

        // the server is away: said, and the pictures here go into Steam all the same
        fs::remove_dir_all(&grid).unwrap();
        let away = Config { servers: vec!["http://127.0.0.1:9".into()], ..server };
        let rep = update_art(&away, &mut db, false, |_| {}).unwrap();
        assert_eq!((rep.in_steam, rep.errors.len()), (1, 1));
        assert_eq!(in_grid(), ["7p.png"]);
        std::env::remove_var("XDG_DATA_HOME");
        std::env::remove_var("XDG_CONFIG_HOME");
    }

    /// A server without a SteamGridDB key: this PC looks up what's missing with its own, and
    /// gives it to the server.
    #[test]
    fn missing_pictures_are_found_with_this_pcs_key() {
        use crate::artwork::{self, Art};
        use std::collections::BTreeMap;
        use std::io::{BufRead, BufReader, Read, Write};
        use std::sync::{Arc, Mutex};
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let r = t.path().to_path_buf();
        std::env::set_var("XDG_DATA_HOME", r.join("data"));
        std::env::set_var("XDG_CONFIG_HOME", r.join("config"));
        fs::create_dir_all(r.join("config/steam-fan")).unwrap();
        fs::write(r.join("config/steam-fan/secrets.env"), "STEAMGRIDDB_API_KEY=test\n").unwrap();
        let png = {
            let mut b = std::io::Cursor::new(Vec::new());
            image::RgbImage::new(2, 3).write_to(&mut b, image::ImageFormat::Png).unwrap();
            b.into_inner()
        };
        let game = |name: &str| Game {
            id: format!("fan:Sonic/{name}"), kind: Kind::Fan, rel: format!("Sonic/{name}"), system: String::new(), name: name.into(), version: String::new(),
            group: "Sonic".into(), program: String::new(), platform: Platform::Windows, appid: 0, buildid: String::new(), installdir: String::new(), size: 0, built: 0, packed: false,
        };

        // the server and SteamGridDB in one: what the server has, and everything that was asked
        type Has = BTreeMap<String, Vec<(Art, i64)>>;
        let games = Arc::new(Mutex::new(vec![game("World"), game("Unknown"), game("Covered")]));
        let has = Arc::new(Mutex::new(Has::from([
            ("fan:Sonic/World".to_string(), vec![(Art::Hero, 1_700_000_000)]), // picked by hand
            ("fan:Sonic/Covered".to_string(), vec![(Art::Cover, 1_700_000_000)]),
        ])));
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::env::set_var("SF_TEST_SGDB", format!("{base}/sgdb"));
        // SteamGridDB's next answers that never come (Wi-Fi)
        let lost = Arc::new(std::sync::atomic::AtomicUsize::new(1));
        // the banner's picture never gets here
        let weak = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let weak2 = weak.clone();
        let (games2, has2, asked2, lost2, pic, at) = (games.clone(), has.clone(), asked.clone(), lost.clone(), png.clone(), base.clone());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut r = BufReader::new(c.try_clone().unwrap());
                let (mut first, mut line, mut size) = (String::new(), String::new(), 0);
                r.read_line(&mut first).unwrap();
                while r.read_line(&mut line).unwrap() > 2 {
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        size = n.trim().parse().unwrap();
                    }
                    line.clear();
                }
                let mut sent = vec![0; size];
                r.read_exact(&mut sent).unwrap();
                let what = first.rsplit_once(' ').unwrap().0.to_string();
                asked2.lock().unwrap().push(what.clone());
                if what.contains("/sgdb/") && lost2.load(std::sync::atomic::Ordering::SeqCst) > 0 {
                    lost2.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    continue;
                }
                // (one that's there but can't be had: the next one is taken)
                if what.contains("/gone.png") || what.contains("/hero.png") && weak2.load(std::sync::atomic::Ordering::SeqCst) {
                    continue;
                }
                let mut has = has2.lock().unwrap();
                let id = what.split("id=").nth(1).map(|q| q.split('&').next().unwrap().replace("%3A", ":").replace("%2F", "/")).unwrap_or_default();
                let found = |d: serde_json::Value| serde_json::json!({ "success": true, "data": d }).to_string().into_bytes();
                let body = if what.contains("/api/health") {
                    b"Steam-Fan-Server".to_vec()
                } else if what.contains("/api/snapshot") {
                    serde_json::json!({ "games": *games2.lock().unwrap(), "art": *has }).to_string().into_bytes()
                } else if what.contains("/api/entry") {
                    serde_json::json!({ "info": crate::artwork::Info::default(), "art": has.get(&id).cloned().unwrap_or_default(), "screenshots": [] }).to_string().into_bytes()
                } else if what.starts_with("PUT /api/art") {
                    assert_eq!(sent, pic);
                    let kind = Art::all().into_iter().find(|a| what.ends_with(&format!("kind={}", a.name()))).unwrap();
                    has.entry(id).or_default().push((kind, 1_700_000_001));
                    vec![]
                } else if what.starts_with("DELETE /api/art") {
                    has.entry(id).or_default().retain(|(k, _)| !what.ends_with(&format!("kind={}", k.name())));
                    vec![]
                } else if what.starts_with("GET /api/art") || what.ends_with("/pic.png") || what.ends_with("/hero.png") {
                    pic.clone()
                } else if what.contains("/sgdb/search/autocomplete/Unknown") {
                    found(serde_json::json!([]))
                } else if what.contains("/sgdb/search/autocomplete/") {
                    let name = what.rsplit('/').next().unwrap();
                    found(serde_json::json!([{ "id": 5, "name": name }]))
                } else {
                    assert!(what.contains("/game/5"), "{what}");
                    let one = |name: &str, width: u32| serde_json::json!({ "id": 1, "url": format!("{at}/{name}.png"), "thumb": "", "width": width });
                    found(if what.contains("/heroes/") { serde_json::json!([one("hero", 3840)]) } else { serde_json::json!([one("huge", 7858), one("gone", 600), one("pic", 600)]) })
                };
                drop(has);
                write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                c.write_all(&body).unwrap();
            }
        });
        let asks = |part: &str| {
            let l = asked.lock().unwrap().iter().filter(|a| a.contains(part)).cloned().collect::<Vec<_>>();
            asked.lock().unwrap().clear();
            l
        };
        // the shelf's folder isn't on this PC: only the server knows which pictures there are
        let s = |p: &str| r.join(p).to_string_lossy().into_owned();
        let cfg = Config { shelf: s("none"), fan_local: s("pc"), steam_root: s("steam"), servers: vec![base], ..Default::default() };
        let mut db = Db::in_memory().unwrap();

        let rep = update_art(&cfg, &mut db, false, |_| {}).unwrap();
        assert_eq!((rep.fetched, rep.not_found, rep.errors), (1, 1, vec![]));
        let mut sent = asks("PUT ");
        sent.sort();
        let put = |k: &str| format!("PUT /api/art?id=fan%3ASonic%2FWorld&kind={k}");
        assert_eq!(sent, [put("cover"), put("icon"), put("logo"), put("wide")], "the banner that was picked stays");
        assert_eq!(fs::read(artwork::local(&game("World"), Art::Cover).unwrap()).unwrap(), png);

        // each game is looked up once, unless it's asked for again
        let rep = update_art(&cfg, &mut db, false, |_| {}).unwrap();
        assert_eq!((rep.fetched, rep.not_found, asks("/sgdb/")), (0, 0, vec![]));
        // (then by its name: a match kept from before may be another game)
        db.set_art_lookup("fan:Sonic/Unknown", Some(5)).unwrap();
        update_art(&cfg, &mut db, true, |_| {}).unwrap();
        assert_eq!(asks("/sgdb/"), ["GET /sgdb/search/autocomplete/Unknown"]);

        // no connection at all: said, and asked no more; the game isn't put down as looked up
        lost.store(3, std::sync::atomic::Ordering::SeqCst);
        games.lock().unwrap().push(game("Later"));
        let rep = update_art(&cfg, &mut db, false, |_| {}).unwrap();
        assert_eq!((rep.fetched, rep.errors.len(), db.art_lookup("fan:Sonic/Later"), db.art_unfinished("fan:Sonic/Later")), (0, 1, None, true));
        assert_eq!(asks("/sgdb/").len(), 3);
        assert_eq!(update_art(&cfg, &mut db, false, |_| {}).unwrap().fetched, 1);
        asks("");

        // one picture didn't get here: the game has a cover then, but the rest is still fetched
        weak.store(true, std::sync::atomic::Ordering::SeqCst);
        games.lock().unwrap().push(game("Weak"));
        let rep = update_art(&cfg, &mut db, false, |_| {}).unwrap();
        assert_eq!((rep.fetched, rep.errors.len(), has.lock().unwrap()["fan:Sonic/Weak"].len()), (1, 1, 4));
        weak.store(false, std::sync::atomic::Ordering::SeqCst);
        asks("");
        let rep = update_art(&cfg, &mut db, false, |_| {}).unwrap();
        assert_eq!((rep.fetched, rep.errors, asks("PUT ")), (1, vec![], vec!["PUT /api/art?id=fan%3ASonic%2FWeak&kind=hero".to_string()]));
        assert_eq!((update_art(&cfg, &mut db, false, |_| {}).unwrap().fetched, asks("/sgdb/")), (0, vec![]));

        // a cover taken away here, still waiting to be sent, isn't found again meanwhile
        has.lock().unwrap().remove("fan:Sonic/World");
        fs::remove_dir_all(artwork::cache_dir(&game("World"))).unwrap();
        crate::pending::add(crate::pending::Change::Art { id: "fan:Sonic/World".into(), own: false, art: Art::Cover }).unwrap();
        refresh_art(&cfg, &db, &[game("World")], true, true, |_| {});
        assert_eq!(asks("/sgdb/"), Vec::<String>::new());

        // a game added to the server gets its pictures right away, and only that one is looked up
        games.lock().unwrap().push(game("Added"));
        let mut said = vec![];
        crate::remote::read_added(&cfg, &mut db, &mut |s| said.push(s.to_string())).unwrap();
        assert!(asks("/sgdb/search").iter().all(|a| a.ends_with("/Added")));
        assert_eq!(has.lock().unwrap()["fan:Sonic/Added"].len(), 5);
        assert!(said.contains(&"looking up Added on SteamGridDB".to_string()), "{said:?}");

        // no key on this PC: nobody is asked
        fs::remove_file(r.join("config/steam-fan/secrets.env")).unwrap();
        has.lock().unwrap().remove("fan:Sonic/Covered");
        let rep = update_art(&cfg, &mut db, true, |_| {}).unwrap();
        assert_eq!((rep.fetched, rep.not_found, asks("/sgdb/")), (0, 0, vec![]));

        for v in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "SF_TEST_SGDB"] {
            std::env::remove_var(v);
        }
    }

    #[test]
    fn steam_syncs_take_turns_across_programs() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        std::env::set_var("XDG_DATA_HOME", r.join("data"));
        let s = |p: &str| r.join(p).to_string_lossy().into_owned();
        fs::create_dir_all(r.join("shelf/fangames/Mario/SM63")).unwrap();
        fs::write(r.join("shelf/fangames/Mario/SM63/sm63.exe"), b"MZ").unwrap();
        fs::create_dir_all(r.join("steam/userdata/7/config")).unwrap();
        let cfg = Config { shelf: s("shelf"), fan_local: s("pc"), steam_root: s("steam"), ..Default::default() };
        // another Steam-Fan program is syncing: it holds the lock a moment longer
        let dir = crate::config::data_dir();
        fs::create_dir_all(&dir).unwrap();
        let other = fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("steam-sync.lock")).unwrap();
        other.lock().unwrap();
        let held = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            drop(other);
        });
        let start = std::time::Instant::now();
        let mut db = Db::in_memory().unwrap();
        let out = sync_to_steam(&cfg, &mut db, &[], false, false, |_| {}).unwrap();
        assert!(start.elapsed() >= std::time::Duration::from_millis(350), "it waited for the other one");
        assert_eq!(out.steam.added, ["fan:Mario/SM63"]);
        held.join().unwrap();
        std::env::remove_var("XDG_DATA_HOME");
    }

    #[test]
    fn rename_title_folder_and_versions_keeps_the_steam_entry() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        std::env::set_var("XDG_DATA_HOME", r.join("data"));
        let s = |p: &str| r.join(p).to_string_lossy().into_owned();
        for v in ["0.0.1", "V2"] {
            fs::create_dir_all(r.join(format!("shelf/fangames/Sonic/Sonic Battle HD/{v}"))).unwrap();
            fs::write(r.join(format!("shelf/fangames/Sonic/Sonic Battle HD/{v}/sb.exe")), b"MZ").unwrap();
        }
        fs::write(r.join("shelf/fangames/Sonic/Sonic Battle HD").join(shelf::VERSIONS_MARKER), "").unwrap();
        fs::create_dir_all(r.join("steam/userdata/7/config")).unwrap();
        let cfg = Config { shelf: s("shelf"), fan_local: s("pc/NonSteam"), steam_root: s("steam"), ..Default::default() };
        let mut db = Db::in_memory().unwrap();
        let out = sync_to_steam(&cfg, &mut db, &[], false, false, |_| {}).unwrap();
        assert_eq!(out.steam.added, ["fan:Sonic/Sonic Battle HD"]);
        let before = steam::shortcut_ids(&cfg)["fan:Sonic/Sonic Battle HD"];
        let title = |db: &Db, id: &str| titles(db.games().unwrap()).into_iter().find(|x| x.id() == id).unwrap();

        // all at once: a version's name, the folder's, and a title that isn't the folder's name
        let t0 = title(&db, "fan:Sonic/Sonic Battle HD");
        let first = t0.versions.iter().find(|v| v.version == "0.0.1").unwrap().id.clone();
        let id = rename(&cfg, &mut db, &t0, "Sonic Battle HD: Team Versus", "Sonic Battle", &[(first, "V1".into())]).unwrap();
        assert_eq!(id, "fan:Sonic/Sonic Battle");
        assert!(r.join("shelf/fangames/Sonic/Sonic Battle/V1/sb.exe").exists());
        assert!(r.join("shelf/fangames/Sonic/Sonic Battle/V2/sb.exe").exists());
        assert!(!r.join("shelf/fangames/Sonic/Sonic Battle HD").exists());
        let t1 = title(&db, &id);
        assert_eq!(t1.game.name, "Sonic Battle", "the folder's name");
        assert_eq!(title_of(&t1.game), "Sonic Battle HD: Team Versus", "shown with its title");

        // Steam: the same entry (play time stays), named with the title
        let out = sync_to_steam(&cfg, &mut db, &[], false, false, |_| {}).unwrap();
        assert!(out.steam.added.is_empty() && out.steam.removed.is_empty(), "{out:?}");
        assert_eq!(steam::shortcut_ids(&cfg)[&id], before);
        let mut g = t1.game.clone();
        g.program = "sb.exe".into();
        assert_eq!(wanted(&cfg, &g, None).unwrap().name, "Sonic Battle HD: Team Versus");

        // a title that's the folder's name again: no title of its own; nothing moves
        let id2 = rename(&cfg, &mut db, &t1, "Sonic Battle", "Sonic Battle", &[]).unwrap();
        assert_eq!(id2, id);
        let t2 = title(&db, &id);
        assert_eq!(crate::artwork::info(&t2.game).title, "");
        assert_eq!(title_of(&t2.game), "Sonic Battle");
        assert!(rename(&cfg, &mut db, &t2, "x", " ", &[]).is_err(), "a folder needs a name");
        std::env::remove_var("XDG_DATA_HOME");
    }

    #[test]
    fn game_becomes_one_of_its_versions() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        std::env::set_var("XDG_DATA_HOME", r.join("data"));
        fs::create_dir_all(r.join("shelf/fangames/Sonic/Sonic Network Land")).unwrap();
        fs::write(r.join("shelf/fangames/Sonic/Sonic Network Land/snl.exe"), b"MZ").unwrap();
        let cfg = Config { shelf: r.join("shelf").to_string_lossy().into(), fan_local: r.join("pc").to_string_lossy().into(), ..Default::default() };
        let mut db = Db::in_memory().unwrap();
        refresh(&cfg, &mut db, false, |_| {}).unwrap();
        let g = db.games().unwrap().pop().unwrap();
        let id = relocate(&cfg, &mut db, &g, Kind::Fan, "Sonic", "Sonic Network Land", "v96").unwrap();
        assert_eq!(id, "fan:Sonic/Sonic Network Land/v96");
        assert!(r.join("shelf/fangames/Sonic/Sonic Network Land/v96/snl.exe").exists());
        let g = db.games().unwrap().pop().unwrap();
        assert_eq!((g.name.as_str(), g.version.as_str()), ("Sonic Network Land", "v96"));
    }

    /// A game taken off the shelf and added again under the same name: what was remembered of the
    /// old copy (no program, or another one) doesn't count for the new one.
    #[test]
    fn a_new_copy_gets_its_own_program() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        std::env::set_var("XDG_DATA_HOME", r.join("data"));
        let s = |p: &str| r.join(p).to_string_lossy().into_owned();
        let cfg = Config { shelf: s("shelf"), fan_local: s("pc"), recomp_local: s("rec"), nonsteam_local: s("non"), rom_local: s("rom"), steam_root: s("steam"), ..Default::default() };
        let dir = r.join("shelf/fangames/Sonic/Solo");
        let mut db = Db::in_memory().unwrap();
        let mut put = |file: &str| {
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(file), b"MZ").unwrap();
            refresh_after_adding(&cfg, &mut db, &dir).unwrap();
            let mut games = db.games().unwrap();
            find_programs(&cfg, &db, &mut games, &[], false, |_| {}).unwrap();
            db.games().unwrap()[0].program.clone()
        };
        assert_eq!(put("readme.txt"), "");
        assert_eq!(put("solo.exe"), "solo.exe", "nothing was found in the old copy");
        assert_eq!(put("solo2.exe"), "solo2.exe", "the old copy's program is gone");
    }

    #[test]
    fn versions_are_one_entry_and_play_the_chosen_one() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        std::env::set_var("XDG_DATA_HOME", r.join("data"));
        let s = |p: &str| r.join(p).to_string_lossy().into_owned();
        let cfg = Config { shelf: s("shelf"), fan_local: s("pc"), ..Default::default() };
        for (v, exe) in [("Release 9", "sw9.exe"), ("Release 10", "sw10.exe"), ("Old", "old.exe")] {
            let p = r.join(format!("shelf/fangames/Sonic/Sonic World/{v}"));
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join(exe), b"MZ").unwrap();
        }
        fs::create_dir_all(r.join("shelf/fangames/Sonic/Solo")).unwrap();
        fs::write(r.join("shelf/fangames/Sonic/Solo/solo.exe"), b"MZ").unwrap();
        let mut db = Db::in_memory().unwrap();
        refresh(&cfg, &mut db, true, |_| {}).unwrap();
        let mut games = db.games().unwrap();
        find_programs(&cfg, &db, &mut games, &[], false, |_| {}).unwrap();
        // Release 10 is the newest build, Old is never the default
        let set = |name: &str, secs: i64| {
            let f = fs::File::options().write(true).open(r.join("shelf/fangames/Sonic/Sonic World").join(name)).unwrap();
            f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs as u64)).unwrap();
        };
        set("Release 9/sw9.exe", 1_500_000_000);
        set("Release 10/sw10.exe", 1_600_000_000);
        set("Old/old.exe", 1_700_000_000);
        db.forget_programs().unwrap();
        let mut games = db.games().unwrap();
        find_programs(&cfg, &db, &mut games, &[], false, |_| {}).unwrap();
        let games = db.games().unwrap();
        let ts = titles(games.clone());
        assert_eq!(ts.len(), 2, "one entry for Sonic World, one for Solo");
        let sw = ts.iter().find(|t| t.game.name == "Sonic World").unwrap();
        assert_eq!(sw.id(), "fan:Sonic/Sonic World");
        assert_eq!(sw.game.version, "Release 10");
        assert_eq!(sw.versions.iter().map(|v| v.version.as_str()).collect::<Vec<_>>(), ["Release 10", "Release 9", "Old"]);
        // Steam gets one entry, named after the game, launched by the game's id
        let w = wanted(&cfg, &sw.game, None).unwrap();
        assert_eq!((w.id.as_str(), w.name.as_str()), ("fan:Sonic/Sonic World", "Sonic World"));
        assert!(w.launch_options.contains("\"fan:Sonic/Sonic World\""), "{}", w.launch_options);
        // the entry's id plays the default; a version's own id plays that version
        assert_eq!(resolve(&games, "fan:Sonic/Sonic World").unwrap().version, "Release 10");
        assert_eq!(resolve(&games, "fan:Sonic/Sonic World/Release 9").unwrap().version, "Release 9");
        // choose another version: saved with the game's info, Play follows
        fs::create_dir_all(r.join("shelf/steam")).unwrap();
        set_version(&cfg, sw, "Release 9").unwrap();
        artwork::mirror(&cfg, &sw.game);
        assert_eq!(resolve(&games, "fan:Sonic/Sonic World").unwrap().version, "Release 9");
        assert!(titles(games.clone()).iter().find(|t| t.game.name == "Sonic World").unwrap().pinned);
        assert!(set_version(&cfg, sw, "Release 99").is_err());
        // mark Release 9 the newest by hand: first in the list
        set_newest(&cfg, sw, "Release 9").unwrap();
        artwork::mirror(&cfg, &sw.game);
        let marked = titles(games.clone()).into_iter().find(|t| t.game.name == "Sonic World").unwrap();
        assert!(marked.newest_marked);
        assert_eq!(marked.versions[0].version, "Release 9");
        set_newest(&cfg, sw, "").unwrap();
        artwork::mirror(&cfg, &sw.game);
        assert_eq!(titles(games.clone()).into_iter().find(|t| t.game.name == "Sonic World").unwrap().versions[0].version, "Release 10");
        // Steam still runs Release 10's program: Play starts Release 9's
        let r9 = resolve(&games, "fan:Sonic/Sonic World").unwrap();
        let mut r9 = r9;
        r9.program = "sw9.exe".into();
        let old_exe = r.join("pc/Sonic/Sonic World/Release 10/sw10.exe").to_string_lossy().into_owned();
        let cmd = crate::launch::retarget(&cfg, &r9, &["/proton".into(), "waitforexitandrun".into(), old_exe]);
        assert_eq!(cmd[2], r.join("pc/Sonic/Sonic World/Release 9/sw9.exe").to_string_lossy());
        // rename the whole game: every version moves, ids follow
        let sw = titles(db.games().unwrap()).into_iter().find(|t| t.game.name == "Sonic World").unwrap();
        let new = relocate_title(&cfg, &mut db, &sw, Kind::Fan, "Sonic", "Sonic World Classic").unwrap();
        assert_eq!(new, "fan:Sonic/Sonic World Classic");
        assert!(r.join("shelf/fangames/Sonic/Sonic World Classic/Release 9/sw9.exe").exists());
        let renames = db.renames().unwrap();
        assert_eq!(renames.get("fan:Sonic/Sonic World").map(String::as_str), Some("fan:Sonic/Sonic World Classic"));
        assert_eq!(renames.get("fan:Sonic/Sonic World/Release 9").map(String::as_str), Some("fan:Sonic/Sonic World Classic/Release 9"));
        let after = titles(db.games().unwrap());
        let swc = after.iter().find(|t| t.game.name == "Sonic World Classic").unwrap();
        assert_eq!(swc.versions.len(), 3);
        // they're different games after all: each its own entry, the folder their group; and back
        set_separate(&cfg, &mut db, &swc.versions[0], true).unwrap();
        let sep = titles(db.games().unwrap());
        assert_eq!(sep.len(), 4);
        assert!(sep.iter().any(|t| t.id() == "fan:Sonic/Sonic World Classic/Release 9" && t.game.group == "Sonic World Classic" && t.versions.is_empty()));
        let one = sep.iter().find(|t| t.game.group == "Sonic World Classic").unwrap().game.clone();
        set_separate(&cfg, &mut db, &one, false).unwrap();
        assert_eq!(titles(db.games().unwrap()).len(), 2);
    }
}
