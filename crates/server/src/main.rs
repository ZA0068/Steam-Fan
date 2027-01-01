//! Steam-Fan-Server: the shelf as a service.
//!
//! Runs in Docker on the NAS next to the games. It owns the catalog, downloads games
//! (direct links, Google Drive, Dropbox, MEGA), checks their links for updates,
//! keeps checksums and versions, finds artwork, and streams game files to the PCs.
//! The PC app only asks.
//!
//! ```text
//! steam-fan-server            run the server (the default)
//! steam-fan-server pair       print a 6-digit code to pair a PC (valid 10 minutes)
//! steam-fan-server guest      print the guest code: PCs paired with it only get games
//!                             (`guest new`: another code, `guest off`: none)
//! steam-fan-server devices    list paired PCs
//! steam-fan-server revoke N   unpair the PC named N
//! steam-fan-server build-info  what this program is (JSON: version, code stamp, build time)
//! ```
//!
//! Settings come from environment variables (see `docker/compose.yaml`).

mod auth;
mod guests;
mod jobs;
mod selfupdate;
mod updates;

use anyhow::{bail, Context, Result};
use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Query, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Extension, Json, Router,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use steam_fan_core::artwork::{self, Art, Info};
use steam_fan_core::programs::{self, System};
use steam_fan_core::{emulators, extras, folders, game_files, game_updater, import, integrity, kept, launch, library, mods, recomps, save_history, source, trash, Config, Db, Game, Kind};
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;
use tower_http::services::ServeFile;

const VERSION: &str = env!("CARGO_PKG_VERSION");

// ---------------------------------------------------------------- settings

fn env(name: &str, default: &str) -> String {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| default.to_string())
}

struct Settings {
    port: u16,
    /// Read the shelf for new or changed games this often (0: only on request).
    scan_minutes: u64,
    /// Ask download links for updates this often (0: only on request).
    update_hours: u64,
    /// Download changed games by themselves (replacing the shelf copy) instead of only reporting them.
    auto_update: bool,
}

/// The data folder holds the database, artwork cache, downloads in progress and paired devices.
/// Steam-Fan's core keeps those in the XDG folders, so they all point into it.
fn setup() -> (Config, Settings, PathBuf) {
    let data = PathBuf::from(env("SF_DATA", "/data"));
    let _ = std::fs::create_dir_all(&data);
    for (var, sub) in [("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "share"), ("XDG_CACHE_HOME", "cache"), ("TMPDIR", "tmp")] {
        let p = data.join(sub);
        let _ = std::fs::create_dir_all(&p);
        // no threads run yet
        std::env::set_var(var, p);
    }
    std::env::set_var("HOME", &data);
    let mut cfg = Config::load().unwrap_or_else(|e| {
        eprintln!("config.toml: {e:#}; using defaults");
        Config::default()
    });
    cfg.shelf = env("SF_SHELF", "/shelf");
    let s = Settings {
        port: env("SF_PORT", "8484").parse().unwrap_or(8484),
        scan_minutes: env("SF_SCAN_MINUTES", "15").parse().unwrap_or(15),
        update_hours: env("SF_UPDATE_HOURS", "12").parse().unwrap_or(12),
        auto_update: env("SF_AUTO_UPDATE", "off").eq_ignore_ascii_case("replace"),
    };
    (cfg, s, data)
}

// ---------------------------------------------------------------- state and errors

#[derive(Clone)]
struct App {
    cfg: Arc<Config>,
    jobs: Arc<jobs::Jobs>,
    updates: Arc<updates::Updates>,
    auth: Arc<auth::Auth>,
    data: Arc<PathBuf>,
}

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        // in the container's log (Container Manager > steam-fan-server > Log), for when a PC only sees a cut connection
        if self.0 != StatusCode::UNAUTHORIZED {
            eprintln!("{} refused: {}", self.0.as_u16(), self.1);
        }
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        let msg = format!("{e:#}");
        let code = if msg.contains("is not in the library") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST };
        ApiError(code, msg)
    }
}

type Res<T> = std::result::Result<T, ApiError>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Res<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(ApiError::from)
}

fn find(cfg: &Config, id: &str) -> Result<Game> {
    let mut db = Db::open_default()?;
    launch::find_game(cfg, &mut db, id)
}

fn parse_kind(s: &str) -> Result<Kind> {
    Ok(match s.to_lowercase().replace(['-', '_', ' '], "").as_str() {
        "fan" | "fangame" | "fangames" => Kind::Fan,
        "nonsteam" => Kind::NonSteam,
        "recomp" | "recomps" => Kind::Recomp,
        "rom" | "roms" => Kind::Rom,
        _ => bail!("kind must be fan, nonsteam, recomp or rom"),
    })
}

fn parse_art(s: &str) -> Result<Art> {
    serde_json::from_value(serde_json::Value::String(s.to_lowercase())).context("picture kind must be cover, hero, logo, icon or wide")
}

// ---------------------------------------------------------------- auth

fn token_of(req: &Request) -> String {
    if let Some(v) = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        return v.strip_prefix("Bearer ").unwrap_or(v).trim().to_string();
    }
    // picture links in a web page can't send headers
    req.uri()
        .query()
        .unwrap_or("")
        .split('&')
        .find_map(|kv| kv.strip_prefix("token="))
        .unwrap_or("")
        .to_string()
}

async fn require_token(State(app): State<App>, mut req: Request, next: Next) -> Response {
    let tok = token_of(&req);
    let auth = app.auth.clone();
    let ok = tokio::task::spawn_blocking(move || auth.check(&tok).map(|w| (w.guest.then(|| auth.guests()), w))).await.ok().flatten();
    let Some((guest, who)) = ok else {
        return ApiError(StatusCode::UNAUTHORIZED, "not paired: pair this PC with the server first".into()).into_response();
    };
    // a guest: only what's on its list
    if let Some(g) = guest {
        #[derive(Deserialize)]
        struct Id {
            #[serde(default)]
            id: String,
        }
        let id = match Query::<Id>::try_from_uri(req.uri()) {
            Ok(Query(q)) => q.id,
            Err(e) => return ApiError(StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        };
        match guests::may(&g, req.method(), req.uri().path(), &id) {
            Ok(g) => req.extensions_mut().insert(g),
            Err(why) => return ApiError(StatusCode::FORBIDDEN, why.into()).into_response(),
        };
    }
    req.extensions_mut().insert(who);
    next.run(req).await
}

#[derive(Deserialize)]
struct PairReq {
    code: String,
    #[serde(default)]
    device: String,
}

async fn pair(State(app): State<App>, Json(r): Json<PairReq>) -> Res<Json<serde_json::Value>> {
    let auth = app.auth.clone();
    match blocking(move || auth.pair(&r.code, &r.device)).await {
        Ok(token) => Ok(Json(serde_json::json!({ "token": token }))),
        Err(e) => {
            // slow down guessing
            tokio::time::sleep(Duration::from_secs(1)).await;
            Err(ApiError(StatusCode::FORBIDDEN, e.1))
        }
    }
}

async fn devices(State(app): State<App>) -> Json<serde_json::Value> {
    let d: Vec<_> = app.auth.devices().into_iter().map(|d| serde_json::json!({ "name": d.name, "paired": d.paired, "last_seen": d.last_seen, "guest": d.guest })).collect();
    Json(serde_json::json!(d))
}

/// The guest code, and the PCs paired with it.
fn guests_view(auth: &auth::Auth) -> steam_fan_core::remote::Guests {
    let g = auth.guests();
    let pcs = auth.devices().into_iter().filter(|d| d.guest).map(|d| steam_fan_core::remote::GuestPc { name: d.name, paired: d.paired, last_seen: d.last_seen }).collect();
    steam_fan_core::remote::Guests { code: g.code, steam: g.steam, pcs }
}

async fn guests_get(State(app): State<App>) -> Json<steam_fan_core::remote::Guests> {
    Json(guests_view(&app.auth))
}

/// Change something about guests (only a PC that can do everything gets here).
async fn guests_set(State(app): State<App>, Json(r): Json<steam_fan_core::remote::GuestsChange>) -> Res<Json<steam_fan_core::remote::Guests>> {
    use steam_fan_core::remote::GuestsChange::*;
    blocking(move || {
        match r {
            NewCode => drop(app.auth.new_guest_code(true)?),
            NoCode => drop(app.auth.new_guest_code(false)?),
            Steam(on) => drop(app.auth.set_guests_steam(on)?),
            Remove(name) => {
                if !app.auth.devices().iter().any(|d| d.guest && d.name == name) {
                    bail!("no guest PC is called {name}");
                }
                app.auth.revoke(&name)?;
            }
        }
        Ok(Json(guests_view(&app.auth)))
    })
    .await
}

// ---------------------------------------------------------------- catalog

#[derive(Serialize)]
struct Health {
    name: &'static str,
    version: &'static str,
    shelf: String,
    shelf_online: bool,
    games: usize,
    auto_update: bool,
    /// What this server can do that an older one can't (PCs ask before relying on it).
    features: &'static [&'static str],
    /// The code it's built from, and when (PCs compare it with the server program they carry).
    stamp: &'static str,
    built: u64,
}

/// `own-shots`: a version's own screenshots (`own=1` on /screenshot and /art?shot=).
/// `self-update`: takes a newer server program from a PC (`POST /api/server-update`).
/// What this server can do, for PCs to ask before they ask for it. `emulator-sources`: it knows
/// where Dolphin's and Ryujinx's downloads are, and Ryujinx's canary builds. `newest-release`: it
/// finds the newest build in a list that isn't in date order (RPCS3's).
const FEATURES: &[&str] = &["own-shots", "self-update", "emulator-sources", "emulator-system", "shelf-trash", "folders", "rom-folders", "make-versions", "import-files", "titles", "game-updates", "newest-release", "mods", "extras", "recomps", "recomp-update", "kept-files", game_files::FEATURE, save_history::FEATURE, folders::TRASH_FEATURE, steam_fan_core::remote::GUESTS, programs::FEATURE];

async fn health(State(app): State<App>) -> Res<Json<Health>> {
    let cfg = app.cfg.clone();
    let auto = std::env::var("SF_AUTO_UPDATE").map_or(false, |v| v.eq_ignore_ascii_case("replace"));
    blocking(move || {
        let games = Db::open_default().and_then(|db| db.games()).map(|g| library::titles(g).len()).unwrap_or(0);
        Ok(Json(Health { name: "Steam-Fan-Server", version: VERSION, shelf: cfg.shelf.clone(), shelf_online: cfg.shelf_online(), games, auto_update: auto, features: FEATURES, stamp: selfupdate::STAMP, built: selfupdate::built() }))
    })
    .await
}

#[derive(Serialize)]
struct VersionOut {
    id: String,
    folder: String,
    label: String,
    built: i64,
    old: bool,
}

#[derive(Serialize)]
struct GameOut {
    /// The library entry's id: the same for every version of a game.
    title_id: String,
    /// Every version, newest first (empty: no versions); `game` is the one Play uses.
    versions: Vec<VersionOut>,
    pinned: bool,
    newest_marked: bool,
    #[serde(flatten)]
    game: Game,
    /// Pictures the server has for it.
    art: Vec<Art>,
    has_link: bool,
    update: Option<updates::Update>,
}

fn game_out(app: &App, t: library::Title) -> GameOut {
    let g = t.game;
    let art = Art::all().into_iter().filter(|a| artwork::local(&g, *a).is_some()).collect();
    let has_link = !artwork::info(&g).download.trim().is_empty();
    let update = app.updates.get(&g.id);
    let versions = t
        .versions
        .iter()
        .map(|v| VersionOut { id: v.id.clone(), folder: v.version.clone(), label: v.version_label(), built: v.built, old: steam_fan_core::shelf::is_old_version(&v.version) })
        .collect();
    GameOut { title_id: g.title_id(), versions, pinned: t.pinned, newest_marked: t.newest_marked, game: g, art, has_link, update }
}

/// One entry per game; a game kept in several versions lists them, with the one Play uses.
async fn library_list(State(app): State<App>) -> Res<Json<Vec<GameOut>>> {
    blocking(move || {
        let games = Db::open_default()?.games()?;
        Ok(Json(library::titles(games).into_iter().map(|t| game_out(&app, t)).collect()))
    })
    .await
}

fn find_title(id: &str) -> Result<library::Title> {
    let games = Db::open_default()?.games()?;
    let g = library::resolve(&games, id).with_context(|| format!("{id} is not in the library"))?;
    let tid = g.title_id();
    library::titles(games.into_iter().filter(|x| x.title_id() == tid).collect()).into_iter().next().context("not in the library")
}

#[derive(Deserialize)]
struct SetVersionReq {
    id: String,
    /// The version's folder name; empty: always the newest.
    #[serde(default)]
    version: String,
}

/// Mark a version as the newest, for every PC ("": worked out from names and dates).
async fn set_newest(State(app): State<App>, Json(r): Json<SetVersionReq>) -> Res<Json<&'static str>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let t = find_title(&r.id)?;
        library::set_newest(&cfg, &t, &r.version)?;
        artwork::mirror(&cfg, &t.game);
        Ok(Json("saved"))
    })
    .await
}

/// Choose the version Play uses, for every PC.
async fn set_version(State(app): State<App>, Json(r): Json<SetVersionReq>) -> Res<Json<&'static str>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let t = find_title(&r.id)?;
        library::set_version(&cfg, &t, &r.version)?;
        artwork::mirror(&cfg, &t.game);
        Ok(Json("saved"))
    })
    .await
}

#[derive(Deserialize)]
struct IdQ {
    id: String,
    /// `own=1`: a version's own pictures or info, not its game's
    #[serde(default)]
    own: Option<String>,
    /// The system of the PC that asks, or the one a program is for (`programs`).
    #[serde(default)]
    system: String,
}

fn is_own(o: &Option<String>) -> bool {
    o.as_deref().map_or(false, |v| !v.is_empty() && v != "0" && v != "false")
}

#[derive(Serialize)]
struct Details {
    #[serde(flatten)]
    game: GameOut,
    info: Info,
    screenshots: Vec<String>,
    history: Vec<(String, String)>,
    /// Checksums are kept for it (clients can then fetch only changed files).
    checksums: bool,
}

async fn game_details(State(app): State<App>, Query(q): Query<IdQ>) -> Res<Json<Details>> {
    blocking(move || {
        let t = find_title(&q.id)?;
        let g = t.game.clone();
        let db = Db::open_default()?;
        let checksums = integrity::manifest_path(&app.cfg, &g).is_file();
        let history = db.events(Some(&g.id), 20)?.into_iter().map(|e| (e.ts, e.msg)).collect();
        let screenshots = artwork::screenshots(&g).into_iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
        let info = artwork::info(&g);
        Ok(Json(Details { game: game_out(&app, t), info, screenshots, history, checksums }))
    })
    .await
}

// ---------------------------------------------------------------- game files

#[derive(Serialize, Debug, PartialEq)]
struct FileOut {
    path: String,
    size: u64,
    /// Seconds since 1970.
    mtime: i64,
    sha256: Option<String>,
}

#[derive(Serialize)]
struct ManifestOut {
    id: String,
    /// The game is one program file, not a folder.
    single_file: bool,
    total: u64,
    checksums: bool,
    files: Vec<FileOut>,
    /// For a guest: the owner's saves in the game's folder. It can't have them; it's told which they
    /// are, since a copy it got earlier may have them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    left_out: Vec<FileOut>,
}

/// Files Steam-Fan and the NAS put next to games, never sent to a PC.
fn ours(rel: &str) -> bool {
    rel.split('/').any(|p| p == "@eaDir" || p == "#recycle" || p.starts_with(".steam-fan") || p == ".nas-complete" || p == ".nas-prefix" || p.ends_with(".steam-fan-part"))
}

fn mtime_of(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

/// Every file of a game, with checksums where they are recorded (and the size still matches).
fn list_files(root: &Path, sums: Option<&integrity::Manifest>) -> Result<Vec<FileOut>> {
    let mut out = Vec::new();
    for e in walkdir::WalkDir::new(root).follow_links(false).sort_by_file_name() {
        let e = e?;
        // (a link to another file of the game is that file, for a PC)
        let m = if e.file_type().is_symlink() { steam_fan_core::transfer::linked_file(root, e.path()) } else { Some(e.metadata()?) };
        let Some(m) = m.filter(|m| m.is_file()) else { continue };
        let rel = e.path().strip_prefix(root)?.to_string_lossy().replace('\\', "/");
        if ours(&rel) {
            continue;
        }
        let sha256 = sums.and_then(|s| s.get(&rel)).filter(|(size, _)| *size == m.len()).map(|(_, h)| h.clone());
        out.push(FileOut { path: rel, size: m.len(), mtime: mtime_of(&m), sha256 });
    }
    Ok(out)
}

async fn manifest(State(app): State<App>, guest: Option<Extension<guests::Guest>>, Query(q): Query<IdQ>) -> Res<Json<ManifestOut>> {
    blocking(move || {
        // an emulator for one system: `emu:<id>:<os>`
        if let Some((emu, os)) = emulators::parse_remote_id(&q.id) {
            let root = emulators::shelf_dir(&app.cfg, emu, os);
            let files = if root.is_dir() { list_files(&root, None)? } else { vec![] };
            return Ok(Json(ManifestOut { id: q.id.clone(), single_file: false, total: files.iter().map(|f| f.size).sum(), checksums: false, files, left_out: vec![] }));
        }
        // an update or DLC of an emulator game, kept beside the games: `extra:<system>/<folder>`
        if let Some(root) = extras::remote_folder(&app.cfg, &q.id) {
            let files = list_files(&root?, None)?;
            return Ok(Json(ManifestOut { id: q.id.clone(), single_file: false, total: files.iter().map(|f| f.size).sum(), checksums: false, files, left_out: vec![] }));
        }
        let g = find(&app.cfg, &q.id)?;
        let root = g.shelf_path(&app.cfg);
        let sums = integrity::read(&integrity::manifest_path(&app.cfg, &g));
        let (single_file, files) = if root.is_file() {
            let m = std::fs::metadata(&root)?;
            let name = root.file_name().unwrap().to_string_lossy().into_owned();
            let sha256 = sums.as_ref().and_then(|s| s.values().next()).filter(|(size, _)| *size == m.len()).map(|(_, h)| h.clone());
            (true, vec![FileOut { path: name, size: m.len(), mtime: mtime_of(&m), sha256 }])
        } else if root.is_dir() {
            (false, list_files(&root, sums.as_ref())?)
        } else {
            bail!("{} is missing on the shelf", root.display());
        };
        // (a program for the PC's own system: its files go over the game's)
        let (single_file, files) = match programs::for_pc(&app.cfg, &g, &q.system) {
            None => (single_file, files),
            Some((sys, over)) => {
                let theirs = list_files(&over, programs::sums(&over).as_ref())?;
                let paths = |v: &'_ [FileOut]| v.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
                let (mine, over) = (paths(&files), paths(&theirs));
                let both = programs::shared(&root, &mine.iter().map(String::as_str).collect::<Vec<_>>(), &over.iter().map(String::as_str).collect::<Vec<_>>(), sys);
                (false, files.into_iter().filter(|f| both.contains(f.path.as_str())).chain(theirs).collect())
            }
        };
        let (left_out, files) = match guest {
            Some(_) => {
                let owners = guests::owners(&app.cfg, &g);
                files.into_iter().partition(|f| owners(&f.path))
            }
            None => (vec![], files),
        };
        Ok(Json(ManifestOut { id: g.id, single_file, total: files.iter().map(|f| f.size).sum(), checksums: sums.is_some(), files, left_out }))
    })
    .await
}

/// The file `rel` inside a game, refusing anything that would leave the game's folder.
fn resolve(root: &Path, rel: &str) -> Result<PathBuf> {
    if root.is_file() {
        if rel.is_empty() || root.file_name().map_or(false, |n| n.to_string_lossy() == rel) {
            return Ok(root.to_path_buf());
        }
        bail!("this game is a single file");
    }
    let rp = Path::new(rel);
    if rel.is_empty() || rp.components().any(|c| !matches!(c, Component::Normal(_))) || ours(rel) {
        bail!("not a file of this game: {rel}");
    }
    let p = root.join(rp).canonicalize().with_context(|| format!("{rel} isn't in this game"))?;
    if !p.starts_with(root.canonicalize()?) || !p.is_file() {
        bail!("not a file of this game: {rel}");
    }
    Ok(p)
}

#[derive(Deserialize)]
struct FileQ {
    id: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    system: String,
}

const NO_SAVES: &str = "saves aren't shared with guests";

/// One game file. Supports `Range`, so a PC can resume a cut-off download.
async fn file(State(app): State<App>, guest: Option<Extension<guests::Guest>>, Query(q): Query<FileQ>, req: Request) -> Res<Response> {
    let cfg = app.cfg.clone();
    let p = blocking(move || {
        if let Some((emu, os)) = emulators::parse_remote_id(&q.id) {
            return resolve(&emulators::shelf_dir(&cfg, emu, os), &q.path).map(Some);
        }
        if let Some(root) = extras::remote_folder(&cfg, &q.id) {
            return resolve(&root?, &q.path).map(Some);
        }
        if let Some(id) = q.id.strip_prefix(kept::REMOTE) {
            return resolve(&kept::dir(&cfg, &find(&cfg, id)?), &q.path).map(Some);
        }
        let g = find(&cfg, &q.id)?;
        if guest.is_some() && guests::owners(&cfg, &g)(&q.path) {
            return Ok(None);
        }
        if let Some((_, over)) = programs::for_pc(&cfg, &g, &q.system) {
            if let Ok(p) = resolve(&over, &q.path) {
                return Ok(Some(p));
            }
        }
        resolve(&g.shelf_path(&cfg), &q.path).map(Some)
    })
    .await?;
    match p {
        Some(p) => serve(p, req).await,
        None => Err(ApiError(StatusCode::FORBIDDEN, NO_SAVES.into())),
    }
}

async fn serve(p: PathBuf, req: Request) -> Res<Response> {
    // serving a file can't fail as a service (errors are answers like 404)
    let res = match ServeFile::new(p).oneshot(req).await {
        Ok(r) => r,
        Err(never) => match never {},
    };
    Ok(res.map(Body::new))
}

// ---------------------------------------------------------------- pictures and info

#[derive(Deserialize)]
struct ArtQ {
    id: String,
    /// cover, hero, logo, icon, wide, or thumb (a small cover)
    #[serde(default)]
    kind: String,
    /// a screenshot's file name
    #[serde(default)]
    shot: String,
    /// `own=1`: the version's own picture
    #[serde(default)]
    own: Option<String>,
}

async fn art_get(State(app): State<App>, Query(q): Query<ArtQ>, req: Request) -> Res<Response> {
    let cfg = app.cfg.clone();
    let p = blocking(move || {
        let g = find(&cfg, &q.id)?;
        if is_own(&q.own) && !q.shot.is_empty() {
            if q.shot.contains('/') || q.shot.starts_with('.') {
                bail!("bad screenshot name");
            }
            let s = artwork::Shots::Version(&g);
            let find_shot = || artwork::shots_in(s).into_iter().find(|p| p.is_file() && p.file_name().map_or(false, |n| n.to_string_lossy() == q.shot));
            if let Some(p) = find_shot() {
                return Ok(p);
            }
            steam_fan_core::own::mirror(&cfg, &g);
            return find_shot().context("no such screenshot");
        }
        if is_own(&q.own) {
            let a = parse_art(&q.kind)?;
            if steam_fan_core::own::local(&g, a).is_none() {
                steam_fan_core::own::mirror(&cfg, &g);
            }
            return steam_fan_core::own::local(&g, a).context("no such picture");
        }
        let pick = |g: &Game| -> Result<Option<PathBuf>> {
            if !q.shot.is_empty() {
                if q.shot.contains('/') || q.shot.starts_with('.') {
                    bail!("bad screenshot name");
                }
                return Ok(artwork::screenshots(g).into_iter().find(|p| p.file_name().map_or(false, |n| n.to_string_lossy() == q.shot)));
            }
            if q.kind == "thumb" {
                return Ok(artwork::thumb(g));
            }
            Ok(artwork::local(g, parse_art(&q.kind)?))
        };
        if let Some(p) = pick(&g)? {
            return Ok(p);
        }
        // not copied from the shelf yet
        artwork::mirror(&cfg, &g);
        pick(&g)?.context("no such picture")
    })
    .await?;
    serve(p, req).await
}

async fn art_put(State(app): State<App>, Query(q): Query<ArtQ>, body: Bytes) -> Res<Json<&'static str>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let g = find(&cfg, &q.id)?;
        if is_own(&q.own) {
            steam_fan_core::own::store(&cfg, &g, parse_art(&q.kind)?, &body)?;
            Db::open_default()?.log(&g.id, &format!("{} picture set for {}", q.kind, g.version_label()));
            return Ok(Json("saved"));
        }
        artwork::store(&cfg, &g, parse_art(&q.kind)?, &body)?;
        Db::open_default()?.log(&g.id, &format!("{} picture set", q.kind));
        Ok(Json("saved"))
    })
    .await
}

async fn art_delete(State(app): State<App>, Query(q): Query<ArtQ>) -> Res<Json<&'static str>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let g = find(&cfg, &q.id)?;
        if is_own(&q.own) {
            steam_fan_core::own::remove(&cfg, &g, parse_art(&q.kind)?)?;
            return Ok(Json("removed"));
        }
        artwork::remove(&cfg, &g, parse_art(&q.kind)?)?;
        Ok(Json("removed"))
    })
    .await
}

#[derive(Deserialize)]
struct ShotQ {
    id: String,
    name: String,
    /// `own=1`: a version's own screenshot, not its game's
    #[serde(default)]
    own: Option<String>,
}

async fn screenshot_add(State(app): State<App>, Query(q): Query<ShotQ>, body: Bytes) -> Res<Json<usize>> {
    let (cfg, data) = (app.cfg.clone(), app.data.clone());
    blocking(move || {
        let g = find(&cfg, &q.id)?;
        let dir = data.join("tmp").join(format!("shot-{}", jobs::now()));
        std::fs::create_dir_all(&dir)?;
        let p = dir.join(safe_name(&q.name, "screenshot.png"));
        std::fs::write(&p, &body)?;
        let n = artwork::add_shots(&cfg, artwork::Shots::of(&g, is_own(&q.own)), &[p]);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(Json(n?))
    })
    .await
}

async fn screenshot_delete(State(app): State<App>, Query(q): Query<ShotQ>) -> Res<Json<&'static str>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let g = find(&cfg, &q.id)?;
        artwork::remove_shot(&cfg, artwork::Shots::of(&g, is_own(&q.own)), &q.name)?;
        Ok(Json("removed"))
    })
    .await
}

#[derive(Deserialize)]
struct UrlQ {
    url: String,
}

/// Pictures on a game's web page (SFGHQ showcase, Game Jolt, itch.io...), fetched by the server.
async fn page_images(Query(q): Query<UrlQ>) -> Res<Json<Vec<String>>> {
    blocking(move || artwork::page_images(q.url.trim()).map(Json)).await
}

#[derive(Deserialize)]
struct ShotsReq {
    id: String,
    urls: Vec<String>,
    /// a version's own screenshots
    #[serde(default)]
    own: bool,
}

/// The server downloads the pictures and puts them on the shelf; ones that fail are listed.
async fn screenshots_from_urls(State(app): State<App>, Json(r): Json<ShotsReq>) -> Res<Json<artwork::Added>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let g = find(&cfg, &r.id)?;
        let a = artwork::add_shots_from_urls(&cfg, artwork::Shots::of(&g, r.own), &r.urls)?;
        Db::open_default()?.log(&g.id, &format!("{} screenshots added from a web page", a.added));
        Ok(Json(a))
    })
    .await
}

async fn info_put(State(app): State<App>, Query(q): Query<IdQ>, Json(info): Json<Info>) -> Res<Json<&'static str>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let g = find(&cfg, &q.id)?;
        if is_own(&q.own) {
            steam_fan_core::own::save_info(&cfg, &g, &info)?;
        } else {
            artwork::save_info(&cfg, &g, &info)?;
        }
        Ok(Json("saved"))
    })
    .await
}

// ---------------------------------------------------------------- uploads

/// A file name from a client, without any folders.
fn safe_name(name: &str, default: &str) -> String {
    let n = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if n.is_empty() || n.starts_with('.') {
        default.to_string()
    } else {
        n.to_string()
    }
}

/// Take the rest of a request body and throw it away. Answering before the PC has sent it all
/// cuts the connection, and the PC would only see "broken pipe" instead of the reason.
async fn drain(mut stream: axum::body::BodyDataStream) {
    while let Some(Ok(_)) = stream.next().await {}
}

/// Stream a request body to `<data>/uploads/<n>/<name>`. Returns the file.
async fn save_upload(data: &Path, name: &str, body: Body) -> Res<PathBuf> {
    let mut stream = body.into_data_stream();
    let dir = data.join("uploads").join(format!("{}-{}", jobs::now(), std::process::id() ^ (body_id() as u32)));
    let p = dir.join(safe_name(name, "upload.zip"));
    let opened = async {
        tokio::fs::create_dir_all(&dir).await?;
        tokio::fs::File::create(&p).await
    }
    .await;
    let mut f = match opened {
        Ok(f) => f,
        Err(e) => {
            drain(stream).await;
            return Err(ApiError(StatusCode::INSUFFICIENT_STORAGE, format!("the server can't store the upload in {}: {e}", dir.display())));
        }
    };
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                drop(f);
                let _ = tokio::fs::remove_dir_all(&dir).await;
                return Err(ApiError(StatusCode::BAD_REQUEST, format!("the upload was cut off: {e}")));
            }
        };
        if let Err(e) = f.write_all(&chunk).await {
            drop(f);
            let _ = tokio::fs::remove_dir_all(&dir).await;
            drain(stream).await;
            return Err(ApiError(StatusCode::INSUFFICIENT_STORAGE, format!("the server couldn't store the upload (disk full?): {e}")));
        }
    }
    f.flush().await.map_err(|e| ApiError::from(anyhow::Error::from(e)))?;
    Ok(p)
}

fn body_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

fn remove_upload(p: &Path) {
    if let Some(dir) = p.parent() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

// ---------------------------------------------------------------- jobs

#[derive(Serialize)]
struct Started {
    job: u64,
}

fn started(r: Result<u64>) -> Res<Json<Started>> {
    r.map(|job| Json(Started { job })).map_err(|e| ApiError(StatusCode::CONFLICT, format!("{e:#}")))
}

/// After a game folder lands on the shelf: read it, find its program and pictures, keep its checksums.
fn after_place(cfg: &Config, db: &mut Db, dst: &Path, sums: &integrity::Manifest, ctx: &jobs::Ctx, what: &str) -> Result<Vec<Game>> {
    ctx.status("reading the shelf");
    library::refresh_after_adding(cfg, db, dst)?;
    let mut games: Vec<Game> = db.games()?.into_iter().filter(|g| g.shelf_path(cfg) == dst).collect();
    library::find_programs(cfg, db, &mut games, &[], false, |_| {})?;
    ctx.status("artwork");
    library::refresh_art(cfg, db, &games, true, false, |s| ctx.status(s));
    for g in &games {
        let _ = integrity::write(&integrity::manifest_path(cfg, g), sums);
        db.log(&g.id, what);
    }
    Ok(games)
}

fn start_refresh(app: &App, full: bool) -> Result<u64> {
    if app.jobs.running("Reading the shelf") {
        bail!("the shelf is being read already");
    }
    let cfg = app.cfg.clone();
    app.jobs.spawn("Reading the shelf", None, move |ctx| {
        if !cfg.shelf_online() {
            bail!("the shelf folder {} is empty or missing: check the volume in compose.yaml", cfg.shelf);
        }
        let mut db = Db::open_default()?;
        let rep = library::refresh(&cfg, &mut db, full, |k| ctx.status(&format!("reading {k}")))?;
        let mut games = db.games()?;
        library::find_programs(&cfg, &db, &mut games, &[], full, |g| ctx.status(&format!("looking for the program in {}", g.name)))?;
        ctx.status("artwork");
        let art = library::refresh_art(&cfg, &db, &games, true, false, |s| ctx.status(s));
        let mut msg = format!("{} games on the shelf", rep.games);
        if !rep.read.is_empty() {
            msg.push_str(&format!(", {} folders read again", rep.read.len()));
        }
        if art.fetched > 0 {
            msg.push_str(&format!(", artwork found for {}", art.fetched));
        }
        if !rep.errors.is_empty() {
            msg.push_str(&format!(" ({} folders could not be read: {})", rep.errors.len(), rep.errors[0]));
        }
        Ok(msg)
    })
}

#[derive(Deserialize, Default)]
struct RefreshReq {
    #[serde(default)]
    full: bool,
}

async fn refresh(State(app): State<App>, body: Option<Json<RefreshReq>>) -> Res<Json<Started>> {
    started(start_refresh(&app, body.map(|b| b.0).unwrap_or_default().full))
}

#[derive(Deserialize)]
struct ArtworkReq {
    #[serde(default)]
    id: Option<String>,
    /// look again on SteamGridDB even where it found nothing before
    #[serde(default)]
    again: bool,
}

async fn artwork_job(State(app): State<App>, Json(r): Json<ArtworkReq>) -> Res<Json<Started>> {
    let cfg = app.cfg.clone();
    let game = r.id.clone();
    started(app.jobs.spawn("Finding artwork", game.as_deref(), move |ctx| {
        let db = Db::open_default()?;
        let games: Vec<Game> = match &r.id {
            Some(id) => vec![find(&cfg, id)?],
            None => db.games()?,
        };
        let rep = library::refresh_art(&cfg, &db, &games, true, r.again, |s| ctx.status(s));
        let mut msg = format!("artwork: {} copied, {} found on SteamGridDB, {} without", rep.copied, rep.fetched, rep.not_found);
        if let Some(e) = rep.errors.first() {
            msg.push_str(&format!(" ({e})"));
        }
        Ok(msg)
    }))
}

fn start_redownload(app: &App, g: Game, version: Option<String>, file: Option<PathBuf>) -> Result<u64> {
    let (cfg, updates) = (app.cfg.clone(), app.updates.clone());
    let title = format!("Downloading {}", g.full_name());
    let id = g.id.clone();
    app.jobs.queue(&title, Some(&id), move |ctx| {
        let mut db = Db::open_default()?;
        let res = library::redownload(&cfg, &mut db, &g, version.as_deref(), file.as_deref(), &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p));
        if let Some(f) = &file {
            remove_upload(f);
        }
        let dst = res?;
        if version.is_none() {
            updates.clear(&g.id);
        }
        Ok(format!("on the shelf at {}", dst.display()))
    })
}

#[derive(Deserialize)]
struct RedownloadReq {
    id: String,
    /// Add it beside the current one as this version, instead of replacing it.
    #[serde(default)]
    version: Option<String>,
}

async fn redownload(State(app): State<App>, Json(r): Json<RedownloadReq>) -> Res<Json<Started>> {
    let cfg = app.cfg.clone();
    let id = r.id.clone();
    let g = blocking(move || find(&cfg, &id)).await?;
    started(start_redownload(&app, g, r.version.filter(|v| !v.trim().is_empty()), None))
}

#[derive(Deserialize)]
struct RedownloadFileQ {
    id: String,
    #[serde(default)]
    version: String,
    filename: String,
}

/// The fallback when a link needs a browser: the PC uploads the file it downloaded.
async fn redownload_file(State(app): State<App>, Query(q): Query<RedownloadFileQ>, body: Body) -> Res<Json<Started>> {
    let cfg = app.cfg.clone();
    let id = q.id.clone();
    let g = match blocking(move || find(&cfg, &id)).await {
        Ok(g) => g,
        Err(e) => {
            drain(body.into_data_stream()).await;
            return Err(e);
        }
    };
    let f = save_upload(&app.data, &q.filename, body).await?;
    let version = Some(q.version).filter(|v| !v.trim().is_empty());
    let r = start_redownload(&app, g, version, Some(f.clone()));
    if r.is_err() {
        remove_upload(&f);
    }
    started(r)
}

async fn check_update(State(app): State<App>, Json(r): Json<IdQ>) -> Res<Json<updates::Update>> {
    blocking(move || {
        let g = find(&app.cfg, &r.id)?;
        app.updates.check(&app.cfg, &g).context("no download link: add it to the game's info first").map(Json)
    })
    .await
}

fn start_check_all(app: &App, auto: bool) -> Result<u64> {
    if app.jobs.running("Checking for updates") {
        bail!("already checking for updates");
    }
    let a = app.clone();
    app.jobs.spawn("Checking for updates", None, move |ctx| {
        let games = Db::open_default()?.games()?;
        let (mut checked, mut new) = (0, Vec::new());
        for g in games.iter().filter(|g| g.kind != Kind::Steam) {
            if ctx.cancel.is_cancelled() {
                bail!("stopped");
            }
            ctx.status(&g.full_name());
            if let Some(u) = a.updates.check(&a.cfg, g) {
                checked += 1;
                if u.state == updates::State::New {
                    new.push(g.clone());
                }
            }
        }
        let mut msg = format!("{checked} links checked, {} with a new file", new.len());
        if auto {
            for g in new {
                // a game that updates itself: only its changed files, from its own update server
                if game_updater::here(&g.shelf_path(&a.cfg)).is_some() {
                    match start_game_update(&a, g.clone(), true) {
                        Ok(_) => msg.push_str(&format!("; updating {}", g.full_name())),
                        Err(e) => msg.push_str(&format!("; {}: {e:#}", g.full_name())),
                    }
                    continue;
                }
                match start_redownload(&a, g.clone(), None, None) {
                    Ok(_) => msg.push_str(&format!("; downloading {}", g.full_name())),
                    Err(e) => msg.push_str(&format!("; {}: {e:#}", g.full_name())),
                }
            }
        }
        Ok(msg)
    })
}

// ---------------------------------------------------------------- games that update themselves

/// The version a self-updating game has on the shelf (null: the game doesn't update itself).
async fn game_update_here(State(app): State<App>, Query(q): Query<IdQ>) -> Res<Json<Option<game_updater::Here>>> {
    blocking(move || Ok(Json(game_updater::here(&find(&app.cfg, &q.id)?.shelf_path(&app.cfg))))).await
}

/// What the game's update server has, and what updating would change.
async fn game_update_check(State(app): State<App>, Json(r): Json<IdQ>) -> Res<Json<game_updater::News>> {
    blocking(move || {
        let g = find(&app.cfg, &r.id)?;
        let n = game_updater::check(&g.shelf_path(&app.cfg), true)?;
        let state = if n.newer() { updates::State::New } else { updates::State::Current };
        app.updates.set(&g.id, updates::Update { state, msg: n.text(), checked: jobs::now() });
        Ok(Json(n))
    })
    .await
}

fn start_game_update(app: &App, g: Game, auto: bool) -> Result<u64> {
    let a = app.clone();
    let title = format!("Updating {}", g.full_name());
    app.jobs.queue(&title, Some(&g.id.clone()), move |ctx| {
        let msg = game_updater::update(&a.cfg, &g, auto, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
        if let Some(h) = game_updater::here(&g.shelf_path(&a.cfg)) {
            a.updates.set(&g.id, updates::Update { state: updates::State::Current, msg: format!("Up to date: {} is on the shelf.", h.version), checked: jobs::now() });
        }
        Db::open_default()?.log(&g.id, &msg);
        Ok(msg)
    })
}

#[derive(Deserialize)]
struct GameUpdateQ {
    id: String,
    /// Asked by a PC after the game updated itself there, not by someone: only when there's a
    /// newer version (one small question first), and not one that was undone.
    #[serde(default)]
    auto: bool,
}

#[derive(Serialize)]
struct MaybeStarted {
    job: Option<u64>,
    msg: String,
}

async fn game_update(State(app): State<App>, Json(r): Json<GameUpdateQ>) -> Res<Json<MaybeStarted>> {
    blocking(move || {
        let g = find(&app.cfg, &r.id)?;
        let dir = g.shelf_path(&app.cfg);
        let here = game_updater::here(&dir).with_context(|| format!("{} doesn't update itself", g.full_name()))?;
        if r.auto {
            let n = game_updater::check(&dir, false)?;
            if !n.newer() {
                return Ok(Json(MaybeStarted { job: None, msg: n.text() }));
            }
            if here.held {
                return Ok(Json(MaybeStarted { job: None, msg: format!("{} was undone on the shelf: press Update to put it on", n.latest) }));
            }
        }
        let job = start_game_update(&app, g, r.auto).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        Ok(Json(MaybeStarted { job: Some(job), msg: String::new() }))
    })
    .await
}

async fn game_update_undo(State(app): State<App>, Json(r): Json<IdQ>) -> Res<Json<Started>> {
    let cfg = app.cfg.clone();
    let id = r.id.clone();
    let g = blocking(move || find(&cfg, &id)).await?;
    let a = app.clone();
    started(app.jobs.spawn(&format!("Undoing the update of {}", g.full_name()), Some(&g.id.clone()), move |_ctx| {
        let msg = game_updater::undo(&a.cfg, &g)?;
        a.updates.clear(&g.id);
        Db::open_default()?.log(&g.id, &msg);
        Ok(msg)
    }))
}

// ---------------------------------------------------------------- updates and DLC

/// The updates and DLC the shelf has for an emulator game.
async fn extras_list(State(app): State<App>, Query(q): Query<IdQ>) -> Res<Json<extras::Found>> {
    blocking(move || Ok(Json(extras::on_shelf(&app.cfg, &find(&app.cfg, &q.id)?).unwrap_or_default()))).await
}

// ---------------------------------------------------------------- mods

/// A game's mods and where they go.
async fn mods_list(State(app): State<App>, Query(q): Query<IdQ>) -> Res<Json<mods::State>> {
    blocking(move || Ok(Json(mods::on_shelf(&app.cfg, &find(&app.cfg, &q.id)?)?))).await
}

/// Only the notes about them: a PC asks before each Play.
async fn mods_notes(State(app): State<App>, Query(q): Query<IdQ>) -> Res<Json<mods::Notes>> {
    blocking(move || Ok(Json(mods::notes(&app.cfg, &find(&app.cfg, &q.id)?)?))).await
}

#[derive(Deserialize)]
struct ModQ {
    id: String,
    name: String,
    #[serde(default)]
    source: String,
}

/// Add a mod a PC looked into and laid out as it goes in the game (`folder_stream`).
async fn mod_add(State(app): State<App>, Query(q): Query<ModQ>, body: Body) -> Res<Json<String>> {
    let mut stream = body.into_data_stream();
    let (cfg, id) = (app.cfg.clone(), q.id.clone());
    let (g, there) = match blocking(move || Ok((find(&cfg, &id)?, mods::Arriving::new(&cfg)?))).await {
        Ok(x) => x,
        Err(e) => {
            drain(stream).await;
            return Err(e);
        }
    };
    let (there, sums) = read_files(&mut stream, move |r| {
        let sums = steam_fan_core::folder_stream::receive(r, there.dir(), &Default::default(), &mut |_| {});
        (there, sums)
    })
    .await?;
    let sums = match sums {
        Ok(s) => s,
        Err(e) => {
            drain(stream).await;
            return Err(ApiError(StatusCode::INSUFFICIENT_STORAGE, format!("{e:#}")));
        }
    };
    let cfg = app.cfg.clone();
    blocking(move || {
        let said = mods::put(&cfg, &g, there.dir(), &sums, &q.name, &q.source)?;
        Db::open_default()?.log(&g.id, &said);
        Ok(Json(said))
    })
    .await
}

// ---------------------------------------------------------------- a game's extras (files it doesn't use)

async fn kept_list(State(app): State<App>, Query(q): Query<IdQ>) -> Res<Json<kept::State>> {
    blocking(move || Ok(Json(kept::on_shelf(&app.cfg, &find(&app.cfg, &q.id)?)?))).await
}

#[derive(Deserialize)]
struct KeptQ {
    id: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    place: String,
}

impl KeptQ {
    fn place(&self) -> Result<kept::Place> {
        kept::Place::parse(&self.place)?.context("where does it go?")
    }
}

async fn kept_files(State(app): State<App>, Query(q): Query<KeptQ>) -> Res<Json<Vec<kept::Part>>> {
    blocking(move || Ok(Json(kept::parts(&app.cfg, &find(&app.cfg, &q.id)?, &q.key)?))).await
}

/// One file or folder a PC keeps with a game (`folder_stream`).
async fn kept_add(State(app): State<App>, Query(q): Query<KeptQ>, body: Body) -> Res<Json<String>> {
    let mut stream = body.into_data_stream();
    let cfg = app.cfg.clone();
    let (g, place, there) = match blocking(move || Ok((find(&cfg, &q.id)?, q.place()?, mods::Arriving::new(&cfg)?))).await {
        Ok(x) => x,
        Err(e) => {
            drain(stream).await;
            return Err(e);
        }
    };
    let (there, sums) = read_files(&mut stream, move |r| {
        let sums = steam_fan_core::folder_stream::receive(r, there.dir(), &Default::default(), &mut |_| {});
        (there, sums)
    })
    .await?;
    if let Err(e) = sums {
        drain(stream).await;
        return Err(ApiError(StatusCode::INSUFFICIENT_STORAGE, format!("{e:#}")));
    }
    blocking(move || {
        let said = kept::put(&app.cfg, &g, there.dir(), place)?;
        Db::open_default()?.log(&g.id, &said);
        Ok(Json(said))
    })
    .await
}

async fn kept_remove(State(app): State<App>, Json(q): Json<KeptQ>) -> Res<Json<String>> {
    blocking(move || {
        let g = find(&app.cfg, &q.id)?;
        let said = kept::take(&app.cfg, &g, &q.key)?;
        Db::open_default()?.log(&g.id, &said);
        Ok(Json(said))
    })
    .await
}

async fn kept_sort(State(app): State<App>, Json(q): Json<KeptQ>) -> Res<Json<String>> {
    blocking(move || Ok(Json(kept::sort(&app.cfg, &find(&app.cfg, &q.id)?, &q.key, q.place()?)?))).await
}

#[derive(Deserialize)]
struct KeptRenameReq {
    id: String,
    key: String,
    name: String,
}

async fn kept_rename(State(app): State<App>, Json(r): Json<KeptRenameReq>) -> Res<Json<String>> {
    blocking(move || {
        let g = find(&app.cfg, &r.id)?;
        let said = kept::rename_here(&app.cfg, &g, &r.key, &r.name)?;
        Db::open_default()?.log(&g.id, &said);
        Ok(Json(said))
    })
    .await
}

/// Files a PC puts into a game's folder (`game_files`), laid out as in the game.
async fn game_files_put(State(app): State<App>, Query(q): Query<IdQ>, body: Body) -> Res<Json<String>> {
    let (g, there, sums) = arrive(&app, q.id, body).await?;
    blocking(move || Ok(Json(game_files::put(&app.cfg, &mut Db::open_default()?, &g, there.dir(), &sums)?))).await
}

#[derive(Deserialize)]
struct GameFilesReq {
    id: String,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    file: String,
    #[serde(default)]
    name: String,
}

async fn game_files_remove(State(app): State<App>, Json(r): Json<GameFilesReq>) -> Res<Json<String>> {
    blocking(move || Ok(Json(game_files::remove(&app.cfg, &mut Db::open_default()?, &find(&app.cfg, &r.id)?, &r.files)?))).await
}

async fn game_files_rename(State(app): State<App>, Json(r): Json<GameFilesReq>) -> Res<Json<String>> {
    blocking(move || Ok(Json(game_files::rename(&app.cfg, &mut Db::open_default()?, &find(&app.cfg, &r.id)?, &r.file, &r.name)?))).await
}

/// Is this recomp finished on the shelf (built from the console game, ready to play)?
async fn recomp_get(State(app): State<App>, Query(q): Query<IdQ>) -> Res<Json<recomps::Shelf>> {
    blocking(move || {
        let g = find(&app.cfg, &q.id)?;
        if let Some((sys, _)) = programs::for_pc(&app.cfg, &g, &q.system) {
            return Ok(Json(recomps::on_shelf_for(&app.cfg, &g, sys).unwrap_or_default()));
        }
        Ok(Json(recomps::on_shelf(&app.cfg, &g)?))
    })
    .await
}

/// A game's programs (`programs`): for which systems, and whether they're finished.
async fn programs_get(State(app): State<App>, Query(q): Query<IdQ>) -> Res<Json<programs::State>> {
    blocking(move || Ok(Json(programs::on_shelf(&app.cfg, &find(&app.cfg, &q.id)?)?))).await
}

fn which(system: &str) -> Result<System> {
    System::from_key(system).with_context(|| format!("{system:?} isn't a system: linux, windows or mac"))
}

/// One for another system comes from a PC (`folder_stream`): only what the game doesn't have already.
async fn programs_put(State(app): State<App>, Query(q): Query<IdQ>, body: Body) -> Res<Json<String>> {
    let (g, there, sums) = arrive(&app, q.id, body).await?;
    blocking(move || {
        let said = programs::put(&app.cfg, &g, which(&q.system)?, there.dir(), sums)?;
        Db::open_default()?.log(&g.id, &said);
        Ok(Json(said))
    })
    .await
}

async fn programs_remove(State(app): State<App>, Json(q): Json<IdQ>) -> Res<Json<String>> {
    blocking(move || {
        let g = find(&app.cfg, &q.id)?;
        let said = programs::take(&app.cfg, &g, which(&q.system)?)?;
        Db::open_default()?.log(&g.id, &said);
        Ok(Json(said))
    })
    .await
}

/// Files for a game, sent one after another: all of them, waiting beside the games.
async fn arrive(app: &App, id: String, body: Body) -> Res<(Game, mods::Arriving, integrity::Manifest)> {
    let mut stream = body.into_data_stream();
    let cfg = app.cfg.clone();
    let (g, there) = match blocking(move || Ok((find(&cfg, &id)?, mods::Arriving::new(&cfg)?))).await {
        Ok(x) => x,
        Err(e) => {
            drain(stream).await;
            return Err(e);
        }
    };
    let (there, sums) = read_files(&mut stream, move |r| {
        let sums = steam_fan_core::folder_stream::receive(r, there.dir(), &Default::default(), &mut |_| {});
        (there, sums)
    })
    .await?;
    match sums {
        Ok(sums) => Ok((g, there, sums)),
        Err(e) => {
            drain(stream).await;
            Err(ApiError(StatusCode::INSUFFICIENT_STORAGE, format!("{e:#}")))
        }
    }
}

/// What a PC built for a recomp, sent file by file (`folder_stream`): it goes into the game once
/// all of it is here.
async fn recomp_put(State(app): State<App>, Query(q): Query<IdQ>, body: Body) -> Res<Json<()>> {
    let system = q.system;
    let (g, there, sums) = arrive(&app, q.id, body).await?;
    blocking(move || {
        recomps::put(&app.cfg, &g, there.dir(), &sums, programs::for_pc(&app.cfg, &g, &system).map(|(s, _)| s))?;
        Db::open_default()?.log(&g.id, &format!("the finished game came from a PC ({} files)", sums.len()));
        Ok(Json(()))
    })
    .await
}

#[derive(Deserialize)]
struct ModRemoveReq {
    id: String,
    key: String,
}

async fn mod_remove(State(app): State<App>, Json(r): Json<ModRemoveReq>) -> Res<Json<String>> {
    blocking(move || {
        let g = find(&app.cfg, &r.id)?;
        let said = mods::take(&app.cfg, &g, &r.key)?;
        Db::open_default()?.log(&g.id, &said);
        Ok(Json(said))
    })
    .await
}

async fn check_updates(State(app): State<App>) -> Res<Json<Started>> {
    started(start_check_all(&app, false))
}

async fn updates_list(State(app): State<App>) -> Json<std::collections::BTreeMap<String, updates::Update>> {
    Json(app.updates.all())
}

#[derive(Deserialize)]
struct ImportQ {
    kind: String,
    group: String,
    name: String,
    #[serde(default)]
    version: String,
    filename: String,
}

/// Add a game from an archive (or a single program) the PC uploads.
async fn import_upload(State(app): State<App>, Query(q): Query<ImportQ>, body: Body) -> Res<Json<Started>> {
    let kind = match parse_kind(&q.kind) {
        Ok(k) if !q.group.trim().is_empty() && !q.name.trim().is_empty() => k,
        Ok(_) => {
            drain(body.into_data_stream()).await;
            return Err(ApiError(StatusCode::BAD_REQUEST, "group and name are needed".into()));
        }
        Err(e) => {
            drain(body.into_data_stream()).await;
            return Err(e.into());
        }
    };
    let f = save_upload(&app.data, &q.filename, body).await?;
    let cfg = app.cfg.clone();
    let file = f.clone();
    let r = app.jobs.queue(&format!("Adding {} to the shelf", [q.name.trim(), q.version.trim()].join(" ").trim()), None, move |ctx| {
        let res = (|| {
            let (dst, sums) = import::place(&cfg, &file, kind, &q.group, &q.name, &q.version, "", &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
            let mut db = Db::open_default()?;
            after_place(&cfg, &mut db, &dst, &sums, &ctx, "added to the shelf (uploaded)")?;
            Ok(format!("{} is on the shelf", q.name))
        })();
        remove_upload(&file);
        res
    });
    if r.is_err() {
        remove_upload(&f);
    }
    started(r)
}

#[derive(Deserialize)]
struct FilesQ {
    kind: String,
    group: String,
    name: String,
    #[serde(default)]
    version: String,
}

/// The request body, read as it comes, from a blocking thread.
struct BodyReader {
    rx: tokio::sync::mpsc::Receiver<std::io::Result<axum::body::Bytes>>,
    cur: axum::body::Bytes,
}

impl std::io::Read for BodyReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.cur.is_empty() {
            match self.rx.blocking_recv() {
                Some(Ok(b)) => self.cur = b,
                Some(Err(e)) => return Err(e),
                None => return Ok(0),
            }
        }
        let n = self.cur.len().min(out.len());
        out[..n].copy_from_slice(&self.cur[..n]);
        self.cur = self.cur.slice(n..);
        Ok(n)
    }
}

/// Hand a request's body to `work` as it comes in.
async fn read_files<T: Send + 'static>(stream: &mut axum::body::BodyDataStream, work: impl FnOnce(&mut dyn std::io::Read) -> T + Send + 'static) -> Res<T> {
    let (tx, rx) = tokio::sync::mpsc::channel(16);
    let writing = tokio::task::spawn_blocking(move || work(&mut BodyReader { rx, cur: Default::default() }));
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| std::io::Error::other(format!("the upload was cut off: {e}")));
        let cut = chunk.is_err();
        // the writing stopped (a bad file name, the disk full): its reason is the answer
        if tx.send(chunk).await.is_err() || cut {
            break;
        }
    }
    drop(tx);
    writing.await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Add a game a PC unpacked itself and sends file by file (`folder_stream`): written straight
/// onto the shelf as it arrives, with its checksums, then moved into place. Nothing to unpack,
/// copy or read again here.
async fn import_files(State(app): State<App>, Query(q): Query<FilesQ>, body: Body) -> Res<Json<Started>> {
    let mut stream = body.into_data_stream();
    let kind = match parse_kind(&q.kind) {
        Ok(k) if !q.group.trim().is_empty() && !q.name.trim().is_empty() => k,
        Ok(_) => {
            drain(stream).await;
            return Err(ApiError(StatusCode::BAD_REQUEST, "group and name are needed".into()));
        }
        Err(e) => {
            drain(stream).await;
            return Err(e.into());
        }
    };
    let cfg = app.cfg.clone();
    let (group, name, version) = (q.group.clone(), q.name.clone(), q.version.clone());
    let arriving = match blocking(move || import::arriving(&cfg, kind, &group, &name, &version)).await {
        Ok(a) => a,
        Err(e) => {
            drain(stream).await;
            return Err(ApiError(StatusCode::CONFLICT, e.1));
        }
    };
    let (arriving, sums) = read_files(&mut stream, move |r| {
        let sums = arriving.receive(r, &Default::default(), &mut |_| {});
        (arriving, sums)
    })
    .await?;
    let sums = match sums {
        Ok(s) => s,
        Err(e) => {
            drain(stream).await;
            return Err(ApiError(StatusCode::INSUFFICIENT_STORAGE, format!("{e:#}")));
        }
    };
    let cfg = app.cfg.clone();
    let name = q.name.clone();
    let title = format!("Adding {} to the shelf", [q.name.trim(), q.version.trim()].join(" ").trim());
    started(app.jobs.spawn(&title, None, move |ctx| {
        ctx.status("putting it on the shelf");
        let dst = arriving.settle(&ctx.cancel, &mut |p| ctx.progress(p))?;
        let mut db = Db::open_default()?;
        after_place(&cfg, &mut db, &dst, &sums, &ctx, "added to the shelf (unpacked on a PC)")?;
        Ok(format!("{name} is on the shelf"))
    }))
}

#[derive(Deserialize)]
struct AddUrlReq {
    url: String,
    kind: String,
    group: String,
    name: String,
    #[serde(default)]
    version: String,
    /// The game's web page (SFGHQ showcase...), kept in its info.
    #[serde(default)]
    page: String,
}

/// Add a game straight from a download link: the server downloads, unpacks and files it.
async fn add_url(State(app): State<App>, Json(r): Json<AddUrlReq>) -> Res<Json<Started>> {
    let kind = parse_kind(&r.kind)?;
    if r.group.trim().is_empty() || r.name.trim().is_empty() || r.url.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "link, group and name are needed".into()));
    }
    let cfg = app.cfg.clone();
    started(app.jobs.queue(&format!("Downloading {}", r.name), None, move |ctx| {
        let url = r.url.trim().to_string();
        ctx.status("downloading");
        let res = (|| {
            let file = source::fetch(&url, &ctx.cancel, &mut |p| ctx.progress(p))?;
            let (dst, sums) = import::place(&cfg, &file, kind, &r.group, &r.name, &r.version, "", &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
            let mut db = Db::open_default()?;
            let games = after_place(&cfg, &mut db, &dst, &sums, &ctx, "downloaded from its link")?;
            for g in &games {
                if !g.version.is_empty() {
                    // a version added from its own link keeps the link for itself
                    let mut own = steam_fan_core::own::info(g);
                    own.download = url.clone();
                    if !r.page.trim().is_empty() {
                        own.page = r.page.trim().to_string();
                    }
                    steam_fan_core::own::save_info(&cfg, g, &own)?;
                    continue;
                }
                let mut info = artwork::info(g);
                info.download = url.clone();
                if !r.page.trim().is_empty() {
                    info.page = r.page.trim().to_string();
                }
                artwork::save_info(&cfg, g, &info)?;
                source::save_stamp(&cfg, g, &mut info);
            }
            Ok(format!("{} is on the shelf", r.name))
        })();
        source::downloads_dir_clean();
        res
    }))
}

async fn verify(State(app): State<App>, Json(r): Json<IdQ>) -> Res<Json<Started>> {
    let cfg = app.cfg.clone();
    let id = r.id.clone();
    let g = blocking(move || find(&cfg, &id)).await?;
    let cfg = app.cfg.clone();
    started(app.jobs.queue(&format!("Verifying {}", g.full_name()), Some(&g.id.clone()), move |ctx| {
        let rep = integrity::verify_shelf(&cfg, &g, &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))?;
        let msg = rep.summary();
        Db::open_default()?.log(&g.id, &format!("verified on the server: {msg}"));
        if !rep.ok() {
            bail!("{msg}");
        }
        Ok(msg)
    }))
}

async fn jobs_list(State(app): State<App>) -> Json<Vec<jobs::JobView>> {
    Json(app.jobs.list())
}

#[derive(Deserialize)]
struct JobQ {
    id: u64,
}

async fn job_get(State(app): State<App>, Query(q): Query<JobQ>) -> Res<Json<jobs::JobView>> {
    app.jobs.get(q.id).map(Json).ok_or(ApiError(StatusCode::NOT_FOUND, "no such job".into()))
}

async fn job_cancel(State(app): State<App>, Json(q): Json<JobQ>) -> Json<bool> {
    Json(app.jobs.cancel(q.id))
}

// ---------------------------------------------------------------- what the PCs need in one go

#[derive(Serialize)]
struct Snapshot {
    version: &'static str,
    /// Every game and every version, with program, platform and date, as the PC stores them.
    games: Vec<Game>,
    /// Info of each library entry that has some (description, links, chosen version...).
    info: std::collections::BTreeMap<String, Info>,
    /// Pictures of each entry: kind and file date, so a PC fetches only new ones.
    art: std::collections::BTreeMap<String, Vec<(Art, i64)>>,
    /// Screenshot file names of each entry.
    screenshots: std::collections::BTreeMap<String, Vec<String>>,
    /// Each version's own info and pictures, by the version's id (only versions that have some).
    own: std::collections::BTreeMap<String, (Info, Vec<(Art, i64)>)>,
    /// Each version's own screenshots, by the version's id (only versions that have some).
    own_shots: std::collections::BTreeMap<String, Vec<String>>,
    /// The folders games are kept in, empty ones too (`fangames/Sonic/Classic`).
    folders: Vec<String>,
    /// The programs for other systems than the game's own, by the game's id.
    programs: BTreeMap<String, BTreeMap<System, String>>,
    /// Of these the ones for Windows: Steam-Fan 0.7.1 and older look here.
    windows: BTreeMap<String, String>,
}

/// One entry's info, pictures (with dates) and screenshots.
fn entry_parts(g: &Game) -> (Info, Vec<(Art, i64)>, Vec<String>) {
    let info = artwork::info(g);
    let pics = Art::all()
        .into_iter()
        .filter_map(|a| artwork::local(g, a).map(|p| (a, steam_fan_core::shelf::mtime(&p) / 1_000_000_000)))
        .collect();
    let shots = artwork::screenshots(g).iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
    (info, pics, shots)
}

/// Where a game is downloaded from is the server's business (a link can be a private one).
fn without_link(guest: Option<guests::Guest>, i: &mut Info) {
    if guest.is_some() {
        i.download.clear();
        i.download_stamp.clear();
    }
}

/// The whole library for a PC: it keeps this, and asks for files and pictures as needed.
async fn snapshot(State(app): State<App>, guest: Option<Extension<guests::Guest>>) -> Res<Json<Snapshot>> {
    let guest = guest.map(|g| g.0);
    blocking(move || {
        let db = Db::open_default()?;
        let (games, folders) = (guests::seen(guest, db.games()?), db.folders()?);
        let mut info: std::collections::BTreeMap<String, Info> = Default::default();
        let (mut art, mut screenshots) = (std::collections::BTreeMap::new(), std::collections::BTreeMap::new());
        let (mut own, mut own_shots) = (std::collections::BTreeMap::new(), std::collections::BTreeMap::new());
        for t in library::titles(games.clone()) {
            let id = t.id();
            for v in &t.versions {
                let (mut i, pics) = steam_fan_core::own::parts(v);
                without_link(guest, &mut i);
                if i != Info::default() || !pics.is_empty() {
                    own.insert(v.id.clone(), (i, pics));
                }
                let shots = artwork::shot_names(artwork::Shots::Version(v));
                if !shots.is_empty() {
                    own_shots.insert(v.id.clone(), shots);
                }
            }
            let (mut i, pics, shots) = entry_parts(&t.game);
            without_link(guest, &mut i);
            if i != Info::default() {
                info.insert(id.clone(), i);
            }
            if !pics.is_empty() {
                art.insert(id.clone(), pics);
            }
            if !shots.is_empty() {
                screenshots.insert(id, shots);
            }
        }
        let programs: BTreeMap<String, BTreeMap<System, String>> = games.iter().map(|g| (g.id.clone(), programs::all(&app.cfg, g))).filter(|(_, p)| !p.is_empty()).collect();
        let windows = programs.iter().filter_map(|(id, p)| Some((id.clone(), p.get(&System::Windows)?.clone()))).collect();
        Ok(Json(Snapshot { version: VERSION, games, info, art, screenshots, own, own_shots, folders, programs, windows }))
    })
    .await
}

#[derive(Serialize)]
struct Entry {
    info: Info,
    art: Vec<(Art, i64)>,
    screenshots: Vec<String>,
}

/// One entry's part of the snapshot, after a PC changed its pictures or info.
async fn entry(State(app): State<App>, Query(q): Query<IdQ>) -> Res<Json<Entry>> {
    blocking(move || {
        let g = find(&app.cfg, &q.id)?;
        if is_own(&q.own) {
            let (info, art) = steam_fan_core::own::parts(&g);
            return Ok(Json(Entry { info, art, screenshots: artwork::shot_names(artwork::Shots::Version(&g)) }));
        }
        let (info, art, screenshots) = entry_parts(&g);
        Ok(Json(Entry { info, art, screenshots }))
    })
    .await
}

// ---------------------------------------------------------------- saves

/// A game's save area on the shelf, for a PC to sync with.
fn save_root(cfg: &Config, id: &str) -> Result<PathBuf> {
    // an emulator's saves, states and settings
    if let Some((emu, os)) = emulators::parse_remote_id(id) {
        return Ok(emulators::shelf_data(cfg, emu, os));
    }
    Ok(find(cfg, id)?.save_path(cfg))
}

// ---------------------------------------------------------------- emulators

async fn emulators_list(State(app): State<App>) -> Res<Json<Vec<emulators::OnShelf>>> {
    blocking(move || Ok(Json(emulators::on_shelf(&app.cfg)))).await
}

/// Keys, firmware and BIOS files the emulators on the shelf have.
async fn system_files_list(State(app): State<App>) -> Res<Json<Vec<steam_fan_core::system_files::Have>>> {
    blocking(move || Ok(Json(steam_fan_core::system_files::state(&app.cfg)))).await
}

#[derive(Deserialize)]
struct SysFileQ {
    id: String,
    kind: String,
    #[serde(default)]
    name: String,
}

/// A keys, firmware or BIOS file (or a zip with them) sent by a PC: its files put in place.
async fn system_file_add(State(app): State<App>, Query(q): Query<SysFileQ>, body: Body) -> Res<Json<Started>> {
    let (Some(d), Some(n)) = (emulators::def(&q.id), steam_fan_core::system_files::need(&q.id, &q.kind)) else {
        drain(body.into_data_stream()).await;
        return Err(anyhow::anyhow!("{} needs no {}", q.id, q.kind).into());
    };
    let f = save_upload(&app.data, &q.name, body).await?;
    let cfg = app.cfg.clone();
    let file = f.clone();
    let r = app.jobs.queue(&format!("Adding {}'s {} to the shelf", d.name, n.in_text()), None, move |ctx| {
        let res = steam_fan_core::system_files::add(&cfg, d.id, n.kind, &file, &ctx.cancel);
        remove_upload(&file);
        res
    });
    if r.is_err() {
        remove_upload(&f);
    }
    started(r)
}

#[derive(Deserialize)]
struct EmuReq {
    id: String,
    os: String,
    /// its line of test builds (Ryujinx's "canary") instead of its releases
    #[serde(default)]
    channel: Option<String>,
}

fn emu_def(id: &str, os: &str) -> Result<&'static emulators::Def> {
    let d = emulators::def(id).with_context(|| format!("no emulator called {id}"))?;
    if !["linux", "windows", "macos"].contains(&os) {
        bail!("no system called {os}");
    }
    Ok(d)
}

/// Download the newest release of an emulator for a system onto the shelf.
async fn emulator_get(State(app): State<App>, Json(r): Json<EmuReq>) -> Res<Json<Started>> {
    let d = emu_def(&r.id, &r.os).map_err(ApiError::from)?;
    let cfg = app.cfg.clone();
    let os = r.os.clone();
    started(app.jobs.queue(&format!("Getting {} for {os}", d.name), None, move |ctx| {
        emulators::get(&cfg, d, &os, r.channel.as_deref(), &ctx.cancel, &mut |s| ctx.status(s), &mut |p| ctx.progress(p))
    }))
}

#[derive(Deserialize)]
struct EmuFileQ {
    id: String,
    os: String,
    #[serde(default)]
    name: String,
    /// the release it is, when the PC downloaded it
    #[serde(default)]
    version: String,
}

/// An emulator a PC sends (an AppImage, an archive), for the shelf.
async fn emulator_file(State(app): State<App>, Query(q): Query<EmuFileQ>, body: Body) -> Res<Json<Started>> {
    let d = match emu_def(&q.id, &q.os) {
        Ok(d) => d,
        Err(e) => {
            drain(body.into_data_stream()).await;
            return Err(e.into());
        }
    };
    let f = save_upload(&app.data, &q.name, body).await?;
    let cfg = app.cfg.clone();
    let os = q.os.clone();
    let file = f.clone();
    let version = Some(q.version.trim().to_string()).filter(|v| !v.is_empty()).unwrap_or_else(|| emulators::BY_HAND.to_string());
    let r = app.jobs.queue(&format!("Putting {} for {os} on the shelf", d.name), None, move |ctx| {
        let res = emulators::place(&cfg, d, &os, &file, &version, &ctx.cancel, &mut |p| ctx.progress(p));
        remove_upload(&file);
        res.map(|_| format!("{} for {os} is on the shelf", d.name))
    });
    if r.is_err() {
        remove_upload(&f);
    }
    started(r)
}

async fn saves_list(State(app): State<App>, guest: Option<Extension<guests::Guest>>, Query(q): Query<IdQ>) -> Res<Json<Vec<FileOut>>> {
    blocking(move || {
        let root = save_root(&app.cfg, &q.id)?;
        let mut files = if root.is_dir() { list_files(&root, None)? } else { vec![] };
        if let Some(Extension(g)) = guest {
            files.retain(|f| g.may_have(&app.cfg, &q.id, &f.path));
        }
        Ok(Json(files))
    })
    .await
}

async fn save_get(State(app): State<App>, guest: Option<Extension<guests::Guest>>, Query(q): Query<FileQ>, req: Request) -> Res<Response> {
    let cfg = app.cfg.clone();
    if guest.is_some_and(|g| !g.may_have(&cfg, &q.id, &q.path)) {
        return Err(ApiError(StatusCode::FORBIDDEN, NO_SAVES.into()));
    }
    let p = blocking(move || resolve(&save_root(&cfg, &q.id)?, &q.path)).await?;
    serve(p, req).await
}

#[derive(Deserialize)]
struct SavePutQ {
    id: String,
    path: String,
    /// The file's date on the PC (seconds), kept so both sides agree which is newer.
    #[serde(default)]
    mtime: i64,
    /// The same for all files a PC sends at one go.
    #[serde(default)]
    batch: String,
}

/// A save file from a PC. An older copy is replaced; the saves as they were stay in the game's
/// history (`save_history`).
async fn save_put(State(app): State<App>, Query(q): Query<SavePutQ>, body: Bytes) -> Res<Json<&'static str>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let root = save_root(&cfg, &q.id)?;
        let rel = Path::new(&q.path);
        if q.path.is_empty() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            bail!("bad save path");
        }
        let dst = root.join(rel);
        std::fs::create_dir_all(dst.parent().unwrap())?;
        let tmp = dst.with_file_name(format!(".{}.steam-fan-part", dst.file_name().unwrap().to_string_lossy()));
        std::fs::write(&tmp, &body)?;
        if q.mtime > 0 {
            let f = std::fs::File::options().write(true).open(&tmp)?;
            f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(q.mtime as u64))?;
        }
        save_history::before(&cfg, &q.id, || find(&cfg, &q.id), &q.path, &q.batch);
        std::fs::rename(&tmp, &dst)?;
        Ok(Json("saved"))
    })
    .await
}

#[derive(Deserialize)]
struct HistoryQ {
    id: String,
    /// The PC's system: an emulator's data is kept for each.
    os: String,
    #[serde(default)]
    key: String,
}

/// A game's earlier saves.
async fn history_list(State(app): State<App>, Query(q): Query<HistoryQ>) -> Res<Json<save_history::State>> {
    blocking(move || Ok(Json(save_history::on_shelf(&app.cfg, &find(&app.cfg, &q.id)?, &q.os)?))).await
}

/// Back to one of them. The PC then fetches what changed like any newer save.
async fn history_back(State(app): State<App>, Json(q): Json<HistoryQ>) -> Res<Json<save_history::Changed>> {
    blocking(move || {
        let g = find(&app.cfg, &q.id)?;
        let c = save_history::back_on_shelf(&app.cfg, &g, &q.os, &q.key)?;
        Db::open_default()?.log(&g.id, "went back to an earlier save");
        Ok(Json(c))
    })
    .await
}

// ---------------------------------------------------------------- moving and grouping

#[derive(Deserialize)]
struct RelocateReq {
    id: String,
    kind: String,
    group: String,
    name: String,
    /// Move only this version (the entry's own id names it), as this version.
    #[serde(default)]
    version: String,
    /// Move the whole game with all its versions.
    #[serde(default)]
    whole: bool,
}

async fn relocate(State(app): State<App>, Json(r): Json<RelocateReq>) -> Res<Json<String>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let kind = parse_kind(&r.kind)?;
        let mut db = Db::open_default()?;
        let id = if r.whole {
            library::relocate_title(&cfg, &mut db, &find_title(&r.id)?, kind, &r.group, &r.name)?
        } else {
            library::relocate(&cfg, &mut db, &find(&cfg, &r.id)?, kind, &r.group, &r.name, &r.version)?
        };
        Ok(Json(id))
    })
    .await
}

// ---------------------------------------------------------------- folders

#[derive(Deserialize)]
struct FolderReq {
    kind: String,
    /// `Sonic`, or `Sonic/Classic`
    path: String,
    /// The new name (rename only).
    #[serde(default)]
    name: String,
    /// Delete only: with the other files in it, into the trash.
    #[serde(default)]
    all: bool,
}

/// What a folder without games still holds.
async fn folder_left(State(app): State<App>, Query(r): Query<FolderReq>) -> Res<Json<folders::Left>> {
    blocking(move || Ok(Json(folders::left_in(&app.cfg, parse_kind(&r.kind)?, &r.path)?))).await
}

async fn folder_make(State(app): State<App>, Json(r): Json<FolderReq>) -> Res<Json<String>> {
    let cfg = app.cfg.clone();
    blocking(move || Ok(Json(folders::make(&cfg, &mut Db::open_default()?, parse_kind(&r.kind)?, &r.path)?))).await
}

async fn folder_rename(State(app): State<App>, Json(r): Json<FolderReq>) -> Res<Json<String>> {
    let cfg = app.cfg.clone();
    blocking(move || Ok(Json(folders::rename(&cfg, &mut Db::open_default()?, parse_kind(&r.kind)?, &r.path, &r.name)?))).await
}

async fn folder_delete(State(app): State<App>, Json(r): Json<FolderReq>) -> Res<Json<String>> {
    let cfg = app.cfg.clone();
    blocking(move || Ok(Json(folders::delete(&cfg, &mut Db::open_default()?, parse_kind(&r.kind)?, &r.path, r.all)?))).await
}

// ---------------------------------------------------------------- the shelf's trash

async fn trash_list(State(app): State<App>) -> Res<Json<Vec<trash::Entry>>> {
    let cfg = app.cfg.clone();
    blocking(move || Ok(Json(trash::list(&cfg)?))).await
}

#[derive(Deserialize)]
struct TrashRemoveReq {
    id: String,
    /// One version's id; none: the game with all its versions.
    #[serde(default)]
    version: Option<String>,
}

async fn trash_remove(State(app): State<App>, Json(r): Json<TrashRemoveReq>) -> Res<Json<trash::Entry>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let mut db = Db::open_default()?;
        Ok(Json(trash::put_away(&cfg, &mut db, &find_title(&r.id)?, r.version.as_deref())?))
    })
    .await
}

#[derive(Deserialize)]
struct TrashKeyReq {
    /// The entry; none (for delete): all of them.
    #[serde(default)]
    key: Option<String>,
}

async fn trash_restore(State(app): State<App>, Json(r): Json<TrashKeyReq>) -> Res<Json<String>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let key = r.key.context("which one? (key)")?;
        let mut db = Db::open_default()?;
        Ok(Json(trash::restore(&cfg, &mut db, &key)?))
    })
    .await
}

async fn trash_delete(State(app): State<App>, Json(r): Json<TrashKeyReq>) -> Res<Json<Started>> {
    let cfg = app.cfg.clone();
    let title = if r.key.is_some() { "Deleting a game in the shelf's trash for good" } else { "Emptying the shelf's trash" };
    started(app.jobs.spawn(title, None, move |_| trash::delete(&cfg, r.key.as_deref())))
}

#[derive(Deserialize)]
struct SeparateReq {
    id: String,
    separate: bool,
}

async fn set_separate(State(app): State<App>, Json(r): Json<SeparateReq>) -> Res<Json<&'static str>> {
    let cfg = app.cfg.clone();
    blocking(move || {
        let mut db = Db::open_default()?;
        library::set_separate(&cfg, &mut db, &find(&cfg, &r.id)?, r.separate)?;
        Ok(Json("saved"))
    })
    .await
}

/// A newer server program from a PC: checked, kept, and started in this one's place.
async fn server_update(State(app): State<App>, program: Bytes) -> Res<Json<selfupdate::BuildInfo>> {
    let jobs: Vec<String> = app.jobs.list().into_iter().filter(|j| !j.done).map(|j| j.title).collect();
    match selfupdate::receive(&app.data, &jobs, program).await {
        Ok(i) => Ok(Json(i)),
        Err((busy, why)) => Err(ApiError(if busy { StatusCode::CONFLICT } else { StatusCode::BAD_REQUEST }, why)),
    }
}

// ---------------------------------------------------------------- the server

fn router(app: App) -> Router {
    let private = Router::new()
        .route("/library", get(library_list))
        .route("/game", get(game_details))
        .route("/manifest", get(manifest))
        .route("/file", get(file))
        .route("/art", get(art_get).put(art_put).delete(art_delete))
        .route("/screenshot", post(screenshot_add).delete(screenshot_delete))
        .route("/info", put(info_put))
        .route("/set-version", post(set_version))
        .route("/set-newest", post(set_newest))
        .route("/page-images", get(page_images))
        .route("/screenshots-from-urls", post(screenshots_from_urls))
        .route("/refresh", post(refresh))
        .route("/artwork", post(artwork_job))
        .route("/redownload", post(redownload))
        .route("/redownload-file", post(redownload_file))
        .route("/check-update", post(check_update))
        .route("/check-updates", post(check_updates))
        .route("/updates", get(updates_list))
        .route("/game-update", get(game_update_here).post(game_update))
        .route("/game-update/check", post(game_update_check))
        .route("/game-update/undo", post(game_update_undo))
        .route("/mods", get(mods_list).post(mod_add))
        .route("/mods/notes", get(mods_notes))
        .route("/extras", get(extras_list))
        .route("/kept", get(kept_list).post(kept_add))
        .route("/kept/files", get(kept_files))
        .route("/kept/remove", post(kept_remove))
        .route("/kept/sort", post(kept_sort))
        .route("/kept/rename", post(kept_rename))
        .route("/game-files", post(game_files_put))
        .route("/game-files/remove", post(game_files_remove))
        .route("/game-files/rename", post(game_files_rename))
        .route("/recomp", get(recomp_get).post(recomp_put))
        .route("/programs", get(programs_get).post(programs_put))
        .route("/programs/remove", post(programs_remove))
        .route("/mods/remove", post(mod_remove))
        .route("/import", post(import_upload))
        .route("/import-files", post(import_files))
        .route("/add-url", post(add_url))
        .route("/verify", post(verify))
        .route("/jobs", get(jobs_list))
        .route("/job", get(job_get))
        .route("/job/cancel", post(job_cancel))
        .route("/devices", get(devices))
        .route("/guests", get(guests_get).post(guests_set))
        .route("/snapshot", get(snapshot))
        .route("/entry", get(entry))
        .route("/saves", get(saves_list))
        .route("/save", get(save_get).put(save_put))
        .route("/save-history", get(history_list))
        .route("/save-history/back", post(history_back))
        .route("/relocate", post(relocate))
        .route("/set-separate", post(set_separate))
        .route("/emulators", get(emulators_list))
        .route("/emulator-get", post(emulator_get))
        .route("/emulator-file", post(emulator_file))
        .route("/emulator-system", get(system_files_list).post(system_file_add))
        .route("/folders/make", post(folder_make))
        .route("/folders/rename", post(folder_rename))
        .route("/folders/delete", post(folder_delete))
        .route("/folders/left", get(folder_left))
        .route("/trash", get(trash_list))
        .route("/trash/remove", post(trash_remove))
        .route("/trash/restore", post(trash_restore))
        .route("/trash/delete", post(trash_delete))
        .layer(middleware::from_fn_with_state(app.clone(), require_token))
        // an update waits for these (a PC copying a game isn't cut off)
        .layer(middleware::from_fn(selfupdate::count));
    let update = Router::new().route("/server-update", post(server_update)).layer(middleware::from_fn_with_state(app.clone(), require_token));
    let open = Router::new().route("/health", get(health)).route("/pair", post(pair));
    Router::new()
        .nest("/api", private.merge(open).merge(update))
        .route("/", get(|| async { "Steam-Fan-Server. The API is under /api; pair a PC with: steam-fan-server pair\n" }))
        // pictures and info; game uploads stream and aren't limited
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(app)
}

/// Reads the shelf now and then, and asks download links for updates.
async fn scheduler(app: App, s: Settings) {
    let start = jobs::now();
    let (mut last_scan, mut last_check) = (0u64, start);
    loop {
        let now = jobs::now();
        let scan_due = last_scan == 0 || (s.scan_minutes > 0 && now - last_scan >= s.scan_minutes * 60);
        if scan_due {
            last_scan = now;
            let _ = start_refresh(&app, false);
            // what waited its 30 days in the trash
            let cfg = app.cfg.clone();
            tokio::task::spawn_blocking(move || trash::purge(&cfg));
        }
        // the first update check 5 minutes after start, when the shelf has been read
        let first = last_check == start && now - start >= 300;
        if s.update_hours > 0 && (first || now - last_check >= s.update_hours * 3600) {
            last_check = now;
            let _ = start_check_all(&app, s.auto_update);
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

fn main() -> Result<()> {
    // what this program is: answered before anything else is touched (the server asks a program
    // a PC sent this way before it takes it)
    match std::env::args().nth(1).as_deref() {
        Some("build-info") => {
            println!("{}", serde_json::to_string(&selfupdate::info())?);
            return Ok(());
        }
        Some("--version") => {
            println!("steam-fan-server {VERSION} (code {}, built {})", selfupdate::STAMP, selfupdate::built());
            return Ok(());
        }
        _ => {}
    }
    let (cfg, settings, data) = setup();
    let auth = auth::Auth::new(&data.join("server"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("serve") => {}
        Some("pair") => {
            let code = auth.new_code()?;
            println!("Pairing code: {code}  (valid 10 minutes; type it into Steam-Fan on the PC)");
            return Ok(());
        }
        Some("guest") => {
            let g = match args.get(1).map(String::as_str) {
                None if !auth.guests().code.is_empty() => auth.guests(),
                None | Some("new") => auth.new_guest_code(true)?,
                Some("off") => auth.new_guest_code(false)?,
                Some(other) => bail!("unknown: {other}. Use guest, guest new or guest off"),
            };
            if g.code.is_empty() {
                println!("There's no guest code now. PCs that are guests already stay so: `revoke <name>` removes one");
            } else {
                println!("Guest code: {}  (it stays the same; a PC paired with it can download and play games, and change nothing here)", g.code);
            }
            return Ok(());
        }
        Some("devices") => {
            for d in auth.devices() {
                println!("{}{}  paired {}  last seen {}", d.name, if d.guest { "  (guest)" } else { "" }, d.paired, d.last_seen);
            }
            return Ok(());
        }
        Some("revoke") => {
            let name = args.get(1).context("usage: steam-fan-server revoke <name>")?;
            println!("{}", if auth.revoke(name)? { "unpaired" } else { "no device with that name" });
            return Ok(());
        }
        Some(other) => bail!("unknown command {other}: use serve, pair, guest, devices or revoke"),
    }

    // a newer program sent by a PC runs instead of this one (this call doesn't come back then)
    selfupdate::pick(&data);
    // the shelf is this computer's own disk: games are unpacked on it and moved into place
    import::unpack_on_shelf();
    eprintln!("Steam-Fan-Server {VERSION} (code {}{})", selfupdate::STAMP, if std::env::var_os("SF_PICKED").is_some() { ", sent by a PC" } else { "" });
    eprintln!("  shelf: {} ({})", cfg.shelf, if cfg.shelf_online() { "found" } else { "EMPTY OR MISSING: check the volume" });
    eprintln!("  data:  {}", data.display());
    eprintln!(
        "  reading the shelf every {} min, update checks every {} h, auto update: {}",
        settings.scan_minutes,
        settings.update_hours,
        if settings.auto_update { "replace" } else { "off (report only)" }
    );
    if auth.devices().is_empty() && std::env::var("SF_TOKEN").map_or(true, |t| t.trim().is_empty()) {
        let code = auth.new_code()?;
        eprintln!("  no PC is paired yet. Pairing code: {code} (valid 10 minutes; later: steam-fan-server pair)");
    }
    let app = App {
        cfg: Arc::new(cfg),
        jobs: Arc::new(jobs::Jobs::default()),
        updates: Arc::new(updates::Updates::load(&data.join("server/updates.json"))),
        auth: Arc::new(auth),
        data: Arc::new(data),
    };
    let port = settings.port;
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(async move {
        tokio::spawn(scheduler(app.clone(), settings));
        let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await.with_context(|| format!("cannot listen on port {port}"))?;
        eprintln!("  listening on port {port}");
        // the only server on this data folder now: what a stopped one left half unpacked goes
        steam_fan_core::import::clean_temp();
        steam_fan_core::import::clean_incoming(&app.cfg);
        // and files uploaded for jobs a restart cut off (nothing is being uploaded yet)
        steam_fan_core::import::clear_away(&app.data.join("uploads"));
        selfupdate::confirm_soon(&app.data);
        axum::serve(listener, router(app))
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn paths_stay_inside_the_game() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("game");
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(root.join("data/a.wav"), b"x").unwrap();
        fs::write(t.path().join("secret"), b"x").unwrap();
        assert!(resolve(&root, "data/a.wav").is_ok());
        assert!(resolve(&root, "../secret").is_err());
        assert!(resolve(&root, "/etc/passwd").is_err());
        assert!(resolve(&root, "").is_err());
        assert!(resolve(&root, "data").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(t.path().join("secret"), root.join("link")).unwrap();
            assert!(resolve(&root, "link").is_err(), "a link pointing outside is refused");
        }
        let single = t.path().join("SM63.exe");
        fs::write(&single, b"MZ").unwrap();
        assert_eq!(resolve(&single, "SM63.exe").unwrap(), single);
        assert!(resolve(&single, "other.exe").is_err());
    }

    #[test]
    fn file_list_skips_nas_files_and_keeps_checksums() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        fs::create_dir_all(root.join("@eaDir")).unwrap();
        fs::write(root.join("@eaDir/thumb"), b"x").unwrap();
        fs::write(root.join("game.exe"), b"MZ12").unwrap();
        fs::write(root.join("old.dat"), b"changed size").unwrap();
        let mut m = integrity::Manifest::new();
        m.insert("game.exe".into(), (4, "aa".into()));
        m.insert("old.dat".into(), (3, "bb".into()));
        let files = list_files(root, Some(&m)).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "game.exe");
        assert_eq!(files[0].sha256.as_deref(), Some("aa"));
        assert_eq!(files[1].sha256, None, "a stale checksum isn't passed on");
    }

    #[test]
    fn names_and_kinds() {
        assert_eq!(safe_name("../../etc/x.zip", "u"), "x.zip");
        assert_eq!(safe_name("C:\\Users\\a\\sqc.zip", "u"), "sqc.zip");
        assert_eq!(safe_name(".hidden", "u"), "u");
        assert_eq!(parse_kind("Fan").unwrap(), Kind::Fan);
        assert_eq!(parse_kind("non-steam").unwrap(), Kind::NonSteam);
        assert_eq!(parse_kind("recomp").unwrap(), Kind::Recomp);
        assert!(parse_kind("steam").is_err());
        assert_eq!(parse_art("Cover").unwrap(), Art::Cover);
    }
}
