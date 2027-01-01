//! The Steam-Fan library window (Tauri). The interface is the web app in `ui/`;
//! everything it does goes through the commands below into `steam-fan-core`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod jobs;
mod tray;
mod updates;

use jobs::{Ctx, Jobs, On};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use steam_fan_core::archive;
use steam_fan_core::artwork::{self, Art};
use steam_fan_core::config::secrets;
use steam_fan_core::steam::{self, Manifest};
use steam_fan_core::into_steam::How;
use steam_fan_core::{extras, folders, game_updater, import, into_steam, kept, library, mods, recomps, save_history, steam_store, programs, trash, transfer, Config, Db, Game, Kind, Platform};
use tauri::{Emitter, Manager, State};

pub struct App {
    cfg: Mutex<Config>,
    jobs: Jobs,
}

type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

fn cfg(app: &State<App>) -> Config {
    app.cfg.lock().unwrap().clone()
}

fn db() -> Res<Db> {
    Db::open_default().map_err(err)
}

/// A game by id. A game kept in versions: the version Play uses (a version's own id: that version).
fn find(id: &str) -> Res<Game> {
    library::resolve(&db()?.games().map_err(err)?, id).ok_or_else(|| format!("{id} is not in the library"))
}

/// The library entry with this id (all versions of a game).
fn find_title(id: &str) -> Res<library::Title> {
    let games = db()?.games().map_err(err)?;
    let g = library::resolve(&games, id).ok_or_else(|| format!("{id} is not in the library"))?;
    let tid = g.title_id();
    library::titles(games.into_iter().filter(|x| x.title_id() == tid).collect()).into_iter().next().ok_or_else(|| format!("{id} is not in the library"))
}

/// Run blocking work off the window's thread.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(err)?
}

// ---------------------------------------------------------------- library

#[derive(Serialize, Clone)]
struct ArtView {
    /// `art://` address with a version, so a changed picture is loaded again.
    cover: Option<String>,
    /// Small cover for the grid.
    thumb: Option<String>,
    hero: Option<String>,
    logo: Option<String>,
    icon: Option<String>,
}

/// One version of a game kept in several.
#[derive(Serialize)]
struct VersionView {
    /// Its own id (to act on this version only).
    id: String,
    /// Its folder name.
    folder: String,
    /// Shown: the folder name without the game's name in front.
    label: String,
    on_pc: bool,
    playable: bool,
    /// Only an archive that couldn't be unpacked: it can be downloaded, not played.
    packed: bool,
    /// Program date (Unix seconds), 0: not known.
    built: i64,
    /// An "Old" folder: never the default.
    old: bool,
    /// the program it starts
    program: String,
    /// a game of its own, placed softly as a version of this one (its page is its own)
    soft: bool,
    /// What it shows: its own pictures, else the newest version's, else the game's.
    art: ArtView,
    /// The pictures it has of its own.
    own_art: Vec<Art>,
    /// It has info (description, link...) of its own.
    own_info: bool,
}

#[derive(Serialize)]
struct GameView {
    /// The library entry's id: the same for all versions of a game.
    id: String,
    name: String,
    /// The version Play uses (shown name; empty: the game has no versions).
    version: String,
    /// Its folder name and own id.
    version_folder: String,
    version_id: String,
    /// Every version, newest first (empty: no versions).
    versions: Vec<VersionView>,
    /// The version was chosen by hand (otherwise: the newest).
    pinned: bool,
    /// One of several different games in one folder (can be made versions of one game).
    in_collection: bool,
    /// The first version in `versions` was marked as the newest by hand.
    newest_marked: bool,
    kind: Kind,
    kind_label: &'static str,
    group: String,
    system: String,
    platform: Platform,
    program: String,
    playable: bool,
    /// Only an archive that couldn't be unpacked: it can be downloaded, not played.
    packed: bool,
    on_pc: bool,
    /// Steam archive only: up to date / shelf is newer / ...
    fresh: Option<&'static str>,
    fresh_code: Option<String>,
    size: u64,
    appid: u32,
    buildid: String,
    /// The id Steam knows it by (shortcut or real app id), if it's in Steam's library.
    steam_id: Option<u32>,
    art: ArtView,
    /// Soft groups (collections) it's in.
    tags: Vec<String>,
    /// Placed softly somewhere else: where its folder really is, and the placement.
    soft: Option<SoftView>,
    /// The version in its list that was played last, when that's one with a folder of its own: its
    /// tile shows that one, and opens it.
    tile: Option<TileView>,
}

#[derive(Serialize, Clone)]
struct TileView {
    id: String,
    label: String,
    on_pc: bool,
    art: ArtView,
}

#[derive(Serialize)]
struct SoftView {
    /// its folder's group and name on the shelf
    group: String,
    name: String,
    place: artwork::Place,
}

#[derive(Serialize)]
struct LibraryView {
    games: Vec<GameView>,
    /// The ones shown only in another game's version list (they have a page of their own).
    listed: Vec<GameView>,
    /// The folders fan and non-Steam games are kept in, empty ones too.
    folders: Vec<folders::Folder>,
    shelf: String,
    unknown_systems: Vec<String>,
    has_sgdb_key: bool,
    configured: bool,
    /// this PC only gets games (`Config::guest`)
    guest: bool,
    /// "linux", "windows" or "macos": on Linux, Windows games need Steam (Proton)
    os: &'static str,
}

fn stamp(p: &std::path::Path) -> Option<u64> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// Where the window loads Steam-Fan's pictures from. Windows' web view only allows custom
/// schemes in the form `http://<scheme>.localhost`.
const ART: &str = if cfg!(windows) { "http://art.localhost" } else { "art://localhost" };

/// The pictures shown for a game (`version` None) or one of its versions, as addresses
/// carrying the file's date, so a changed picture is loaded again.
fn shown_view(shown: &steam_fan_core::own::Shown, title_id: &str, version: Option<&str>) -> ArtView {
    let url = |a: Art| -> Option<String> {
        let steam_fan_core::own::Picture { date: ver, from, .. } = shown.pick(version, a)?;
        Some(match from {
            Some(folder) => format!("{ART}/{}/{}?own={}&v={ver}", encode(title_id), a.name(), encode(&folder)),
            None => format!("{ART}/{}/{}?v={ver}", encode(title_id), a.name()),
        })
    };
    let cover = url(Art::Cover);
    ArtView {
        // a version's own cover has no small copy: the full one does
        thumb: cover.as_ref().map(|u| if u.contains("?own=") { u.clone() } else { u.replacen("/cover?", "/cover-thumb?", 1) }),
        cover,
        hero: url(Art::Hero),
        logo: url(Art::Logo),
        icon: url(Art::Icon),
    }
}

/// A Steam game's pictures where none was chosen: Steam's own.
fn with_steams(cfg: &Config, mut v: ArtView, g: &Game) -> ArtView {
    if g.kind != Kind::Steam {
        return v;
    }
    let tid = encode(&g.title_id());
    for (a, p) in steam_store::pictures(cfg, g.appid) {
        let Some(ver) = stamp(&p) else { continue };
        let url = |name: &str| Some(format!("{ART}/{tid}/{name}?v={ver}"));
        match a {
            Art::Cover if v.cover.is_none() => (v.cover, v.thumb) = (url("cover"), url("cover-thumb")),
            Art::Hero if v.hero.is_none() => v.hero = url("hero"),
            Art::Logo if v.logo.is_none() => v.logo = url("logo"),
            _ => {}
        }
    }
    v
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Steam's ids for our entries, also for games moved since Steam's library was last updated.
fn steam_ids(cfg: &Config) -> HashMap<String, u32> {
    db().map_or_else(|_| steam::shortcut_ids(cfg), |d| into_steam::ids(cfg, &d))
}

fn local_manifests(cfg: &Config) -> HashMap<u32, Manifest> {
    let mut out = HashMap::new();
    for lib in steam::libraries(&cfg.steam_root()) {
        if let Ok(rd) = std::fs::read_dir(lib.join("steamapps")) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with("appmanifest_") && n.ends_with(".acf") {
                    if let Some(m) = steam::read_manifest(&e.path()) {
                        out.insert(m.appid, m);
                    }
                }
            }
        }
    }
    out
}

#[tauri::command]
async fn library(app: State<'_, App>) -> Res<LibraryView> {
    let cfg = cfg(&app);
    blocking(move || {
        let d = db()?;
        let games = d.games().map_err(err)?;
        let folder_list = folders::list(&d).unwrap_or_default();
        let started = d.recently_started(200);
        drop(d);
        let local = local_manifests(&cfg);
        let mut ids = steam_ids(&cfg);
        let with_server = !cfg.servers.is_empty();
        let views = library::titles(games)
            .into_iter()
            .map(|t| {
                let pinned = t.pinned;
                let newest_marked = t.newest_marked;
                let shown = steam_fan_core::own::Shown::of(&t, with_server);
                let tid = t.id();
                let versions: Vec<VersionView> = t
                    .versions
                    .iter()
                    .map(|v| VersionView {
                        id: v.id.clone(),
                        folder: v.version.clone(),
                        label: v.version_label(),
                        on_pc: library::is_installed(&cfg, v),
                        playable: programs::plays(v),
                        packed: v.packed,
                        built: v.built,
                        old: steam_fan_core::shelf::is_old_version(&v.version),
                        program: v.program.clone(),
                        art: shown_view(&shown, &tid, Some(&v.id)),
                        own_art: shown.own(&v.id),
                        own_info: steam_fan_core::own::info(v) != artwork::Info::default(),
                        soft: false,
                    })
                    .collect();
                // a game in versions shows the version Play uses (its own pictures, the newest's, the game's)
                let art = if t.versions.is_empty() { shown_view(&shown, &tid, None) } else { shown_view(&shown, &tid, Some(&t.game.id)) };
                let info = artwork::info(&t.game);
                let tags = info.tags;
                let place = info.place;
                let title = info.title;
                // before Steam's library is updated, a version's old Steam entry stands for the game
                if !ids.contains_key(&t.id()) {
                    if let Some(a) = t.versions.iter().find_map(|v| ids.get(&v.id).copied()) {
                        ids.insert(t.id(), a);
                    }
                }
                let g = t.game;
                let art = with_steams(&cfg, art, &g);
                let (on_pc, fresh) = if g.kind == Kind::Steam {
                    let pc = local.get(&g.appid);
                    let shelf = Manifest { buildid: g.buildid.clone(), ..Default::default() };
                    (pc.is_some(), Some(archive::freshness(Some(&shelf), pc)))
                } else {
                    (library::is_installed(&cfg, &g), None)
                };
                // placed softly: shown under its new group and name, its folder stays
                let soft = (!place.is_empty()).then(|| SoftView { group: g.group.clone(), name: g.name.clone(), place: place.clone() });
                // the name it's placed softly under, else the title it was given, else its folder's
                let shown_name = [&place.name, &title].into_iter().find(|n| !n.trim().is_empty()).cloned().unwrap_or_else(|| g.name.clone());
                let shown_group = if place.shown_group().is_empty() { g.group.clone() } else { place.shown_group().to_string() };
                GameView {
                    art,
                    tags,
                    soft,
                    tile: None,
                    steam_id: if g.kind == Kind::Steam { Some(g.appid) } else { ids.get(&g.title_id()).copied() },
                    kind_label: g.kind.label(),
                    playable: g.kind == Kind::Steam || programs::plays(&g),
                    packed: g.packed,
                    fresh: fresh.map(|f| f.label()),
                    fresh_code: fresh.map(|f| format!("{f:?}")),
                    on_pc,
                    version: if g.version.is_empty() { String::new() } else { g.version_label() },
                    version_id: g.id.clone(),
                    id: g.title_id(),
                    name: shown_name,
                    in_collection: g.version.is_empty() && g.kind.is_program() && g.rel.split('/').count() >= 3,
                    version_folder: g.version,
                    versions,
                    pinned,
                    newest_marked,
                    kind: g.kind,
                    group: shown_group,
                    system: g.system,
                    platform: g.platform,
                    program: g.program,
                    size: g.size,
                    appid: g.appid,
                    buildid: g.buildid,
                }
            })
            .collect();
        // games placed softly as versions of another: in that game's version list, not on their own
        let mut views: Vec<GameView> = views;
        let members: Vec<(String, VersionView)> = views
            .iter()
            .filter_map(|v| {
                let p = &v.soft.as_ref()?.place;
                (!p.version_of.is_empty()).then(|| {
                    (
                        p.version_of.clone(),
                        VersionView {
                            id: v.id.clone(),
                            folder: String::new(),
                            label: if p.label.is_empty() { v.name.clone() } else { p.label.clone() },
                            on_pc: v.on_pc,
                            playable: v.playable,
                            packed: v.packed,
                            built: 0,
                            old: false,
                            program: v.program.clone(),
                            art: v.art.clone(),
                            own_art: vec![],
                            own_info: false,
                            soft: true,
                        },
                    )
                })
            })
            .collect();
        let hosts: std::collections::HashSet<String> = views.iter().map(|v| v.id.clone()).collect();
        let placed: std::collections::HashSet<String> = members.iter().filter(|(h, _)| hosts.contains(h)).map(|(_, m)| m.id.clone()).collect();
        for (host, m) in members {
            if let Some(h) = views.iter_mut().find(|v| v.id == host) {
                // a game without versions shows itself first, then the ones placed with it
                if h.versions.is_empty() {
                    h.versions.push(VersionView {
                        id: h.version_id.clone(),
                        folder: String::new(),
                        label: h.name.clone(),
                        on_pc: h.on_pc,
                        playable: h.playable,
                        packed: h.packed,
                        built: 0,
                        old: false,
                        program: h.program.clone(),
                        art: h.art.clone(),
                        own_art: vec![],
                        own_info: false,
                        soft: false,
                    });
                }
                h.versions.push(m);
            }
        }
        for h in views.iter_mut().filter(|h| h.versions.iter().any(|v| v.soft)) {
            let own: Vec<String> = h.versions.iter().filter(|v| v.soft).map(|v| v.id.clone()).collect();
            let last = library::played_last(&started, &h.id, &own);
            h.tile = h.versions.iter().find(|v| Some(&v.id) == last).map(|v| TileView { id: v.id.clone(), label: v.label.clone(), on_pc: v.on_pc, art: v.art.clone() });
        }
        let (listed, games) = views.into_iter().partition(|v| placed.contains(&v.id));
        Ok(LibraryView {
            games,
            listed,
            folders: folder_list,
            shelf: cfg.shelf().display().to_string(),
            unknown_systems: steam_fan_core::shelf::unknown_systems(&cfg),
            has_sgdb_key: !artwork::sgdb_key().is_empty(),
            configured: Config::path().exists(),
            guest: cfg.guest(),
            os: std::env::consts::OS,
        })
    })
    .await
}

#[derive(Serialize)]
struct Status {
    shelf_online: bool,
    steam_running: bool,
    /// how the shelf is reached: the server, the mounted folder (server not answering), …
    via: String,
    /// changes made on this PC that wait for the shelf
    pending: usize,
}

/// What the sidebar shows. Whether the shelf is there is what was found out last (asked again
/// now and then in the background, see `reach`): this never waits for the network.
#[tauri::command]
async fn status(app: State<'_, App>) -> Res<Status> {
    let c = cfg(&app);
    blocking(move || Ok(Status { shelf_online: c.shelf_online(), via: c.shelf_via(), steam_running: steam::running(), pending: steam_fan_core::pending::count() })).await
}

/// "Check now": ask whether the shelf is there right away (a few seconds at most).
#[tauri::command]
async fn shelf_check(handle: tauri::AppHandle, app: State<'_, App>) -> Res<Status> {
    let c = cfg(&app);
    blocking(move || {
        c.recheck_shelf();
        Ok(())
    })
    .await?;
    send_waiting(&handle);
    status(app).await
}

/// Watches whether the shelf is there, without asking it each time: what was found out last is
/// used, and asked again only when it's time (every minute while it's there; while it's away
/// after 30 seconds, then less and less often, up to every 5 minutes). When it's back, the
/// changes made on this PC meanwhile are sent, and the window is told.
fn watch_shelf(handle: tauri::AppHandle) {
    std::thread::spawn(move || {
        let mut was = None;
        loop {
            let cfg = handle.state::<App>().cfg.lock().unwrap().clone();
            let there = cfg.shelf_online();
            if was != Some(there) {
                if was.is_some() {
                    let _ = handle.emit("shelf", there);
                }
                was = Some(there);
            }
            if there {
                send_waiting(&handle);
                send_saves(&handle, &cfg);
            }
            // a game started (from Steam, or Steam-Fan's window): the tray's "Played lately"
            tray::refresh(&handle);
            std::thread::sleep(std::time::Duration::from_secs(15));
        }
    });
}

/// Reads the store pages of the Steam games that have none here yet (or an old one), one at a
/// time and slowly: Steam's store doesn't like to be asked often. Without internet it stops, and
/// goes on at the next look.
fn read_store(handle: &tauri::AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let handle = handle.clone();
    std::thread::spawn(move || {
        let cfg = handle.state::<App>().cfg.lock().unwrap().clone();
        let games = db().and_then(|d| d.games().map_err(err)).unwrap_or_default();
        let mut changed = false;
        for g in games.iter().filter(|g| g.kind == Kind::Steam && steam_store::due(g.appid)) {
            match steam_store::fetch(&cfg, g.appid) {
                Ok(c) => changed |= c,
                Err(_) => break,
            }
            std::thread::sleep(std::time::Duration::from_millis(1600));
        }
        if changed {
            let _ = handle.emit("library-changed", ());
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
}

/// `read_store` shortly after the start, and now and then: games come and go on the shelf.
fn watch_store(handle: tauri::AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(5));
        loop {
            read_store(&handle);
            std::thread::sleep(std::time::Duration::from_secs(30 * 60));
        }
    });
}

/// A Steam game's page is open and its store page wasn't read yet: now. Returns whether anything
/// shown changed.
#[tauri::command]
async fn store_look(app: State<'_, App>, id: String) -> Res<bool> {
    let cfg = cfg(&app);
    blocking(move || {
        let g = find(&id)?;
        if g.kind != Kind::Steam || !steam_store::due(g.appid) {
            return Ok(false);
        }
        steam_store::fetch(&cfg, g.appid).map_err(err)
    })
    .await
}

/// Send the changes made on this PC while the shelf was away (when there are any and the shelf
/// is there), then tell the window. After a failure, again a minute later.
fn send_waiting(handle: &tauri::AppHandle) {
    static FAILED: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    if steam_fan_core::pending::count() == 0 || FAILED.lock().unwrap().map_or(false, |t| t.elapsed().as_secs() < 60) {
        return;
    }
    let cfg = handle.state::<App>().cfg.lock().unwrap().clone();
    if !cfg.shelf_online() {
        return;
    }
    let handle = handle.clone();
    std::thread::spawn(move || {
        let Ok(db) = db() else { return };
        match steam_fan_core::pending::flush(&cfg, &db) {
            Ok(0) => {}
            Ok(n) => {
                db.log("", &format!("{n} changes made while the shelf was away were sent to it"));
                let _ = handle.emit("library-changed", ());
            }
            Err(e) => {
                *FAILED.lock().unwrap() = Some(std::time::Instant::now());
                db.log("", &format!("changes kept on this PC weren't sent to the shelf: {e:#}"));
            }
        }
    });
}

/// Saves of games that ended together with Steam-Fan (Steam's Stop does that), so they weren't
/// backed up: send them now, each game as a job of its own. Not while another job works on that
/// game: half-updated files would look like saves. After a failure, again ten minutes later.
fn send_saves(handle: &tauri::AppHandle, cfg: &Config) {
    static FAILED: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    if FAILED.lock().unwrap().map_or(false, |t| t.elapsed().as_secs() < 600) {
        return;
    }
    let Ok(db) = db() else { return };
    let app = handle.state::<App>();
    for (id, game) in steam_fan_core::unsent::games(cfg, &db) {
        let on = game.as_ref().map_or(id.clone(), |g| g.id.clone());
        let busy = app.jobs.list().iter().filter(|j| !j.done).any(|j| match &j.game {
            Some(g) => *g == on || on.starts_with(&format!("{g}/")) || g.starts_with(&format!("{on}/")),
            None => matches!(j.what.as_ref(), "trash" | "read"),
        });
        if busy {
            continue;
        }
        let name = game.map_or(id.clone(), |g| g.full_name());
        let cfg = cfg.clone();
        app.jobs.start(handle, &format!("Backing up {name}'s saves"), On::light("saves", Some(on)), move |_| {
            match steam_fan_core::unsent::send(&cfg, &Db::open_default()?, &id) {
                Ok(true) if cfg.guest() => Ok("The saves are put aside on this PC (Steam-Fan had been stopped together with the game)".into()),
                Ok(true) => Ok("The saves are on the shelf (Steam-Fan had been stopped together with the game)".into()),
                Ok(false) => Ok("Already done".into()),
                Err(e) => {
                    *FAILED.lock().unwrap() = Some(std::time::Instant::now());
                    Err(e)
                }
            }
        });
    }
}

#[derive(Serialize)]
struct Details {
    shelf_path: String,
    local_path: String,
    saves_path: String,
    rom_command: Option<String>,
    history: Vec<(String, String)>,
    art_on_shelf: Vec<Art>,
    info: artwork::Info,
    /// Shown for one version: what it has of its own (empty fields: inherited).
    own: Option<artwork::Info>,
    /// The next start writes Proton's full log.
    detailed_log: bool,
    /// Shown for one version: what it would show without text of its own (the game's).
    inherited: Option<artwork::Info>,
    /// (file name, art:// address)
    screenshots: Vec<(String, String)>,
    /// Shown for one version without screenshots of its own: whose these are (the newest version's label).
    shots_from: Option<String>,
    /// Shown for one version: the game's own text from before it was kept in versions
    /// (not shown on any version; offered to take as its own).
    series: Option<artwork::Info>,
    /// Shown for one version: how many screenshots the game itself has (offered the same way).
    series_shots: usize,
    /// Shown for one version: the game's own pictures (Steam's library entry uses them), and
    /// which of them were chosen in the app.
    game_art: Option<ArtView>,
    game_art_set: Vec<Art>,
    /// A Steam game whose store page wasn't read yet: `store_look` gets it.
    store_due: bool,
    /// On a guest's PC: what it changed here itself.
    mine: Option<Mine>,
}

#[derive(Serialize)]
struct Mine {
    /// it has an About text of its own
    text: bool,
    /// so many of the shelf's screenshots aren't shown
    hidden: usize,
}

/// A game's page. With `version` (a version's id): that version's profile.
#[tauri::command]
async fn details(app: State<'_, App>, id: String, version: Option<String>) -> Res<Details> {
    let cfg = cfg(&app);
    blocking(move || {
        let mut series = None;
        let mut series_shots = 0;
        let mut game_art = None;
        let mut game_art_set = vec![];
        let (g, ver, shots, shots_from) = match version.filter(|v| !v.is_empty()) {
            Some(vid) => {
                let t = find_title(&vid)?;
                let v = t.versions.iter().find(|x| x.id == vid).cloned().ok_or_else(|| format!("{vid} is not a version"))?;
                let inherited = steam_fan_core::own::inherited_info(&t, &v);
                let (s, from) = steam_fan_core::own::shown_shots(&t, &v);
                let shots = shot_urls(s);
                let from = from.map(|f| steam_fan_core::shelf::version_label(&v.name, &f));
                series = steam_fan_core::own::series(&t);
                series_shots = artwork::shot_names(artwork::Shots::Game(&t.game)).len();
                game_art = Some(shown_view(&steam_fan_core::own::Shown::of(&t, !cfg.servers.is_empty()), &t.id(), None));
                game_art_set = can_remove(&cfg, &t.game);
                (v.clone(), Some((steam_fan_core::own::effective_info(&t, &v), steam_fan_core::own::info(&v), inherited, if cfg.guest() { steam_fan_core::mine::arts(&steam_fan_core::own::cache(&v)) } else { steam_fan_core::own::arts(&v) })), shots, from)
            }
            None => {
                let g = find(&id)?;
                let shots = shot_urls(artwork::Shots::Game(&g));
                (g, None, shots, None)
            }
        };
        let db = db()?;
        // a Steam game says what its store page says, unless it was given a text of its own
        let store = (g.kind == Kind::Steam).then(|| steam_store::info(g.appid));
        Ok(Details {
            shelf_path: g.shelf_path(&cfg).display().to_string(),
            local_path: if g.kind == Kind::Steam { String::new() } else { g.local_path(&cfg).display().to_string() },
            saves_path: g.save_path(&cfg).display().to_string(),
            rom_command: (g.kind == Kind::Rom).then(|| steam_fan_core::launch::rom_command_shown(&cfg, &g)),
            history: {
                // the game's own events and its version's, newest first
                let mut h = db.events(Some(&g.id), 12).map_err(err)?;
                if g.title_id() != g.id {
                    h.extend(db.events(Some(&g.title_id()), 12).map_err(err)?);
                    h.sort_by(|a, b| b.ts.cmp(&a.ts));
                    h.truncate(12);
                }
                h.into_iter().map(|e| (e.ts, e.msg)).collect()
            },
            art_on_shelf: match &ver {
                Some((_, _, _, own_art)) => own_art.clone(),
                None => can_remove(&cfg, &g),
            },
            mine: cfg.guest().then(|| {
                use steam_fan_core::mine;
                let home = if ver.is_some() { steam_fan_core::own::cache(&g) } else { artwork::cache_dir(&g) };
                Mine { text: mine::has_text(&home), hidden: mine::hidden_shots(&home) }
            }),
            info: match (&ver, &store) {
                (Some(v), _) => v.0.clone(),
                (None, Some(st)) => steam_store::filled(&artwork::info(&g), st),
                (None, None) => artwork::info(&g),
            },
            own: ver.as_ref().map(|v| v.1.clone()),
            detailed_log: steam_fan_core::launch::detailed_log(&g),
            inherited: ver.as_ref().map(|v| v.2.clone()).or(store),
            store_due: g.kind == Kind::Steam && steam_store::due(g.appid),
            screenshots: shots,
            shots_from,
            series,
            series_shots,
            game_art,
            game_art_set,
        })
    })
    .await
}

/// The pictures of a game that can be taken away here: the ones chosen in the app, or, for a
/// guest, its own (the shelf's show again then).
fn can_remove(cfg: &Config, g: &Game) -> Vec<Art> {
    if cfg.guest() { steam_fan_core::mine::arts(&artwork::cache_dir(g)) } else { artwork::chosen(cfg, g) }
}

/// Screenshots as (file name, art:// address). The address carries the file's date when it's
/// on this PC, so a changed picture is loaded again.
fn shot_urls(s: artwork::Shots) -> Vec<(String, String)> {
    let g = s.game();
    artwork::shots_in(s)
        .into_iter()
        .map(|p| {
            let n = p.file_name().unwrap().to_string_lossy().into_owned();
            let v = stamp(&p).unwrap_or(0);
            let url = match s {
                artwork::Shots::Game(_) => format!("{ART}/{}/shot:{}?v={v}", encode(&g.title_id()), encode(&n)),
                artwork::Shots::Version(_) => format!("{ART}/{}/shot:{}?own={}&v={v}", encode(&g.title_id()), encode(&n), encode(&g.version)),
            };
            (n, url)
        })
        .collect()
}

/// Whose screenshots a command works on: the version's own (`version` given) or the game's.
fn shots_target(id: &str, version: &Option<String>) -> Res<Game> {
    match own_target(version)? {
        Some(v) => Ok(v),
        None => find(id),
    }
}

// ---------------------------------------------------------------- jobs

#[tauri::command]
fn jobs(app: State<'_, App>) -> Vec<jobs::JobView> {
    app.jobs.list()
}

#[tauri::command]
fn job_cancel(app: State<'_, App>, id: u64) {
    app.jobs.cancel(id);
}

#[tauri::command]
fn refresh(handle: tauri::AppHandle, app: State<'_, App>, full: bool) -> u64 {
    let cfg = cfg(&app);
    let window = handle.clone();
    app.jobs.start(&handle, "Reading the shelf", On::light("read", None), move |ctx: Ctx| {
        // asked for: whether the shelf is there now, not what was found out a while ago
        ctx.status("looking for the shelf");
        cfg.recheck_shelf();
        let mut db = Db::open_default()?;
        let rep = library::refresh(&cfg, &mut db, full, |k| ctx.status(&format!("reading {k}")))?;
        let mut games = db.games()?;
        library::find_programs(&cfg, &db, &mut games, &[], full, |g| ctx.status(&format!("looking for the program in {}", g.name)))?;
        ctx.reload();
        read_store(&window);
        ctx.status("artwork");
        let art = library::refresh_art(&cfg, &db, &games, true, false, |s| ctx.status(s));
        let mut msg = format!("{} games on the shelf", rep.games);
        if art.fetched > 0 {
            msg.push_str(&format!(", artwork found for {}", art.fetched));
        }
        if !rep.errors.is_empty() {
            msg.push_str(&format!(" ({} folders could not be read)", rep.errors.len()));
        }
        if let Some(e) = art.errors.first() {
            msg.push_str(&format!(". Artwork: {e}"));
        }
        Ok(msg)
    })
}

#[tauri::command]
fn sync_steam(handle: tauri::AppHandle, app: State<'_, App>) -> u64 {
    let cfg = cfg(&app);
    app.jobs.start(&handle, "Updating Steam's library", On::light("steam", None), move |ctx: Ctx| {
        let mut db = Db::open_default()?;
        let out = library::sync_to_steam(&cfg, &mut db, &[], false, false, |m| ctx.status(m))?;
        let mut msg = format!("Steam library: {}", out.steam.summary());
        if !out.not_playable.is_empty() {
            msg.push_str(&format!("; {} games can't be played on this PC (no program, or only for Linux) and were skipped", out.not_playable.len()));
        }
        Ok(msg)
    })
}

#[tauri::command]
fn install(handle: tauri::AppHandle, app: State<'_, App>, id: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    let title = if g.kind == Kind::Steam { format!("Installing {} from the shelf", g.name) } else { format!("Copying {} to this PC", g.version_name()) };
    Ok(app.jobs.start(&handle, &title, On::heavy("copy", Some(id)), move |ctx: Ctx| {
        let db = Db::open_default()?;
        let mut v = vec![g];
        library::find_programs(&cfg, &db, &mut v, &[], false, |_| {})?;
        library::install(&cfg, &db, &v[0], &ctx.cancel, &mut |p| ctx.progress(p))?;
        Ok(format!("{} is on this PC", v[0].name))
    }))
}

#[tauri::command]
fn remove(handle: tauri::AppHandle, app: State<'_, App>, id: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    Ok(app.jobs.start(&handle, &format!("Removing {}", g.name), On::light("remove", Some(id)), move |_| {
        let db = Db::open_default()?;
        library::remove(&cfg, &db, &g)?;
        Ok(format!("Removed {} from this PC; {}", g.name, library::saves_are(&cfg)))
    }))
}

// ---------------------------------------------------------------- the shelf's trash

/// Steam's library after a game left the shelf or came back: updated now when Steam is closed
/// (its entry can't be changed while Steam runs). Returns what to add to the message.
fn steam_after(cfg: &Config, db: &mut Db, ctx: &Ctx, back: bool) -> String {
    if steam::running() {
        return if back {
            "; press Update Steam library to have it in Steam again".into()
        } else {
            "; it leaves Steam when you press Update Steam library (Steam is open now)".into()
        };
    }
    ctx.status("updating Steam's library");
    match library::sync_to_steam(cfg, db, &[], false, false, |_| {}) {
        Ok(_) if back => "; it's in Steam again".into(),
        Ok(_) => "; it's out of Steam too".into(),
        Err(e) => format!("; Steam's library wasn't updated ({e:#}): press Update Steam library"),
    }
}

/// Remove a game, or one of its versions (`version`: its id), from the shelf into its trash.
#[tauri::command]
fn trash_remove(handle: tauri::AppHandle, app: State<'_, App>, id: String, version: Option<String>) -> Res<u64> {
    let cfg = cfg(&app);
    let t = find_title(&id)?;
    let one = version.as_deref().and_then(|v| t.versions.iter().find(|x| x.id == v)).filter(|_| t.versions.len() > 1);
    let name = one.map_or_else(|| t.game.name.clone(), Game::full_name);
    let on = On::light("trash", Some(version.clone().unwrap_or(id)));
    Ok(app.jobs.start(&handle, &format!("Removing {name} from the shelf"), on, move |ctx: Ctx| {
        let mut db = Db::open_default()?;
        let mut said = trash::remove(&cfg, &mut db, &t, version.as_deref())?;
        said.push_str(&steam_after(&cfg, &mut db, &ctx, false));
        Ok(said)
    }))
}

#[tauri::command]
async fn trash_list(app: State<'_, App>) -> Res<Vec<trash::Entry>> {
    let cfg = cfg(&app);
    blocking(move || trash::list(&cfg).map_err(err)).await
}

#[tauri::command]
fn trash_restore(handle: tauri::AppHandle, app: State<'_, App>, key: String, name: String) -> Res<u64> {
    let cfg = cfg(&app);
    Ok(app.jobs.start(&handle, &format!("Putting {name} back{}", if cfg.guest() { "" } else { " on the shelf" }), On::light("trash", None), move |ctx: Ctx| {
        let mut db = Db::open_default()?;
        let mut said = trash::restore(&cfg, &mut db, &key)?;
        said.push_str(&steam_after(&cfg, &mut db, &ctx, true));
        Ok(said)
    }))
}

/// Delete one entry for good, or (no key) empty the trash.
#[tauri::command]
fn trash_delete(handle: tauri::AppHandle, app: State<'_, App>, key: Option<String>, name: Option<String>) -> Res<u64> {
    let cfg = cfg(&app);
    let title = match (&key, &name) {
        (Some(_), Some(n)) => format!("Deleting {n} for good"),
        _ => "Emptying the shelf's trash".into(),
    };
    Ok(app.jobs.start(&handle, &title, On::light("trash", None), move |_| Ok(trash::delete(&cfg, key.as_deref())?)))
}

#[tauri::command]
fn archive_upload(handle: tauri::AppHandle, app: State<'_, App>, id: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    Ok(app.jobs.start(&handle, &format!("Copying {} to the shelf", g.version_name()), On::heavy("upload", Some(id)), move |ctx: Ctx| {
        archive::upload(&cfg, g.appid, &ctx.cancel, &mut |p| ctx.progress(p))?;
        Ok(format!("{} copied to the shelf", g.name))
    }))
}

#[tauri::command]
fn refresh_art(handle: tauri::AppHandle, app: State<'_, App>, again: bool) -> u64 {
    let cfg = cfg(&app);
    read_store(&handle);
    app.jobs.start(&handle, "Updating artwork", On::light("art", None), move |ctx: Ctx| {
        let mut db = Db::open_default()?;
        let rep = library::update_art(&cfg, &mut db, again, |s| ctx.status(s))?;
        if let Some(e) = rep.errors.first() {
            if rep.fetched == 0 {
                anyhow::bail!("{e}");
            }
        }
        let mut msg = format!("Artwork: {} games with new pictures, {} pictures put into Steam", rep.copied, rep.in_steam);
        if rep.fetched + rep.not_found > 0 {
            msg.push_str(&format!(", {} found on SteamGridDB, {} with nothing there", rep.fetched, rep.not_found));
        }
        Ok(msg)
    })
}

// ---------------------------------------------------------------- artwork

#[tauri::command]
async fn art_search(id: String, term: Option<String>) -> Res<Vec<artwork::SgdbGame>> {
    blocking(move || {
        let g = find(&id)?;
        if g.kind == Kind::Steam && term.as_deref().map_or(true, str::is_empty) {
            return Ok(artwork::sgdb_for_steam(g.appid).map(|x| vec![x]).unwrap_or_default());
        }
        let t = term.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| artwork::search_name(&g));
        artwork::sgdb_search(&t).map_err(err)
    })
    .await
}

#[tauri::command]
async fn art_options(sgdb_id: u64, art: String) -> Res<Vec<artwork::SgdbImage>> {
    let a = Art::parse(&art).ok_or("unknown picture type")?;
    blocking(move || artwork::sgdb_images(sgdb_id, a).map_err(err)).await
}

/// A version, when pictures or info are for it alone (`version`: its id).
fn own_target(version: &Option<String>) -> Res<Option<Game>> {
    match version.as_deref().filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(vid) => {
            let t = find_title(vid)?;
            t.versions.into_iter().find(|v| v.id == vid).map(Some).ok_or_else(|| format!("{vid} is not a version"))
        }
    }
}

/// After a picture changed: copy it into Steam's artwork folder too.
fn after_art_change(cfg: &Config, g: &Game) {
    if g.kind == Kind::Steam {
        let _ = artwork::apply_to_steam(cfg, g, g.appid);
        return;
    }
    // the game's entry; for a game kept in versions also the version's own, if Steam has one
    let ids = steam_ids(cfg);
    for appid in std::collections::BTreeSet::from([g.title_id(), g.id.clone()]).iter().filter_map(|id| ids.get(id)) {
        let _ = artwork::apply_to_steam(cfg, g, *appid);
    }
}

#[tauri::command]
async fn art_set_url(app: State<'_, App>, id: String, art: String, url: String, sgdb_id: Option<u64>, version: Option<String>, crop: Option<artwork::Crop>) -> Res<()> {
    let cfg = cfg(&app);
    let a = Art::parse(&art).ok_or("unknown picture type")?;
    blocking(move || {
        let bytes = picture_bytes(&cfg, &url, crop)?;
        if let Some(v) = own_target(&version)? {
            steam_fan_core::own::store(&cfg, &v, a, &bytes).map_err(err)?;
            db()?.log(&v.id, &format!("{} picture of {} changed", a.name(), v.version_label()));
            return Ok(());
        }
        let g = find(&id)?;
        artwork::store(&cfg, &g, a, &bytes).map_err(err)?;
        let db = db()?;
        if let Some(s) = sgdb_id {
            let _ = db.set_art_lookup(&g.id, Some(s));
        }
        db.log(&g.id, &format!("{} picture changed", a.name()));
        after_art_change(&cfg, &g);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn art_set_file(app: State<'_, App>, id: String, art: String, path: String, version: Option<String>, crop: Option<artwork::Crop>) -> Res<()> {
    let cfg = cfg(&app);
    let a = Art::parse(&art).ok_or("unknown picture type")?;
    blocking(move || {
        let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
        let bytes = match crop {
            Some(c) => artwork::crop(&bytes, c).map_err(err)?,
            None => bytes,
        };
        if let Some(v) = own_target(&version)? {
            steam_fan_core::own::store(&cfg, &v, a, &bytes).map_err(err)?;
            db()?.log(&v.id, &format!("{} picture of {} uploaded", a.name(), v.version_label()));
            return Ok(());
        }
        let g = find(&id)?;
        artwork::store(&cfg, &g, a, &bytes).map_err(err)?;
        db()?.log(&g.id, &format!("{} picture uploaded", a.name()));
        after_art_change(&cfg, &g);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn art_remove(app: State<'_, App>, id: String, art: String, version: Option<String>) -> Res<()> {
    let cfg = cfg(&app);
    let a = Art::parse(&art).ok_or("unknown picture type")?;
    blocking(move || {
        if let Some(v) = own_target(&version)? {
            return steam_fan_core::own::remove(&cfg, &v, a).map_err(err);
        }
        let g = find(&id)?;
        let was = artwork::local(&g, a).and_then(|p| std::fs::read(p).ok());
        artwork::remove(&cfg, &g, a).map_err(err)?;
        // a real Steam game: Steam shows its own again
        if let (Kind::Steam, Some(was)) = (g.kind, was) {
            let _ = artwork::take_from_steam(&cfg, g.appid, a, &was);
        }
        after_art_change(&cfg, &g);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn info_save(app: State<'_, App>, id: String, info: artwork::Info, version: Option<String>) -> Res<()> {
    let cfg = cfg(&app);
    blocking(move || {
        if let Some(v) = own_target(&version)? {
            let t = find_title(&v.id)?;
            return steam_fan_core::own::save_info_alone(&cfg, &t, &v, &info).map_err(err);
        }
        let g = find(&id)?;
        // a Steam game keeps only what differs from its store page
        let info = if g.kind == Kind::Steam { steam_store::only_own(&info, &steam_store::info(g.appid)) } else { info };
        artwork::save_info(&cfg, &g, &info).map_err(err)
    })
    .await
}

/// A guest: the shelf's again, instead of what was changed on this PC. `what`: "text" (About) or
/// "screenshots" (the shelf's that were taken away here).
#[tauri::command]
async fn mine_reset(id: String, version: Option<String>, what: String) -> Res<()> {
    blocking(move || {
        use steam_fan_core::mine;
        let home = match own_target(&version)? {
            Some(v) => steam_fan_core::own::cache(&v),
            None => artwork::cache_dir(&find(&id)?),
        };
        match what.as_str() {
            "text" => mine::forget_text(&home).map_err(err),
            "screenshots" => {
                mine::show_shots(&home);
                Ok(())
            }
            w => Err(format!("{w}?")),
        }
    })
    .await
}

/// Proton's full log on the next start (for finding problems; it slows 3D games down a lot).
#[tauri::command]
fn detailed_log_set(id: String, on: bool) -> Res<()> {
    steam_fan_core::launch::set_detailed_log(&find(&id)?, on).map_err(err)
}

/// Put a game in soft groups (collections): nothing moves on the shelf, the names are kept with its info.
#[tauri::command]
async fn tags_set(app: State<'_, App>, id: String, tags: Vec<String>) -> Res<()> {
    let cfg = cfg(&app);
    blocking(move || {
        let t = find_title(&id)?;
        let mut info = artwork::info(&t.game);
        let mut clean: Vec<String> = vec![];
        for tag in tags {
            let tag = tag.trim().to_string();
            if !tag.is_empty() && !clean.iter().any(|c| c.eq_ignore_ascii_case(&tag)) {
                clean.push(tag);
            }
        }
        info.tags = clean;
        artwork::save_info(&cfg, &t.game, &info).map_err(err)
    })
    .await
}

#[tauri::command]
async fn screenshots_add(app: State<'_, App>, id: String, paths: Vec<String>, version: Option<String>) -> Res<usize> {
    let cfg = cfg(&app);
    blocking(move || {
        let g = shots_target(&id, &version)?;
        let files: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        let n = artwork::add_shots(&cfg, artwork::Shots::of(&g, version.is_some()), &files).map_err(err)?;
        db()?.log(&g.id, &format!("{n} screenshots added"));
        Ok(n)
    })
    .await
}

#[tauri::command]
async fn screenshot_remove(app: State<'_, App>, id: String, name: String, version: Option<String>) -> Res<()> {
    let cfg = cfg(&app);
    blocking(move || {
        let g = shots_target(&id, &version)?;
        artwork::remove_shot(&cfg, artwork::Shots::of(&g, version.is_some()), &name).map_err(err)
    })
    .await
}

/// The game's own screenshots (from before it was kept in versions) become this version's own.
#[tauri::command]
async fn screenshots_adopt(app: State<'_, App>, version: String) -> Res<usize> {
    let cfg = cfg(&app);
    blocking(move || {
        let t = find_title(&version)?;
        let v = t.versions.iter().find(|x| x.id == version).ok_or_else(|| format!("{version} is not a version"))?;
        let game = artwork::Shots::Game(&t.game);
        let mut files = vec![];
        for n in artwork::shot_names(game) {
            let here = game.cache().join(&n);
            files.push(if here.is_file() || cfg.servers.is_empty() { here } else { steam_fan_core::remote::shot(&cfg, game, &n).map_err(err)? });
        }
        let n = artwork::add_shots(&cfg, artwork::Shots::Version(v), &files).map_err(err)?;
        db()?.log(&v.id, &format!("{n} screenshots of the game became {}'s own", v.version_label()));
        Ok(n)
    })
    .await
}

/// Move or rename a game. Returns its new id.
#[tauri::command]
async fn relocate(app: State<'_, App>, id: String, kind: Kind, group: String, name: String, version: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || {
        let g = find(&id)?;
        let mut db = db()?;
        library::relocate(&cfg, &mut db, &g, kind, &group, &name, &version).map_err(err)
    })
    .await
}

/// Move or rename a whole game with all its versions.
#[tauri::command]
async fn relocate_title(app: State<'_, App>, id: String, kind: Kind, group: String, name: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || {
        let t = find_title(&id)?;
        let mut db = db()?;
        library::relocate_title(&cfg, &mut db, &t, kind, &group, &name).map_err(err)
    })
    .await
}

/// Rename a game where it is: its title (Steam-Fan and Steam), its folder, its versions' folders
/// (version id → new name). Returns its id.
#[tauri::command]
async fn rename(app: State<'_, App>, id: String, title: String, folder: String, versions: Vec<(String, String)>) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || {
        let t = find_title(&id)?;
        let mut db = db()?;
        let new = library::rename(&cfg, &mut db, &t, &title, &folder, &versions).map_err(err)?;
        db.log(&new, &format!("renamed: {}", title.trim()));
        Ok(new)
    })
    .await
}

/// Two games become one game in versions, in `host`'s place. Returns the game's id.
#[tauri::command]
async fn make_versions(app: State<'_, App>, host: String, guest: String, name: String, host_label: String, guest_label: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || {
        let (h, g) = (find_title(&host)?, find_title(&guest)?);
        library::make_versions(&cfg, &mut db()?, &h, &g, &name, &host_label, &guest_label).map_err(err)
    })
    .await
}

/// Make a folder (`Sonic`, or `Sonic/Classic` inside one; `SWITCH/Mario` for emulator games).
#[tauri::command]
async fn folder_make(app: State<'_, App>, kind: Kind, path: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || folders::make(&cfg, &mut db()?, kind, &path).map_err(err)).await
}

/// Rename a folder; its games go along. Returns its new path.
#[tauri::command]
async fn folder_rename(app: State<'_, App>, kind: Kind, path: String, name: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || folders::rename(&cfg, &mut db()?, kind, &path, &name).map_err(err)).await
}

/// What a folder without games still holds, to ask before it's deleted.
#[tauri::command]
async fn folder_left(app: State<'_, App>, kind: Kind, path: String) -> Res<folders::Left> {
    let cfg = cfg(&app);
    blocking(move || folders::left_in(&cfg, kind, &path).map_err(err)).await
}

/// Delete a folder that holds no games. `all`: with the other files in it, into the shelf's trash.
#[tauri::command]
async fn folder_delete(app: State<'_, App>, kind: Kind, path: String, all: bool) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || folders::delete(&cfg, &mut db()?, kind, &path, all).map_err(err)).await
}

/// Place a game softly (nothing moves on the shelf): shown in another group, under another
/// name, or as a version of another game. `None`: back to where its folder is.
#[tauri::command]
async fn place_set(app: State<'_, App>, id: String, place: Option<artwork::Place>) -> Res<()> {
    let cfg = cfg(&app);
    blocking(move || {
        let t = find_title(&id)?;
        library::set_place(&cfg, &t, place).map_err(err)?;
        let db = db()?;
        db.log(&t.id(), "placed softly (its folder stays)");
        Ok(())
    })
    .await
}

/// Make a soft placement real: the folder moves to where the game is shown.
#[tauri::command]
async fn place_make_real(app: State<'_, App>, id: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || {
        let t = find_title(&id)?;
        let mut db = db()?;
        library::make_place_real(&cfg, &mut db, &t).map_err(err)
    })
    .await
}

/// A folder of several games: separate games (true) or one game in versions (false).
#[tauri::command]
async fn set_separate(app: State<'_, App>, id: String, separate: bool) -> Res<()> {
    let cfg = cfg(&app);
    blocking(move || {
        let g = find(&id)?;
        let mut db = db()?;
        library::set_separate(&cfg, &mut db, &g, separate).map_err(err)
    })
    .await
}

/// Mark a version as the newest ("" = work it out from names and dates).
#[tauri::command]
async fn set_newest(app: State<'_, App>, id: String, version: String) -> Res<()> {
    let cfg = cfg(&app);
    blocking(move || {
        let t = find_title(&id)?;
        library::set_newest(&cfg, &t, &version).map_err(err)?;
        artwork::mirror(&cfg, &t.game);
        let label = t.versions.iter().find(|v| v.version == version).map(|v| v.version_label());
        db()?.log(&t.id(), &match label {
            Some(l) => format!("{l} marked as the newest version"),
            None => "the newest version is worked out again".into(),
        });
        Ok(())
    })
    .await
}

/// Choose the version Play uses ("" = always the newest).
#[tauri::command]
async fn set_version(app: State<'_, App>, id: String, version: String) -> Res<()> {
    let cfg = cfg(&app);
    blocking(move || {
        let t = find_title(&id)?;
        library::set_version(&cfg, &t, &version).map_err(err)?;
        artwork::mirror(&cfg, &t.game);
        let label = t.versions.iter().find(|v| v.version == version).map(|v| v.version_label());
        db()?.log(&t.id(), &match label {
            Some(l) => format!("Play uses version {l}"),
            None => "Play uses the newest version".into(),
        });
        Ok(())
    })
    .await
}

/// Quit Steam if it runs, update its library, start it again.
#[tauri::command]
fn sync_steam_restart(handle: tauri::AppHandle, app: State<'_, App>) -> u64 {
    let cfg = cfg(&app);
    app.jobs.start(&handle, "Updating Steam's library", On::light("steam", None), move |ctx: Ctx| {
        let done = into_steam::update(&cfg, &mut Db::open_default()?, &into_steam::Real(&cfg), None, &ctx.cancel, |m| ctx.status(m))?;
        Ok(format!("Steam library: {}{}", done.sync.steam.summary(), if done.restarted { "; Steam is starting again" } else { "" }))
    })
}

/// Play for a game Steam doesn't have yet: put it into Steam's library, and start Steam with it.
#[tauri::command]
fn play_adding(handle: tauri::AppHandle, app: State<'_, App>, id: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    if app.jobs.running("steam") {
        return Err("Steam's library is being updated right now: press Play when that's done".into());
    }
    if let Some(name) = into_steam::playing() {
        return Err(format!("{name} is running, and would be closed with Steam: save and close it first, then press Play again"));
    }
    Ok(app.jobs.start(&handle, &format!("Adding {} to Steam", g.name), On::light("steam", Some(g.title_id())), move |ctx: Ctx| {
        into_steam::update(&cfg, &mut Db::open_default()?, &into_steam::Real(&cfg), Some(&g), &ctx.cancel, |m| ctx.status(m))?;
        ctx.reload();
        // Steam signs in, and may update itself, before it gets to the game
        ctx.status("Steam is opening, then the game starts");
        let start = std::time::Instant::now();
        while start.elapsed().as_secs() < 120 && !ctx.cancel.is_cancelled() {
            if into_steam::started(&g) {
                return Ok(format!("{} is in Steam now, and starting", g.name));
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        Ok(format!("{} is in Steam now. If it doesn't start by itself, press Play", g.name))
    }))
}

/// Check a game's files against its checksums; repair the PC copy from the shelf.
#[tauri::command]
fn verify(handle: tauri::AppHandle, app: State<'_, App>, id: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    Ok(app.jobs.start(&handle, &format!("Verifying {}", g.full_name()), On::heavy("verify", Some(id)), move |ctx: Ctx| {
        let rep = steam_fan_core::integrity::verify(&cfg, &g, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
        let msg = rep.summary();
        Db::open_default()?.log(&g.id, &format!("verified: {msg}"));
        if !rep.ok() {
            anyhow::bail!("{msg}");
        }
        Ok(msg)
    }))
}

/// A game that updates itself (it has its own updater): what version the shelf has.
/// None: it doesn't update itself.
#[tauri::command]
async fn own_updater(app: State<'_, App>, id: String) -> Res<Option<game_updater::Here>> {
    let cfg = cfg(&app);
    blocking(move || {
        let g = find(&id)?;
        if g.kind == Kind::Steam {
            return Ok(None);
        }
        if cfg.server_mode() {
            return steam_fan_core::remote::game_update_here(&cfg, &g).map_err(err);
        }
        Ok(if cfg.shelf_online() { game_updater::here(&g.shelf_path(&cfg)) } else { None })
    })
    .await
}

/// Ask the game's own update server what's new, and what updating the shelf would change.
#[tauri::command]
async fn own_update_check(app: State<'_, App>, id: String) -> Res<game_updater::News> {
    let cfg = cfg(&app);
    blocking(move || {
        let g = find(&id)?;
        if cfg.server_mode() {
            return steam_fan_core::remote::game_update_check(&cfg, &g).map_err(err);
        }
        if !cfg.shelf_online() {
            return Err("the shelf isn't reachable".into());
        }
        game_updater::check(&g.shelf_path(&cfg), true).map_err(err)
    })
    .await
}

/// Put the game's newest version on the shelf: only its changed files, from its own update server.
#[tauri::command]
fn own_update(handle: tauri::AppHandle, app: State<'_, App>, id: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    Ok(app.jobs.start(&handle, &format!("Updating {}", g.full_name()), On::heavy("update", Some(id)), move |ctx: Ctx| {
        let msg = if cfg.server_mode() {
            steam_fan_core::remote::game_update(&cfg, &g, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?
        } else {
            let msg = game_updater::update(&cfg, &g, false, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
            Db::open_default()?.log(&g.id, &msg);
            msg
        };
        Ok(msg)
    }))
}

/// Put back the version the shelf had before its last update.
#[tauri::command]
fn own_update_undo(handle: tauri::AppHandle, app: State<'_, App>, id: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    Ok(app.jobs.start(&handle, &format!("Undoing the update of {}", g.full_name()), On::light("update", Some(id)), move |ctx: Ctx| {
        let msg = if cfg.server_mode() {
            steam_fan_core::remote::game_update_undo(&cfg, &g, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?
        } else {
            let msg = game_updater::undo(&cfg, &g)?;
            Db::open_default()?.log(&g.id, &msg);
            msg
        };
        Ok(msg)
    }))
}

/// An emulator game's updates and DLC: what the shelf has, what this PC has, and what's used.
/// None: this kind of game has none.
#[tauri::command]
async fn extras_look(app: State<'_, App>, id: String) -> Res<Option<extras::Look>> {
    let cfg = cfg(&app);
    blocking(move || Ok(extras::look(&cfg, &find(&id)?))).await
}

/// Bring the updates and DLC this PC doesn't have yet from the shelf (the next Play would too).
#[tauri::command]
fn extras_get(handle: tauri::AppHandle, app: State<'_, App>, id: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    Ok(app.jobs.start(&handle, &format!("Getting the updates and DLC of {}", g.full_name()), On::heavy("extras", Some(id)), move |ctx: Ctx| {
        let want = extras::missing(&cfg, &g)?;
        if want.is_empty() {
            return Ok("this PC has them all".into());
        }
        extras::get(&cfg, &Db::open_default()?, &g, &want, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
        Ok(format!("on this PC: its {}", want.iter().map(extras::label).collect::<Vec<_>>().join(", its ")))
    }))
}

/// A recomp: finished on this PC, on the shelf? None: not a game that has to be built.
#[tauri::command]
async fn recomp_look(app: State<'_, App>, id: String) -> Res<Option<recomps::Look>> {
    let cfg = cfg(&app);
    blocking(move || Ok(recomps::look(&cfg, &find(&id)?))).await
}

/// Put the finished recomp this PC built on the shelf.
#[tauri::command]
fn recomp_send(handle: tauri::AppHandle, app: State<'_, App>, id: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    Ok(app.jobs.start(&handle, &format!("Putting the finished {} on the shelf", g.full_name()), On::heavy("recomp", Some(id)), move |ctx: Ctx| {
        Ok(recomps::send(&cfg, &Db::open_default()?, &g, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?)
    }))
}

/// A game's programs, one for each system. None: it's no game with programs.
#[tauri::command]
async fn programs_look(app: State<'_, App>, id: String) -> Res<Option<programs::State>> {
    let cfg = cfg(&app);
    blocking(move || Ok(programs::look(&cfg, &find(&id)?))).await
}

/// Add one, or replace it: from an archive, a folder or a program on this PC.
#[tauri::command]
fn programs_add(handle: tauri::AppHandle, app: State<'_, App>, id: String, source: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    Ok(app.jobs.start(&handle, &format!("Adding a program of {}", g.full_name()), On::heavy("programs", Some(id)), move |ctx: Ctx| {
        Ok(programs::add(&cfg, &mut Db::open_default()?, &g, std::path::Path::new(&source), None, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?)
    }))
}

/// Take it away, into the shelf's trash.
#[tauri::command]
async fn programs_remove(app: State<'_, App>, id: String, system: programs::System) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || programs::remove(&cfg, &mut Db::open_default().map_err(err)?, &find(&id)?, system).map_err(err)).await
}

/// A game's mods and where they go. None: this kind of game has none.
#[tauri::command]
async fn mods_list(app: State<'_, App>, id: String) -> Res<Option<mods::State>> {
    let cfg = cfg(&app);
    blocking(move || Ok(mods::look(&cfg, &find(&id)?))).await
}

/// Add a mod to a game: a file, an archive, a folder or a link. `kind`: which of the game's
/// folders for mods it goes in ("": worked out).
#[tauri::command]
fn mod_add(handle: tauri::AppHandle, app: State<'_, App>, id: String, source: String, name: String, kind: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    let what = if source.contains("://") { "a mod".into() } else { source.rsplit(['/', '\\']).next().unwrap_or("a mod").to_string() };
    Ok(app.jobs.start(&handle, &format!("Adding {what} to {}", g.full_name()), On::heavy("mod", Some(id)), move |ctx: Ctx| {
        Ok(mods::add(&cfg, &Db::open_default()?, &g, &source, &name, &kind, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?)
    }))
}

/// Take a mod out of a game, into the shelf's trash. `key`: from `mods_list`.
#[tauri::command]
fn mod_remove(handle: tauri::AppHandle, app: State<'_, App>, id: String, key: String, name: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    Ok(app.jobs.start(&handle, &format!("Removing {name} from {}", g.full_name()), On::light("mod", Some(id)), move |ctx: Ctx| {
        Ok(mods::remove(&cfg, &Db::open_default()?, &g, &key, &mut |s| ctx.status(s))?)
    }))
}

/// A guest puts a mod of the shelf's back in its copy, after taking it out. `key`: from `mods_list`.
#[tauri::command]
async fn mod_back(app: State<'_, App>, id: String, key: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || mods::bring_back(&cfg, &Db::open_default().map_err(err)?, &find(&id)?, &key).map_err(err)).await
}

/// A game's earlier saves. None: this kind of game has none.
#[tauri::command]
async fn save_list(app: State<'_, App>, id: String) -> Res<Option<save_history::State>> {
    let cfg = cfg(&app);
    blocking(move || Ok(save_history::look(&cfg, &find(&id)?))).await
}

/// Go back to one, on the shelf and in this PC's copy of the game.
#[tauri::command]
fn save_back(handle: tauri::AppHandle, app: State<'_, App>, id: String, key: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    Ok(app.jobs.start(&handle, &format!("Going back to an earlier save of {}", g.full_name()), On::light("saves", Some(id)), move |_| {
        let db = Db::open_default()?;
        let at = save_history::go_back(&cfg, &db, &g, &key)?;
        Ok(format!("{} has its save of {} again. The one it had is kept in the list, so you can undo this", g.full_name(), db.local_time(at)))
    }))
}

/// A game's extras: files kept with it that it doesn't use. None: this kind of game has none.
#[tauri::command]
async fn kept_list(app: State<'_, App>, id: String) -> Res<Option<kept::State>> {
    let cfg = cfg(&app);
    blocking(move || Ok(kept::look(&cfg, &find(&id)?))).await
}

/// Keep a file or a folder with a game. `place`: "Updates", "DLC", … ("": worked out).
#[tauri::command]
fn kept_add(handle: tauri::AppHandle, app: State<'_, App>, id: String, source: String, place: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    let place = kept::Place::parse(&place).map_err(err)?;
    let what = source.rsplit(['/', '\\']).next().unwrap_or("a file").to_string();
    Ok(app.jobs.start(&handle, &format!("Keeping {what} with {}", g.full_name()), On::heavy("kept", Some(id)), move |ctx: Ctx| {
        Ok(kept::add(&cfg, &Db::open_default()?, &g, std::path::Path::new(&source), place, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?)
    }))
}

/// Copy one of a game's extras to this PC's Downloads.
#[tauri::command]
fn kept_get(handle: tauri::AppHandle, app: State<'_, App>, id: String, key: String) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    let name = key.rsplit('/').next().unwrap_or(&key).to_string();
    Ok(app.jobs.start(&handle, &format!("Downloading {name}"), On::heavy("kept", Some(id)), move |ctx: Ctx| {
        let at = kept::get(&cfg, &g, &key, &kept::downloads(), &ctx.cancel, &mut |p| ctx.progress(p))?;
        Ok(format!("{name} is in {}", at.parent().unwrap_or(&at).display()))
    }))
}

/// It belongs under something else.
#[tauri::command]
async fn kept_sort(app: State<'_, App>, id: String, key: String, place: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || {
        let place = kept::Place::parse(&place).map_err(err)?.unwrap_or(kept::Place::Other);
        kept::sort(&cfg, &find(&id)?, &key, place).map_err(err)
    })
    .await
}

/// Take one out, into the shelf's trash.
#[tauri::command]
async fn kept_remove(app: State<'_, App>, id: String, key: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || kept::remove(&cfg, &Db::open_default().map_err(err)?, &find(&id)?, &key).map_err(err)).await
}

/// Download a game again from its link: replace the shelf copy, or add it as a new version.
#[tauri::command]
fn redownload(handle: tauri::AppHandle, app: State<'_, App>, id: String, version: Option<String>, file: Option<String>) -> Res<u64> {
    let cfg = cfg(&app);
    let g = find(&id)?;
    // as a new version it's an add: the one there now stays usable meanwhile
    let on = On::heavy(if version.is_some() { "add" } else { "redownload" }, Some(id));
    Ok(app.jobs.start(&handle, &format!("Downloading {}", g.full_name()), on, move |ctx: Ctx| {
        let mut db = Db::open_default()?;
        let file = file.filter(|f| !f.is_empty()).map(PathBuf::from);
        let dst = library::redownload(&cfg, &mut db, &g, version.as_deref(), file.as_deref(), &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
        Ok(format!("Downloaded and put on the shelf at {}", dst.display()))
    }))
}

#[tauri::command]
async fn check_update(app: State<'_, App>, id: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || {
        let g = find(&id)?;
        if cfg.server_mode() {
            return steam_fan_core::remote::check_update(&cfg, &g).map_err(err);
        }
        steam_fan_core::source::check_update(&g).map_err(err)
    })
    .await
}

#[tauri::command]
async fn page_images(app: State<'_, App>, url: String) -> Res<Vec<PagePicture>> {
    let cfg = cfg(&app);
    blocking(move || {
        let list = if cfg.server_mode() && !cfg.guest() { steam_fan_core::remote::page_images(&cfg, &url).map_err(err)? } else { artwork::page_images(&url).map_err(err)? };
        artwork::remember_page(&url, &list);
        Ok(list.iter().map(|u| page_picture(u)).collect())
    })
    .await
}

/// A picture on a web page: its address, and where the window shows it from (this PC keeps it
/// once shown, so using it later doesn't fetch it again).
#[derive(Serialize)]
struct PagePicture {
    url: String,
    show: String,
}

fn page_picture(u: &str) -> PagePicture {
    PagePicture { url: u.to_string(), show: format!("{ART}/page-picture?url={}&size=thumb", encode(u)) }
}

fn art_label(a: Art) -> &'static str {
    match a {
        Art::Cover => "Cover",
        Art::Hero => "Banner",
        Art::Logo => "Logo",
        Art::Icon => "Icon",
        Art::Wide => "Wide",
    }
}

/// A picture already on this PC that can be used again: where to show it from (also what to
/// pass back to use it), and what it is.
#[derive(Serialize)]
struct Here {
    url: String,
    label: String,
}

/// Pictures a game already has here, for a cover, banner, logo or icon without fetching anything:
/// its screenshots and its versions', the pictures the game and its versions have, and pictures
/// kept from web pages looked at lately.
#[derive(Serialize)]
struct PicturesHere {
    shots: Vec<Here>,
    pictures: Vec<Here>,
    pages: Vec<(String, Vec<PagePicture>)>,
}

#[tauri::command]
async fn art_here(id: String) -> Res<PicturesHere> {
    blocking(move || {
        let t = find_title(&id)?;
        let tid = t.game.title_id();
        let title_game = { let mut g = t.game.clone(); g.id = tid.clone(); g.version.clear(); g };
        let mut shots: Vec<Here> = shot_urls(artwork::Shots::Game(&title_game)).into_iter().map(|(_, url)| Here { url, label: t.game.name.clone() }).collect();
        let mut pictures = vec![];
        for a in Art::all() {
            if let Some(p) = artwork::local(&title_game, a) {
                pictures.push(Here { url: format!("{ART}/{}/{}?v={}", encode(&tid), a.name(), stamp(&p).unwrap_or(0)), label: format!("{} · {}", art_label(a), t.game.name) });
            }
        }
        for v in &t.versions {
            shots.extend(shot_urls(artwork::Shots::Version(v)).into_iter().map(|(_, url)| Here { url, label: v.version_label() }));
            let dir = steam_fan_core::own::cache_for(&tid, &v.version);
            for a in Art::all() {
                if let Some(p) = artwork::shown_in(&dir, a) {
                    pictures.push(Here { url: format!("{ART}/{}/{}?own={}&v={}", encode(&tid), a.name(), encode(&v.version), stamp(&p).unwrap_or(0)), label: format!("{} · {}", art_label(a), v.version_label()) });
                }
            }
        }
        let pages = artwork::seen_pages().into_iter().map(|p| (p.page, p.pictures.iter().map(|u| page_picture(u)).collect())).collect();
        Ok(PicturesHere { shots, pictures, pages })
    })
    .await
}

#[tauri::command]
async fn screenshots_add_urls(app: State<'_, App>, id: String, urls: Vec<String>, version: Option<String>) -> Res<artwork::Added> {
    let cfg = cfg(&app);
    blocking(move || {
        let g = shots_target(&id, &version)?;
        let a = artwork::add_shots_from_urls(&cfg, artwork::Shots::of(&g, version.is_some()), &urls).map_err(err)?;
        db()?.log(&g.id, &format!("{} screenshots added from a web page", a.added));
        Ok(a)
    })
    .await
}

// ---------------------------------------------------------------- adding games

/// A download looked into, and where on the shelf it belongs.
#[derive(Serialize)]
struct Looked {
    #[serde(flatten)]
    found: import::Inspect,
    belongs: steam_fan_core::sorting::Belongs,
}

#[tauri::command]
async fn import_inspect(app: State<'_, App>, path: String) -> Res<Looked> {
    let cfg = cfg(&app);
    blocking(move || {
        let found = import::inspect(&cfg, &PathBuf::from(path)).map_err(err)?;
        let belongs = steam_fan_core::sorting::belongs(&db()?, found.kind, &found.system, &found.name).map_err(err)?;
        Ok(Looked { found, belongs })
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn import_place(handle: tauri::AppHandle, app: State<'_, App>, source: String, kind: Kind, group: String, name: String, version: String, password: Option<String>) -> u64 {
    let password = password.unwrap_or_default();
    let cfg = cfg(&app);
    let on = On::heavy("add", Some([format!("{}:{group}", kind.prefix()), name.clone(), version.clone()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/")));
    // several versions of one game side by side: each says which
    let title = if version.trim().is_empty() { format!("Adding {name} to the shelf") } else { format!("Adding {name} {} to the shelf", version.trim()) };
    app.jobs.start(&handle, &title, on, move |ctx: Ctx| {
        if cfg.server_mode() {
            let mut db = Db::open_default()?;
            let msg = steam_fan_core::remote::import(&cfg, &mut db, &PathBuf::from(&source), kind, &group, &name, &version, &password, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
            if !steam::running() {
                let _ = library::sync_to_steam(&cfg, &mut db, &[], false, false, |_| {});
            }
            return Ok(msg);
        }
        place_on_shelf(&cfg, &ctx, &PathBuf::from(&source), kind, &group, &name, &version, &password)
    })
}

/// Put a game (or a version of one) on the shelf from a file or folder on this PC: read it,
/// find its program and pictures, keep its checksums, and add it to Steam if Steam is closed.
#[allow(clippy::too_many_arguments)]
fn place_on_shelf(cfg: &Config, ctx: &Ctx, source: &std::path::Path, kind: Kind, group: &str, name: &str, version: &str, password: &str) -> anyhow::Result<String> {
    let cfg = cfg.clone();
    let (dst, sums) = import::place(&cfg, source, kind, group, name, version, password, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
    ctx.status("reading the shelf");
    let mut db = Db::open_default()?;
    library::refresh_after_adding(&cfg, &mut db, &dst)?;
    let mut games: Vec<Game> = db.games()?.into_iter().filter(|g| g.shelf_path(&cfg) == dst).collect();
    library::find_programs(&cfg, &db, &mut games, &[], false, |_| {})?;
    ctx.status("artwork");
    library::refresh_art(&cfg, &db, &games, true, false, |s| ctx.status(s));
    for g in &games {
        let _ = steam_fan_core::integrity::write(&steam_fan_core::integrity::manifest_path(&cfg, g), &sums);
        db.log(&g.id, "added to the shelf");
    }
    let mut msg = format!("{name} is on the shelf");
    if steam::running() {
        msg.push_str(". Quit Steam and press Update Steam library to see it there");
    } else {
        let only: Vec<String> = games.iter().map(|g| g.id.clone()).collect();
        if !only.is_empty() {
            let out = library::sync_to_steam(&cfg, &mut db, &only, false, false, |_| {})?;
            if !out.steam.added.is_empty() {
                msg.push_str(" and in Steam");
            }
        }
    }
    Ok(msg)
}

/// Add a version to a game: from a file or folder on this PC, or from its own download link.
/// A game that isn't kept in versions yet becomes one first: its folder turns into the
/// version named `current`.
#[tauri::command]
fn add_version(handle: tauri::AppHandle, app: State<'_, App>, id: String, version: String, current: String, source: Option<String>, url: Option<String>) -> Res<u64> {
    let cfg = cfg(&app);
    let t = find_title(&id)?;
    let version = version.trim().to_string();
    if version.is_empty() {
        return Err("give the new version a name".into());
    }
    if t.game.kind == Kind::Rom || t.game.kind == Kind::Steam {
        return Err("only fan and non-Steam games are kept in versions".into());
    }
    if t.versions.is_empty() && current.trim().is_empty() {
        return Err("say what the version you already have is called".into());
    }
    let url = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    let source = source.filter(|s| !s.trim().is_empty());
    if url.is_none() && source.is_none() {
        return Err("choose a file or folder, or give a download link".into());
    }
    // a game not kept in versions yet moves into its first version: nothing else on it meanwhile
    let on = if t.versions.is_empty() { On::heavy("move", Some(id.clone())) } else { On::heavy("add", Some(format!("{id}/{version}"))) };
    Ok(app.jobs.start(&handle, &format!("Adding {} {version}", t.game.name), on, move |ctx: Ctx| {
        let mut db = Db::open_default()?;
        // two versions added side by side: only the first moves the game into its first version
        static BECOMING: Mutex<()> = Mutex::new(());
        let one = BECOMING.lock().unwrap_or_else(|e| e.into_inner());
        let t = if t.versions.is_empty() { find_title(&id).map_err(anyhow::Error::msg)? } else { t };
        let mut g = t.game.clone();
        let title_rel = g.title_rel();
        let (group, name) = title_rel.rsplit_once('/').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_default();
        if t.versions.is_empty() {
            ctx.status(&format!("{} becomes version {}", g.name, current.trim()));
            let nid = library::relocate(&cfg, &mut db, &g, g.kind, &group, &name, current.trim())?;
            g = anyhow::Context::context(library::resolve(&db.games()?, &nid), "the game moved, but can't be found")?;
        }
        drop(one);
        let msg = match (&url, &source) {
            (Some(u), _) if cfg.server_mode() => {
                let r = steam_fan_core::remote::require(&cfg)?;
                let body = serde_json::json!({ "url": u, "kind": format!("{:?}", g.kind), "group": group, "name": name, "version": version });
                let m = r.run("/add-url", body, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
                steam_fan_core::remote::refresh(&cfg, &mut db)?;
                m
            }
            (Some(u), _) => {
                ctx.status("downloading");
                let file = steam_fan_core::source::fetch(u, &ctx.cancel, &mut |p| ctx.progress(p))?;
                let m = place_on_shelf(&cfg, &ctx, &file, g.kind, &group, &name, &version, "");
                steam_fan_core::source::downloads_dir_clean();
                let m = m?;
                // the new version keeps its link for itself
                if let Some(v) = library::titles(db.games()?).into_iter().find(|x| x.id() == g.title_id()).and_then(|x| x.versions.into_iter().find(|v| v.version == steam_fan_core::shelf::safe_name(&version))) {
                    let mut own = steam_fan_core::own::info(&v);
                    own.download = u.clone();
                    steam_fan_core::own::save_info(&cfg, &v, &own)?;
                }
                m
            }
            (None, Some(src)) if cfg.server_mode() => {
                steam_fan_core::remote::import(&cfg, &mut db, &PathBuf::from(src), g.kind, &group, &name, &version, "", &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?
            }
            (None, Some(src)) => place_on_shelf(&cfg, &ctx, &PathBuf::from(src), g.kind, &group, &name, &version, "")?,
            (None, None) => unreachable!(),
        };
        Ok(msg)
    }))
}

/// Group or system names in use, for suggestions.
#[tauri::command]
async fn groups(app: State<'_, App>) -> Res<HashMap<String, Vec<String>>> {
    let cfg = cfg(&app);
    blocking(move || {
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        let d = db()?;
        // folders, empty ones and the ones inside folders too (Sonic/Classic)
        for f in folders::list(&d).unwrap_or_default() {
            out.entry(f.kind.prefix().to_string()).or_default().push(f.path);
        }
        for g in d.games().map_err(err)? {
            let key = g.kind.prefix().to_string();
            let name = if g.kind == Kind::Rom { g.system.clone() } else { g.rel.split('/').next().unwrap_or("").to_string() };
            let v = out.entry(key).or_default();
            if !v.contains(&name) {
                v.push(name);
            }
        }
        let roms = out.entry("rom".into()).or_default();
        for e in &cfg.emulators {
            if !roms.iter().any(|r| r.eq_ignore_ascii_case(&e.system)) {
                roms.push(e.system.clone());
            }
        }
        for v in out.values_mut() {
            v.sort_by_key(|s| s.to_lowercase());
        }
        Ok(out)
    })
    .await
}

// ---------------------------------------------------------------- settings

#[derive(Serialize)]
struct Key {
    masked: String,
    source: &'static str,
}

#[derive(Serialize)]
struct SettingsView {
    config: Config,
    config_path: String,
    secrets_path: String,
    keys: HashMap<&'static str, Key>,
    /// whether this PC holds a server token
    paired: bool,
    /// … of a guest: it only gets games
    guest: bool,
    steam: SteamHere,
    /// "linux", "windows" or "macos": some settings are only for one of them
    os: &'static str,
    /// the shelf as a folder on this PC, for who has no NAS
    own_shelf: String,
}

/// This PC's own Steam: what games start through.
#[derive(Serialize)]
struct SteamHere {
    found: bool,
    folder: String,
    /// who signed in last, "" when nobody did
    name: String,
    /// as text: a 64-bit number is too big for the window
    id: String,
}

fn steam_here(cfg: &Config) -> SteamHere {
    let root = cfg.steam_root();
    let who = steam::account(&root);
    SteamHere {
        found: steam::found(&root),
        folder: root.display().to_string(),
        name: who.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
        id: who.map(|a| a.id.to_string()).unwrap_or_default(),
    }
}

/// Try this PC's own Steam Web API key: how many games its account has.
#[tauri::command]
async fn steam_key_check(app: State<'_, App>) -> Res<usize> {
    let cfg = cfg(&app);
    blocking(move || steam_fan_core::webapi::owned_games(&cfg.steam_api_key(), &cfg.steam_id()).map(|g| g.len()).map_err(err)).await
}

#[tauri::command]
fn settings(app: State<'_, App>) -> SettingsView {
    let mut keys = HashMap::new();
    for k in [secrets::STEAMGRIDDB, secrets::STEAM_API, secrets::STEAM_ID] {
        keys.insert(k, Key { masked: secrets::masked(k), source: secrets::source(k) });
    }
    SettingsView {
        config: cfg(&app),
        config_path: Config::path().display().to_string(),
        secrets_path: secrets::path().display().to_string(),
        keys,
        paired: !secrets::get(steam_fan_core::remote::TOKEN).is_empty(),
        guest: cfg(&app).guest(),
        steam: steam_here(&cfg(&app)),
        os: std::env::consts::OS,
        own_shelf: steam_fan_core::config::own_shelf(),
    }
}

#[tauri::command]
async fn settings_save(app: State<'_, App>, config: Config) -> Res<()> {
    config.save().map_err(err)?;
    steam_fan_core::remote::forget();
    *app.cfg.lock().unwrap() = config.clone();
    blocking(move || config.start_shelf().map_err(err)).await
}

#[tauri::command]
fn secret_set(name: String, value: String) -> Res<()> {
    if ![secrets::STEAMGRIDDB, secrets::STEAM_API, secrets::STEAM_ID].contains(&name.as_str()) {
        return Err("unknown key".into());
    }
    secrets::set(&name, &value).map_err(err)
}

// ---------------------------------------------------------------- appearance

/// The look is kept in theme.json, apart from the settings: a broken theme can't stop the app.
fn theme_path() -> PathBuf {
    Config::path().with_file_name("theme.json")
}

#[derive(Serialize)]
struct ThemeFile {
    json: String,
    /// started with --default-theme: the saved look isn't used this time
    forced_default: bool,
    path: String,
    /// a look from before the last change, for Undo
    previous: String,
}

#[tauri::command]
fn theme_load() -> ThemeFile {
    let path = theme_path();
    ThemeFile {
        json: std::fs::read_to_string(&path).unwrap_or_default(),
        forced_default: std::env::args().any(|a| a == "--default-theme"),
        path: path.display().to_string(),
        previous: std::fs::read_to_string(path.with_file_name("theme.previous.json")).unwrap_or_default(),
    }
}

/// Save the look; the one it replaces is kept as theme.previous.json.
#[tauri::command]
fn theme_save(json: String) -> Res<()> {
    serde_json::from_str::<serde_json::Value>(&json).map_err(err)?;
    let path = theme_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    if let Ok(old) = std::fs::read_to_string(&path) {
        if old != json {
            let _ = std::fs::write(path.with_file_name("theme.previous.json"), old);
        }
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &json).map_err(err)?;
    std::fs::rename(&tmp, &path).map_err(err)
}

// ---------------------------------------------------------------- emulators

#[derive(Serialize)]
struct EmuDefView {
    id: &'static str,
    name: &'static str,
    systems: Vec<&'static str>,
    extensions: Vec<&'static str>,
    page: &'static str,
    /// systems it has a build for, and those of them downloadable from GitHub
    builds: Vec<&'static str>,
    github: Vec<&'static str>,
    /// systems with a line of test builds too, and its name (Ryujinx's "canary")
    preview: Vec<(&'static str, &'static str)>,
    installed: Vec<&'static str>,
    installed_here: bool,
    args: Vec<&'static str>,
}

#[derive(Serialize)]
struct EmulatorsInfo {
    catalog: Vec<EmuDefView>,
    on_shelf: Vec<steam_fan_core::emulators::OnShelf>,
    os: &'static str,
    server: bool,
}

/// The emulators on the shelf; a guest's own go before them.
fn emulators_there(cfg: &Config) -> anyhow::Result<Vec<steam_fan_core::emulators::OnShelf>> {
    use steam_fan_core::emulators as emu;
    if !cfg.server_mode() {
        return Ok(if cfg.shelf_online() { emu::on_shelf(cfg) } else { vec![] });
    }
    let theirs = steam_fan_core::remote::emulators_on_server(cfg);
    if !cfg.guest() {
        return theirs;
    }
    let mut all = emu::on_shelf(&cfg.mine());
    match theirs {
        Ok(t) => {
            for e in t {
                match all.iter_mut().find(|m| m.id == e.id && m.os == e.os) {
                    Some(own) => own.shelfs = e.version,
                    None => all.push(e),
                }
            }
        }
        Err(e) if all.is_empty() => return Err(e),
        Err(_) => {}
    }
    Ok(all)
}

#[tauri::command]
async fn emulators_info(app: State<'_, App>) -> Res<EmulatorsInfo> {
    let cfg = cfg(&app);
    blocking(move || {
        use steam_fan_core::emulators as emu;
        let server = cfg.server_mode();
        let on_shelf = emulators_there(&cfg).unwrap_or_default();
        let path = std::env::var_os("PATH").unwrap_or_default();
        let here = |c: &str| std::env::split_paths(&path).any(|d| d.join(c).is_file());
        Ok(EmulatorsInfo {
            catalog: emu::CATALOG
                .iter()
                .map(|d| EmuDefView {
                    id: d.id,
                    name: d.name,
                    systems: d.systems.to_vec(),
                    extensions: d.extensions.to_vec(),
                    page: d.page,
                    builds: d.builds.iter().map(|b| b.os).collect(),
                    github: d.builds.iter().filter(|b| !b.repo.is_empty()).map(|b| b.os).collect(),
                    preview: d.builds.iter().filter_map(|b| b.preview.map(|(n, _)| (b.os, n))).collect(),
                    installed: d.installed.to_vec(),
                    installed_here: d.installed.iter().any(|c| here(c)),
                    args: d.args.to_vec(),
                })
                .collect(),
            on_shelf,
            os: emu::this_os(),
            server,
        })
    })
    .await
}

/// Download the newest release of an emulator for a system onto the shelf.
#[tauri::command]
/// `channel`: its line of test builds (Ryujinx's "canary") instead of its releases.
fn emulator_get(handle: tauri::AppHandle, app: State<'_, App>, id: String, os: String, channel: Option<String>) -> Res<u64> {
    let cfg = cfg(&app);
    let d = steam_fan_core::emulators::def(&id).ok_or("no such emulator")?;
    let what = match &channel {
        Some(c) => format!("Getting {} {c} for {os}", d.name),
        None => format!("Getting {} for {os}", d.name),
    };
    Ok(app.jobs.start(&handle, &what, On::heavy("emulator", None), move |ctx: Ctx| {
        let ch = channel.as_deref();
        if cfg.server_mode() && !cfg.guest() {
            steam_fan_core::remote::emulator_get(&cfg, d.id, &os, ch, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))
        } else {
            steam_fan_core::emulators::get(&cfg.writable(), d, &os, ch, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))
        }
    }))
}

/// A guest: the shelf's emulator again, in place of its own.
#[tauri::command]
async fn emulator_use_shelfs(app: State<'_, App>, id: String) -> Res<String> {
    let cfg = cfg(&app);
    blocking(move || {
        let d = steam_fan_core::emulators::def(&id).ok_or("no such emulator")?;
        steam_fan_core::emulators::use_shelfs(&cfg, d).map_err(err)
    })
    .await
}

/// Whether there are newer releases of the emulators on the shelf (asked at most once a day;
/// `again`: now).
#[tauri::command]
async fn emulator_newest(app: State<'_, App>, again: bool) -> Res<Vec<steam_fan_core::emulators::Newest>> {
    let cfg = cfg(&app);
    blocking(move || {
        use steam_fan_core::emulators as emu;
        Ok(emu::newest(&emulators_there(&cfg).map_err(err)?, again))
    })
    .await
}

/// Put an emulator on the shelf from a file or folder on this PC.
#[tauri::command]
fn emulator_add(handle: tauri::AppHandle, app: State<'_, App>, id: String, os: String, path: String) -> Res<u64> {
    let cfg = cfg(&app);
    let d = steam_fan_core::emulators::def(&id).ok_or("no such emulator")?;
    Ok(app.jobs.start(&handle, &format!("Putting {} for {os} {}", d.name, cfg.put_where()), On::heavy("emulator", None), move |ctx: Ctx| {
        let src = PathBuf::from(&path);
        if cfg.server_mode() && !cfg.guest() {
            steam_fan_core::remote::emulator_upload(&cfg, d.id, &os, &src, None, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))
        } else {
            steam_fan_core::emulators::place(&cfg.writable(), d, &os, &src, "by hand", &ctx.cancel, &mut |p| ctx.progress(p))?;
            Ok(format!("{} for {os} is {}", d.name, cfg.put_where()))
        }
    }))
}

/// Keys, firmware and BIOS files the emulators on the shelf have (and need).
#[tauri::command]
async fn emulator_system(app: State<'_, App>) -> Res<Vec<steam_fan_core::system_files::Have>> {
    let cfg = cfg(&app);
    blocking(move || {
        use steam_fan_core::system_files;
        if cfg.guest() {
            let theirs = steam_fan_core::remote::system_files_on_server(&cfg).unwrap_or_default();
            Ok(system_files::on_this_pc(system_files::with_mine(&cfg, theirs)))
        } else if cfg.server_mode() {
            steam_fan_core::remote::system_files_on_server(&cfg).map(system_files::on_this_pc).map_err(|e| format!("{e:#}"))
        } else if cfg.shelf_online() {
            Ok(system_files::on_this_pc(system_files::state(&cfg)))
        } else {
            Err("the shelf isn't reachable".to_string())
        }
    })
    .await
}

/// Put keys, a firmware or a BIOS you picked (a file, an archive or a folder) in place for an emulator, on the shelf.
#[tauri::command]
fn emulator_system_add(handle: tauri::AppHandle, app: State<'_, App>, id: String, kind: String, path: String) -> Res<u64> {
    let cfg = cfg(&app);
    let d = steam_fan_core::emulators::def(&id).ok_or("no such emulator")?;
    let n = steam_fan_core::system_files::need(&id, &kind).ok_or("that emulator doesn't need it")?;
    Ok(app.jobs.start(&handle, &format!("Adding {}'s {}", d.name, n.in_text()), On::heavy("emulator", None), move |ctx: Ctx| {
        let src = PathBuf::from(&path);
        // RPCS3 installs its firmware itself, on this PC
        if steam_fan_core::system_files::installed_by_emulator(d.id, n.kind) {
            steam_fan_core::system_files::install_ps3_firmware(&cfg, &src, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))
        } else if cfg.server_mode() && !cfg.guest() {
            steam_fan_core::remote::system_file_upload(&cfg, d.id, n.kind, &src, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))
        } else {
            steam_fan_core::system_files::add(&cfg.writable(), d.id, n.kind, &src, &ctx.cancel)
        }
    }))
}

// ---------------------------------------------------------------- skins

/// Skins: folders with a `skin.json` (name, colors, layout, icons), an optional `style.css`,
/// and any pictures, icons or fonts they use. Kept beside the settings, one folder per skin.
fn skins_dir() -> PathBuf {
    Config::path().with_file_name("skins")
}

/// A skin folder's name: letters, digits, spaces, `-` and `_` only.
fn skin_id(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '-' }).collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "skin".into() } else { s.chars().take(60).collect() }
}

#[derive(Serialize)]
struct SkinInfo {
    id: String,
    name: String,
    author: String,
    description: String,
}

#[tauri::command]
fn skins_list() -> Vec<SkinInfo> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(skins_dir()) {
        for e in rd.flatten().filter(|e| e.path().join("skin.json").is_file()) {
            let id = e.file_name().to_string_lossy().into_owned();
            let v: serde_json::Value = std::fs::read_to_string(e.path().join("skin.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            out.push(SkinInfo { name: if text("name").is_empty() { id.clone() } else { text("name") }, author: text("author"), description: text("description"), id });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

#[derive(Serialize)]
struct SkinFile {
    json: String,
    css: String,
    /// where its files are served from: `url(...)` in its CSS and icon files are relative to it
    base: String,
}

#[tauri::command]
fn skin_load(id: String) -> Res<SkinFile> {
    let dir = skins_dir().join(skin_id(&id));
    let json = std::fs::read_to_string(dir.join("skin.json")).map_err(|e| format!("skin {id}: {e}"))?;
    serde_json::from_str::<serde_json::Value>(&json).map_err(|e| format!("skin {id}: skin.json isn't valid: {e}"))?;
    Ok(SkinFile { json, css: std::fs::read_to_string(dir.join("style.css")).unwrap_or_default(), base: format!("{ART}/skin/{}", encode(&skin_id(&id))) })
}

/// Install a skin from a folder or a zip. Returns its id.
#[tauri::command]
async fn skin_install(path: String) -> Res<String> {
    blocking(move || {
        let src = PathBuf::from(&path);
        let tmp;
        // a zip: unpack, then find the folder that holds skin.json
        let root = if src.is_file() {
            tmp = std::env::temp_dir().join(format!("steam-fan-skin-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp);
            let f = std::fs::File::open(&src).map_err(err)?;
            zip::ZipArchive::new(f).map_err(|e| format!("not a zip: {e}"))?.extract(&tmp).map_err(err)?;
            tmp.clone()
        } else {
            src.clone()
        };
        let found = walkdir_find(&root, "skin.json", 3).ok_or("no skin.json in it")?;
        let from = found.parent().unwrap().to_path_buf();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&found).map_err(err)?).map_err(|e| format!("skin.json isn't valid: {e}"))?;
        let name = v.get("name").and_then(|x| x.as_str()).map(str::to_string).unwrap_or_else(|| from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let id = skin_id(&name);
        let dst = skins_dir().join(&id);
        let _ = std::fs::remove_dir_all(&dst);
        copy_dir(&from, &dst).map_err(err)?;
        if src.is_file() {
            let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("steam-fan-skin-{}", std::process::id())));
        }
        Ok(id)
    })
    .await
}

fn walkdir_find(dir: &std::path::Path, name: &str, depth: u32) -> Option<PathBuf> {
    if dir.join(name).is_file() {
        return Some(dir.join(name));
    }
    if depth == 0 {
        return None;
    }
    std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.path().is_dir()).find_map(|e| walkdir_find(&e.path(), name, depth - 1))
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (s, d) = (e.path(), to.join(e.file_name()));
        if s.is_dir() {
            copy_dir(&s, &d)?;
        } else {
            std::fs::copy(&s, &d)?;
        }
    }
    Ok(())
}

/// Save the current look as a skin of your own (to edit further, or to share). Returns its id.
#[tauri::command]
fn skin_export(name: String, json: String, css: String) -> Res<String> {
    serde_json::from_str::<serde_json::Value>(&json).map_err(err)?;
    let id = skin_id(&name);
    let dir = skins_dir().join(&id);
    std::fs::create_dir_all(dir.join("icons")).map_err(err)?;
    std::fs::write(dir.join("skin.json"), json).map_err(err)?;
    std::fs::write(dir.join("style.css"), css).map_err(err)?;
    Ok(id)
}

/// The skins folder (made if needed), to open it.
#[tauri::command]
fn skins_folder() -> Res<String> {
    let d = skins_dir();
    std::fs::create_dir_all(&d).map_err(err)?;
    Ok(d.display().to_string())
}

#[tauri::command]
fn skin_remove(id: String) -> Res<()> {
    let d = skins_dir().join(skin_id(&id));
    if d.join("skin.json").is_file() {
        std::fs::remove_dir_all(d).map_err(err)?;
    }
    Ok(())
}

/// A file of a skin, for the window: `skin/<id>/<path>`.
fn serve_skin(rest: &str) -> Option<(Vec<u8>, &'static str)> {
    let rest = decode(rest);
    let (id, file) = rest.split_once('/')?;
    if file.split('/').any(|p| p == ".." || p.is_empty() || p.starts_with('.')) || file.contains('\\') {
        return None;
    }
    let p = skins_dir().join(skin_id(id)).join(file);
    let mime = match p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref() {
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("css") => "text/css",
        _ => return None,
    };
    Some((std::fs::read(p).ok()?, mime))
}

/// Pair this PC with a Steam-Fan-Server using the code `steam-fan-server pair` shows.
/// The address is added to the server list.
#[tauri::command]
async fn server_pair(app: State<'_, App>, url: String, code: String) -> Res<Vec<String>> {
    let url = url.trim().trim_end_matches('/').to_string();
    let u = url.clone();
    blocking(move || steam_fan_core::remote::pair(&u, code.trim(), &steam_fan_core::remote::device_name()).map_err(err)).await?;
    let mut c = cfg(&app);
    if !c.servers.contains(&url) {
        c.servers.insert(0, url);
    }
    c.save().map_err(err)?;
    steam_fan_core::remote::forget();
    let list = c.servers.clone();
    *app.cfg.lock().unwrap() = c;
    Ok(list)
}

/// The guest code, and the PCs that came in with it.
#[tauri::command]
async fn guests(app: State<'_, App>) -> Res<steam_fan_core::remote::Guests> {
    let cfg = cfg(&app);
    blocking(move || steam_fan_core::remote::guests(&cfg).map_err(err)).await
}

#[tauri::command]
async fn guests_change(app: State<'_, App>, change: steam_fan_core::remote::GuestsChange) -> Res<steam_fan_core::remote::Guests> {
    let cfg = cfg(&app);
    blocking(move || steam_fan_core::remote::guests_change(&cfg, &change).map_err(err)).await
}

/// Steam-Fan-Servers on the home network.
#[tauri::command]
async fn server_discover() -> Res<Vec<String>> {
    blocking(|| Ok(steam_fan_core::remote::discover())).await
}

/// The server's program and the one this PC can send it (Settings: Update server).
#[tauri::command]
async fn server_builds(app: State<'_, App>) -> Res<steam_fan_core::remote::Builds> {
    let cfg = cfg(&app);
    blocking(move || Ok(steam_fan_core::remote::builds(&cfg))).await
}

/// Send this PC's server program to the server, which starts it in place of its own.
#[tauri::command]
async fn server_update(app: State<'_, App>) -> Res<steam_fan_core::remote::Build> {
    let cfg = cfg(&app);
    blocking(move || {
        let db = db()?;
        let b = steam_fan_core::remote::update_server(&cfg, &mut |_| {}, &mut |_| {}).map_err(err)?;
        db.log("", &format!("Steam-Fan-Server updated from this PC (code {})", b.stamp));
        Ok(b)
    })
    .await
}

/// Whether a server address answers.
#[tauri::command]
async fn server_reachable(url: String) -> Res<bool> {
    blocking(move || {
        Ok(steam_fan_core::remote::answers(&url))
    })
    .await
}

#[tauri::command]
fn shelf_reachable(path: String) -> bool {
    steam_fan_core::config::folder_answers(&steam_fan_core::config::expand(&path))
}

// ---------------------------------------------------------------- desktop

#[tauri::command]
fn open(target: String) {
    steam_fan_core::platform::open(&target);
}

/// Start a game: through Steam, or by itself where there's no Steam (or when asked to, `direct`).
/// False: Steam is there but doesn't have it yet (see `play_adding`).
#[tauri::command]
fn play(app: tauri::AppHandle, id: String, direct: Option<bool>) -> Res<bool> {
    let g = find(&id)?;
    let cfg = Config::load().map_err(err)?;
    let url = if g.kind == Kind::Steam {
        // Steam starts its own games without Steam-Fan: noted here, for "Played lately"
        if let Ok(db) = db() {
            db.log(&g.id, "started");
        }
        tray::refresh(&app);
        format!("steam://rungameid/{}", g.appid)
    } else {
        let how = if direct == Some(true) { How::Direct } else { into_steam::how(&cfg, &steam_ids(&cfg), &g, steam_fan_core::platform::WINDOWS) };
        match how {
            How::Steam(appid) => steam::run_url(appid),
            How::Add => return Ok(false),
            How::Direct => {
                into_steam::start_directly(&cfg, &g).map_err(err)?;
                return Ok(true);
            }
        }
    };
    steam_fan_core::platform::ask_steam(&cfg, &url).map_err(err)?;
    Ok(true)
}

#[tauri::command]
fn human(bytes: u64) -> String {
    transfer::human(bytes)
}

/// A picture file as the window gets it.
fn picture_reply(p: &std::path::Path) -> Option<(Vec<u8>, &'static str)> {
    let body = std::fs::read(p).ok()?;
    let mime = match p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "image/png",
    };
    Some((body, mime))
}

/// Pictures for the interface: `art://localhost/<game id>/<cover|hero|logo|icon|wide|shot:<name>>`,
/// `?size=thumb` for a small one. What's cached on this PC is shown at once, as a
/// window-sized copy (the originals can be 25 MB); the server is asked only for what isn't.
fn serve_art(cfg: &Config, req: &tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Cow<'static, [u8]>> {
    let path = req.uri().path().trim_start_matches('/');
    let reply = |status: u16, mime: &str, body: Vec<u8>| {
        tauri::http::Response::builder()
            .status(status)
            .header("Content-Type", mime)
            // (one that couldn't be fetched is asked for again the next time)
            .header("Cache-Control", if status == 200 { "max-age=31536000" } else { "no-store" })
            .header("Access-Control-Allow-Origin", "*")
            .body(Cow::Owned(body))
            .unwrap()
    };
    if let Some(rest) = path.strip_prefix("skin/") {
        return match serve_skin(rest) {
            // skin files change while someone works on a skin: always fresh
            Some((body, mime)) => tauri::http::Response::builder().status(200).header("Content-Type", mime).header("Cache-Control", "no-cache").header("Access-Control-Allow-Origin", "*").body(Cow::Owned(body)).unwrap(),
            None => reply(404, "text/plain", vec![]),
        };
    }
    let query = |k: &str| req.uri().query().and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix(k).and_then(|v| v.strip_prefix('='))).map(decode));
    let thumb = query("size").as_deref() == Some("thumb") || path.ends_with("/cover-thumb");
    // (Steam's own pictures are small already; its folder is left as it is)
    let steams = steam_store::steams_own(cfg);
    let shown = |p: std::path::PathBuf, art: Option<Art>| if p.starts_with(&steams) { p } else { artwork::view_copy(&p, artwork::view_size(art, thumb)) };
    // a picture on a web page: fetched once, kept on this PC (using it later doesn't fetch it again)
    if path == "page-picture" {
        let url = query("url").unwrap_or_default();
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return reply(400, "text/plain", vec![]);
        }
        return match artwork::page_picture(&url).ok().and_then(|p| picture_reply(&shown(p, None))) {
            Some((body, mime)) => reply(200, mime, body),
            None => reply(404, "text/plain", vec![]),
        };
    }
    // a picture file on this PC (one picked to upload, shown to choose the part to use): as it is
    if path == "local-file" {
        let p = PathBuf::from(query("path").unwrap_or_default());
        let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if !["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "tga"].contains(&ext.as_str()) || !p.is_file() {
            return reply(404, "text/plain", vec![]);
        }
        return match std::fs::read(&p) {
            Ok(body) => reply(200, if ext == "png" { "image/png" } else if ext == "webp" { "image/webp" } else { "image/jpeg" }, body),
            Err(_) => reply(404, "text/plain", vec![]),
        };
    }
    let Some((id, kind)) = path.rsplit_once('/') else { return reply(400, "text/plain", vec![]) };
    let kind = decode(kind);
    let tid = decode(id);
    if kind.strip_prefix("shot:").map_or(false, |n| n.contains('/') || n.contains('\\') || n.starts_with('.')) {
        return reply(400, "text/plain", vec![]);
    }
    let own = query("own");
    let (file, art) = if kind == "cover-thumb" && own.is_none() {
        let stub = stub_game(&tid);
        let mut small = None;
        if !cfg.servers.is_empty() {
            small = steam_fan_core::remote::small_cover(cfg, &stub);
            if small.is_none() {
                let _ = steam_fan_core::remote::fetch_one(cfg, &stub, Art::Cover);
            }
        }
        (small.or_else(|| artwork::thumb(&stub)).or_else(|| steam_store::picture(cfg, steam_store::appid(&tid)?, Art::Cover)), Some(Art::Cover))
    } else {
        original_picture(cfg, &tid, &kind, own.as_deref())
    };
    match file.and_then(|p| picture_reply(&shown(p, art))) {
        Some((body, mime)) => reply(200, mime, body),
        None => reply(404, "text/plain", vec![]),
    }
}

/// A game known only by its id: enough to find its pictures on this PC.
fn stub_game(id: &str) -> Game {
    Game {
        id: id.to_string(),
        kind: Kind::Fan,
        rel: String::new(),
        system: String::new(),
        name: String::new(),
        version: String::new(),
        group: String::new(),
        program: String::new(),
        platform: Platform::Windows,
        appid: 0,
        buildid: String::new(),
        installdir: String::new(),
        size: 0,
        built: 0,
        packed: false,
    }
}

/// The full picture behind an `art://` address: a game's (`own` None) or a version's own
/// (`own`: its folder) cover, banner, logo, icon or screenshot (`shot:<name>`). With a server,
/// one this PC doesn't have yet is fetched from it first.
fn original_picture(cfg: &Config, tid: &str, kind: &str, own: Option<&str>) -> (Option<PathBuf>, Option<Art>) {
    let version = |folder: &str| -> Option<Game> {
        let vid = format!("{tid}/{folder}");
        db().and_then(|d| d.games().map_err(err)).ok()?.into_iter().find(|g| g.id == vid)
    };
    if let Some(folder) = own {
        if let Some(name) = kind.strip_prefix("shot:") {
            let home = steam_fan_core::own::cache_for(tid, folder);
            if let Some(mine) = steam_fan_core::mine::shot(&home, name) {
                return (Some(mine), None);
            }
            let cached = home.join("screenshots").join(name);
            if !cached.is_file() && !cfg.servers.is_empty() {
                if let Some(v) = version(folder) {
                    let _ = steam_fan_core::remote::shot(cfg, artwork::Shots::Version(&v), name);
                }
            }
            return (cached.is_file().then_some(cached), None);
        }
        let a = Art::parse(kind.trim_end_matches("-thumb"));
        let look = || a.and_then(|a| artwork::shown_in(&steam_fan_core::own::cache_for(tid, folder), a));
        let mut file = look();
        if file.is_none() && cfg.server_mode() {
            if let Some(v) = version(folder) {
                let _ = steam_fan_core::own::fetch(cfg, &v);
                file = look();
            }
        }
        return (file, a);
    }
    let stub = stub_game(tid);
    // With servers set up, the server is asked only for what this PC doesn't have yet
    // (no "is the server there?" check for a picture that's cached).
    let with_server = !cfg.servers.is_empty();
    if let Some(name) = kind.strip_prefix("shot:") {
        let cached = artwork::cache_dir(&stub).join("screenshots").join(name);
        if with_server && !cached.is_file() && artwork::screenshots(&stub).iter().any(|p| p == &cached) {
            let _ = steam_fan_core::remote::screenshot(cfg, &stub, name);
        }
        return (artwork::screenshots(&stub).into_iter().find(|p| p.file_name().map_or(false, |f| f.to_string_lossy() == name)), None);
    }
    let a = Art::parse(kind);
    if let (true, Some(a)) = (with_server, a) {
        let _ = steam_fan_core::remote::fetch_one(cfg, &stub, a);
    }
    // nothing chosen for a Steam game: Steam's own
    (a.and_then(|a| artwork::local(&stub, a).or_else(|| steam_store::picture(cfg, steam_store::appid(tid)?, a))), a)
}

/// The bytes of a picture to use: an `art://` address (a picture already on this PC: a
/// screenshot, another version's cover, one kept from a web page, a file) or a web address
/// (fetched, unless it was kept from a web page). `crop`: only the part chosen.
fn picture_bytes(cfg: &Config, url: &str, crop: Option<artwork::Crop>) -> Res<Vec<u8>> {
    let bytes = if let Some(rest) = url.strip_prefix(ART).and_then(|r| r.strip_prefix('/')) {
        let (path, q) = rest.split_once('?').unwrap_or((rest, ""));
        let query = |k: &str| q.split('&').find_map(|kv| kv.strip_prefix(k).and_then(|v| v.strip_prefix('='))).map(decode);
        let file = match path {
            "page-picture" => artwork::page_picture(&query("url").unwrap_or_default()).map_err(err)?,
            "local-file" => PathBuf::from(query("path").unwrap_or_default()),
            _ => {
                let (id, kind) = path.rsplit_once('/').ok_or("not a picture address")?;
                original_picture(cfg, &decode(id), &decode(kind), query("own").as_deref()).0.ok_or("that picture isn't on this PC any more")?
            }
        };
        std::fs::read(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?
    } else {
        artwork::download(url).map_err(err)?
    };
    match crop {
        Some(c) => artwork::crop(&bytes, c).map_err(err),
        None => Ok(bytes),
    }
}

/// What changes the shelf itself, or shows how it's kept. On a guest's PC the window doesn't offer
/// these; asked for anyway, they end here, before anything is done on this PC. (The server refuses
/// a guest whatever its Steam-Fan asks.) Everything else a guest does too, on its own PC only:
/// pictures, texts, collections, names, mods, earlier saves, emulators (`mine`, `Config::mine`).
const NOT_FOR_GUESTS: &[&str] = &[
    "archive_upload", "import_place", "add_version", "place_make_real", "relocate", "relocate_title", "make_versions",
    "folder_make", "folder_rename", "folder_left", "folder_delete", "set_separate", "redownload", "check_update", "own_update_check", "own_update", "own_update_undo",
    "kept_add", "kept_sort", "kept_remove", "recomp_send", "programs_look", "programs_add", "programs_remove", "server_update", "trash_remove", "guests", "guests_change",
];

type Handler = dyn Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync;

fn for_guests_too(handler: impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static) -> Box<Handler> {
    Box::new(move |invoke| {
        if NOT_FOR_GUESTS.contains(&invoke.message.command()) && invoke.message.webview_ref().state::<App>().cfg.lock().unwrap().guest() {
            invoke.resolver.reject(steam_fan_core::remote::GUEST_NO);
            return true;
        }
        handler(invoke)
    })
}

fn main() {
    let arg = |a: &str| std::env::args().any(|x| x == a);
    // an update asks this of the new program before it takes the old one's place
    if arg("--version") {
        println!("steam-fan-app {}", steam_fan_core::app_update::VERSION);
        return;
    }
    let hidden = arg(steam_fan_core::app_update::HIDDEN);
    updates::wait_for_the_old_one();
    // already running (in the tray): that one comes forward
    if tray::one::already_running() {
        return;
    }
    let cfg = Config::load().unwrap_or_default();
    if updates::at_start(&cfg, hidden) {
        return;
    }
    let mut context = tauri::generate_context!();
    if hidden {
        // it was in the tray before the update: the window waits there
        context.config_mut().app.windows.iter_mut().for_each(|w| w.visible = false);
    }
    // changes made while the shelf is away are kept here and sent when it's back
    steam_fan_core::pending::enable();
    // whether the shelf is there: remembered, asked again now and then in the background
    steam_fan_core::reach::enable();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("art", |ctx, req, responder| {
            // off the window's thread: fetching from the server can take a moment
            let cfg = ctx.app_handle().state::<App>().cfg.lock().unwrap().clone();
            std::thread::spawn(move || responder.respond(serve_art(&cfg, &req)));
        })
        .manage(App { cfg: Mutex::new(cfg), jobs: Jobs::default() })
        .invoke_handler(for_guests_too(tauri::generate_handler![
            library, status, shelf_check, details, store_look, jobs, job_cancel, refresh, sync_steam, install, remove, archive_upload,
            refresh_art, art_search, art_options, art_set_url, art_set_file, art_remove, import_inspect,
            import_place, add_version, place_set, place_make_real, tags_set, detailed_log_set, groups, info_save, mine_reset, screenshots_add, screenshot_remove, screenshots_adopt, relocate, relocate_title, rename, make_versions, folder_make, folder_rename, folder_left, folder_delete, set_version, set_newest, set_separate, sync_steam_restart, play_adding, verify, redownload, check_update, own_updater, own_update_check, own_update, own_update_undo, mods_list, mod_add, mod_remove, mod_back, save_list, save_back, kept_list, kept_add, kept_get, kept_sort, kept_remove, extras_look, extras_get, recomp_look, recomp_send, programs_look, programs_add, programs_remove, page_images, screenshots_add_urls, settings, settings_save, secret_set, steam_key_check, shelf_reachable, server_pair, server_reachable, server_discover, server_builds, server_update, art_here, theme_load, theme_save, emulators_info, emulator_get, emulator_newest,
            emulator_system,
            emulator_system_add, emulator_add, emulator_use_shelfs, trash_remove, trash_list, trash_restore, trash_delete, skins_list, skin_load, skin_install, skin_export, skins_folder, skin_remove, open, play, human, guests, guests_change,
            updates::app_update, updates::app_update_look, updates::app_update_restart, updates::app_update_auto
        ]))
        .setup(move |app| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_title("Steam-Fan");
            }
            tray::start(app.handle());
            tray::one::listen(app.handle().clone());
            app.state::<App>().jobs.follow(app.handle().clone());
            watch_shelf(app.handle().clone());
            watch_store(app.handle().clone());
            updates::watch(app.handle().clone());
            // no tray icon to open it from: then it shows after all
            if hidden && !tray::present(app.handle()) {
                tray::show(app.handle());
            }
            Ok(())
        })
        // closing the window keeps Steam-Fan in the tray, as Steam does (Quit is in the tray's menu).
        // Without a tray icon there'd be no way back: then it quits
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                if w.label() == "main" && tray::present(w.app_handle()) {
                    api.prevent_close();
                    tray::hidden(w.app_handle());
                }
            }
        })
        .build(context)
        .expect("cannot start the Steam-Fan window")
        .run(|app, e| match e {
            tauri::RunEvent::Exit => tray::one::forget(),
            // macOS: the Dock icon clicked while the window is hidden
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => tray::show(app),
            _ => {
                let _ = app;
            }
        });
}
