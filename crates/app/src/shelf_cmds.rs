//! The commands that show and change what's on the shelf: everything the window can do there.
//! Each returns the exit code. Whoever runs them from a script can have the answers as JSON.

use crate::cli::{fail, find, find_title, fresh, setup};
use crate::work::Work;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::io::{IsTerminal, Write};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use steam_fan_core::artwork::{self, Art};
use steam_fan_core::transfer::{self, human};
use steam_fan_core::{folders, game_files, import, library, own, programs, remote, running, sorting, steam, trash, Config, Db, Game, Kind};

/// Exit code: it has to be told where a game belongs.
const WHERE: i32 = 3;

fn json(v: &impl Serialize) -> i32 {
    match serde_json::to_string_pretty(v) {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(e) => fail(e.into()),
    }
}

fn ended(r: Result<()>) -> i32 {
    r.map_or_else(fail, |()| 0)
}

fn told(r: Result<String>) -> i32 {
    match r {
        Ok(m) => {
            println!("{m}");
            0
        }
        Err(e) => fail(e),
    }
}

/// Only who keeps the shelf changes it: said before anything happens.
fn mine_to_change(cfg: &Config) -> Result<()> {
    if cfg.guest() {
        bail!("{}", remote::GUEST_NO);
    }
    Ok(())
}

fn kind_of(s: &str) -> Result<Kind> {
    Kind::from_prefix(s.trim()).context("the kind is fan, nonsteam, recomp or rom")
}

fn count(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

// ---------------------------------------------------------------- what's there

#[derive(Serialize)]
struct Row {
    id: String,
    name: String,
    title: String,
    kind: &'static str,
    /// Its folder on the shelf, as `move --to` and `folder` take it.
    folder: String,
    version: String,
    on_pc: bool,
    /// Something in it can be started.
    playable: bool,
    /// Only an archive that couldn't be unpacked.
    packed: bool,
    program: String,
}

fn row(cfg: &Config, g: &Game) -> Row {
    Row {
        id: g.id.clone(),
        name: g.name.clone(),
        title: library::title_of(g),
        kind: g.kind.prefix(),
        folder: folder_of(g),
        version: g.version.clone(),
        on_pc: library::is_installed(cfg, g),
        playable: g.kind == Kind::Steam || steam_fan_core::programs::plays(g),
        packed: g.packed,
        program: g.program.clone(),
    }
}

/// The folder a game is in: `Sonic The Hedgehog`, `Switch/Mario`.
fn folder_of(g: &Game) -> String {
    let rel = g.title_rel();
    let up = rel.rsplit_once('/').map_or("", |x| x.0);
    match g.kind {
        Kind::Rom if up.is_empty() => g.system.clone(),
        Kind::Rom => format!("{}/{up}", g.system),
        _ => up.to_string(),
    }
}

pub struct Only<'a> {
    pub text: Option<&'a str>,
    pub installed: bool,
    pub kind: Option<&'a str>,
    pub group: Option<&'a str>,
    pub packed: bool,
}

pub fn list(o: Only, as_json: bool) -> i32 {
    let Ok((cfg, db)) = setup() else { return 2 };
    let kind = match o.kind.map(|k| if k == "steam" { Ok(Kind::Steam) } else { kind_of(k) }).transpose() {
        Ok(k) => k,
        Err(e) => return fail(e),
    };
    let games = match db.games() {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    let text = o.text.map(str::to_lowercase);
    let group = o.group.map(|g| g.trim_matches('/').to_lowercase());
    let hits: Vec<&Game> = games
        .iter()
        .filter(|g| kind.is_none_or(|k| k == g.kind) && (!o.packed || g.packed))
        .filter(|g| text.as_ref().is_none_or(|t| g.id.to_lowercase().contains(t) || g.name.to_lowercase().contains(t)))
        .filter(|g| {
            let f = folder_of(g).to_lowercase();
            group.as_ref().is_none_or(|w| f == *w || f.starts_with(&format!("{w}/")))
        })
        .filter(|g| !o.installed || library::is_installed(&cfg, g))
        .collect();
    if as_json {
        return json(&hits.iter().map(|g| row(&cfg, g)).collect::<Vec<_>>());
    }
    for g in hits {
        println!("{:<4} {:<15} {}{}", if library::is_installed(&cfg, g) { "PC" } else { "" }, g.kind.prefix(), g.id, if g.packed { "  (packed)" } else { "" });
    }
    0
}

#[derive(Serialize)]
struct Overview {
    version: &'static str,
    shelf: String,
    shelf_online: bool,
    guest: bool,
    games: usize,
    kinds: Vec<(&'static str, usize)>,
    on_pc: usize,
    packed: usize,
    trash: Option<(usize, u64)>,
    steam_open: bool,
    jobs: Vec<Job>,
}

pub fn status(what: Option<&str>, as_json: bool) -> i32 {
    let Ok((cfg, db)) = setup() else { return 2 };
    match what {
        Some(w) => match about(&cfg, &db, w) {
            Ok(a) if as_json => json(&a),
            Ok(a) => {
                a.print();
                0
            }
            Err(e) => fail(e),
        },
        None => {
            cfg.recheck_shelf();
            let games = library::titles(db.games().unwrap_or_default());
            let online = cfg.shelf_online();
            let o = Overview {
                version: env!("CARGO_PKG_VERSION"),
                shelf: if cfg.servers.is_empty() { cfg.shelf().display().to_string() } else { cfg.shelf_via() },
                shelf_online: online,
                guest: cfg.guest(),
                games: games.len(),
                kinds: Kind::all().into_iter().map(|k| (k.label(), games.iter().filter(|t| t.game.kind == k).count())).filter(|k| k.1 > 0).collect(),
                on_pc: games.iter().filter(|t| std::iter::once(&t.game).chain(&t.versions).any(|g| library::is_installed(&cfg, g))).count(),
                packed: games.iter().filter(|t| t.game.packed).count(),
                trash: if online { trash::list(&cfg).ok().map(|l| (l.len(), l.iter().map(|e| e.size).sum())) } else { None },
                steam_open: steam::running(),
                jobs: busy(&cfg),
            };
            if as_json {
                return json(&o);
            }
            println!("Steam-Fan {}{}", o.version, if o.guest { ", a guest of this shelf (it's read-only here)" } else { "" });
            println!("  shelf   {}{}", o.shelf, if o.shelf_online { "" } else { "  (not reachable now)" });
            println!("  games   {}: {}", o.games, o.kinds.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", "));
            println!("  this PC {}", count(o.on_pc, "game"));
            if o.packed > 0 {
                println!("  packed  {} (download only: steam-fan list --packed)", o.packed);
            }
            if let Some((n, size)) = o.trash {
                println!("  trash   {}", if n == 0 { "empty".into() } else { format!("{n}, {}", human(size)) });
            }
            println!("  Steam   {}", if o.steam_open { "open" } else { "closed" });
            print_jobs(&o.jobs.iter().filter(|j| !j.done).collect::<Vec<_>>());
            0
        }
    }
}

#[derive(Serialize)]
struct About {
    #[serde(flatten)]
    row: Row,
    shown_in: String,
    versions: Vec<String>,
    /// Files and bytes on the shelf (None: it isn't reachable).
    files: Option<usize>,
    size: Option<u64>,
    extras: Option<usize>,
    /// Its programs, by system.
    programs: BTreeMap<programs::System, String>,
    local: String,
    last: Option<String>,
    info: artwork::Info,
    pictures: Vec<&'static str>,
    screenshots: usize,
    /// Why it can't be started ("": it can, or it has to be copied first).
    wont_start: String,
}

fn about(cfg: &Config, db: &Db, what: &str) -> Result<About> {
    let g = find(db, what)?;
    let t = find_title(db, &g.id)?;
    let files = if g.kind == Kind::Steam { None } else { game_files::list(cfg, &g).ok() };
    let kept = steam_fan_core::kept::look(cfg, &g).filter(|k| k.why.is_empty());
    Ok(About {
        shown_in: library::shown_group(&g),
        versions: t.versions.iter().map(|v| v.version.clone()).collect(),
        files: files.as_ref().map(Vec::len),
        size: files.as_ref().map(|f| f.iter().map(|f| f.size).sum()).or((g.size > 0).then_some(g.size)),
        extras: kept.map(|k| k.items.len()),
        programs: programs::look(cfg, &g).map(|s| s.programs.into_iter().map(|p| (p.system, p.program)).collect()).unwrap_or_default(),
        local: g.local_path(cfg).display().to_string(),
        last: db.last_event(&g.id).map(|e| format!("{}: {}", e.ts, e.msg)),
        info: own::effective_info(&t, &g),
        pictures: Art::all().into_iter().filter(|a| artwork::local(&g, *a).is_some()).map(Art::name).collect(),
        screenshots: artwork::shot_names(artwork::Shots::of(&g, !g.version.is_empty())).len(),
        wont_start: steam_fan_core::launch::unstartable(cfg, &g).unwrap_or_default(),
        row: row(cfg, &g),
    })
}

impl About {
    fn print(&self) {
        let r = &self.row;
        let line = |k: &str, v: &str| {
            if !v.trim().is_empty() {
                println!("  {k:<11} {}", v.trim());
            }
        };
        println!("{}{}", r.title, if r.version.is_empty() { String::new() } else { format!(" ({})", r.version) });
        line("id", &r.id);
        line("kind", r.kind);
        line("folder", &format!("{}{}", r.folder, if r.folder.ends_with(&self.shown_in) { String::new() } else { format!("  (shown in {})", self.shown_in) }));
        line("versions", &self.versions.join(", "));
        line("shelf", &match (self.files, self.size) {
            (Some(n), Some(s)) => format!("{}, {}", count(n, "file"), human(s)),
            (None, Some(s)) => human(s),
            _ => "can't be asked now".into(),
        });
        line("this PC", if r.on_pc { &self.local } else { "not here" });
        line("starts", if r.packed { "nothing: it's still packed (download only)" } else if r.program.is_empty() && r.kind != "steam" { "nothing was found to start" } else { &r.program });
        line("programs", &self.programs.iter().map(|(s, p)| format!("{} ({p})", s.name())).collect::<Vec<_>>().join(", "));
        line("extras", &self.extras.filter(|n| *n > 0).map(|n| n.to_string()).unwrap_or_default());
        line("pictures", &format!("{}{}", if self.pictures.is_empty() { "none".into() } else { self.pictures.join(", ") }, if self.screenshots > 0 { format!("; {}", count(self.screenshots, "screenshot")) } else { String::new() }));
        print_info(&self.info);
        line("last", self.last.as_deref().unwrap_or(""));
    }
}

fn print_info(i: &artwork::Info) {
    let line = |k: &str, v: &str| {
        if !v.trim().is_empty() {
            println!("  {k:<11} {}", v.trim());
        }
    };
    line("developer", &i.developer);
    line("released", &i.released);
    line("page", &i.page);
    line("download", &i.download);
    for l in &i.links {
        line("link", l);
    }
    line("collections", &i.tags.join(", "));
    let about = i.description.trim();
    if !about.is_empty() {
        let short: String = about.chars().take(300).collect();
        line("about", &format!("{}{}", short.replace('\n', "\n              "), if short.len() < about.len() { "…" } else { "" }));
    }
}

// ---------------------------------------------------------------- what's running

#[derive(Serialize)]
struct Job {
    /// `terminal`, `window` or `server`.
    by: String,
    title: String,
    status: String,
    done_bytes: u64,
    total_bytes: u64,
    fraction: Option<f32>,
    speed: Option<u64>,
    time_left: Option<u64>,
    waiting: bool,
    done: bool,
    error: Option<String>,
    #[serde(skip)]
    id: u64,
}

/// What the Steam-Fans on this PC are busy with, and the server.
fn busy(cfg: &Config) -> Vec<Job> {
    let mut out: Vec<Job> = running::others()
        .into_iter()
        .map(|w| Job { by: w.by, title: w.title, status: w.status, done_bytes: w.done_bytes, total_bytes: w.total_bytes, fraction: w.fraction, speed: w.speed, time_left: w.time_left, waiting: w.waiting, done: w.done, error: w.error, id: w.id })
        .collect();
    if cfg.server_mode() && !cfg.guest() {
        // (the server's part of an upload from here is that upload, not another one)
        let here: Vec<String> = out.iter().filter(|j| !j.done).map(|j| j.title.clone()).collect();
        for j in remote::jobs(cfg).unwrap_or_default().into_iter().filter(|j| !j.done && !here.contains(&j.title)) {
            out.push(Job { by: "server".into(), title: j.title, status: j.status, done_bytes: j.done_bytes, total_bytes: j.total_bytes, fraction: j.fraction, speed: None, time_left: None, waiting: j.waiting, done: false, error: None, id: j.id });
        }
    }
    out
}

fn print_jobs(jobs: &[&Job]) -> usize {
    for (n, j) in jobs.iter().enumerate() {
        let state = if let Some(e) = &j.error {
            format!("failed: {e}")
        } else if j.done {
            "done".into()
        } else if j.waiting {
            "waiting for its turn".into()
        } else if j.total_bytes > 0 {
            let p = transfer::Progress { done_bytes: j.done_bytes, total_bytes: j.total_bytes, ..Default::default() };
            format!("{:.0}%  {} of {}  {}", p.fraction() * 100.0, human(j.done_bytes), human(j.total_bytes), transfer::pace(&p, j.speed))
        } else if j.status.is_empty() {
            "starting".into()
        } else {
            j.status.clone()
        };
        println!("  {:>2}  {}  ({})\n      {state}", n + 1, j.title, if j.by == "window" { "the window" } else if j.by == "server" { "the server" } else { "a terminal" });
    }
    jobs.len()
}

pub fn jobs(stop: Option<&str>, watch: bool, as_json: bool) -> i32 {
    let Ok((cfg, _db)) = setup() else { return 2 };
    let all = busy(&cfg);
    if as_json {
        return json(&all);
    }
    let list: Vec<&Job> = all.iter().filter(|j| !j.done).collect();
    if let Some(want) = stop {
        let hit: Vec<&Job> = match want.trim().parse::<usize>() {
            Ok(n) => n.checked_sub(1).and_then(|n| list.get(n).copied()).into_iter().collect(),
            Err(_) => list.into_iter().filter(|j| j.title.to_lowercase().contains(&want.to_lowercase())).collect(),
        };
        return match hit[..] {
            [] => fail(anyhow::anyhow!("nothing like that is running")),
            [one] => {
                if one.by == "server" {
                    if let Err(e) = remote::job_cancel(&cfg, one.id) {
                        return fail(e);
                    }
                } else {
                    running::stop(one.id);
                }
                println!("Stopping: {}", one.title);
                0
            }
            _ => fail(anyhow::anyhow!("several are: give its number")),
        };
    }
    if !watch {
        if print_jobs(&list) == 0 {
            println!("Nothing is running.");
        }
        return 0;
    }
    // over and over in the same place, until nothing runs any more
    let live = std::io::stdout().is_terminal();
    let mut up = 0;
    loop {
        let list = busy(&cfg);
        if live && up > 0 {
            print!("\x1b[{up}A\x1b[J");
        }
        up = print_jobs(&list.iter().collect::<Vec<_>>()) * 2;
        let _ = std::io::stdout().flush();
        if list.iter().all(|j| j.done) {
            println!("Nothing is running any more.");
            return 0;
        }
        std::thread::sleep(std::time::Duration::from_secs(if live { 1 } else { 10 }));
    }
}

// ---------------------------------------------------------------- adding

pub struct Adding<'a> {
    pub kind: &'a str,
    pub group: Option<&'a str>,
    pub name: Option<&'a str>,
    pub version: &'a str,
    pub first: &'a str,
    pub password: &'a str,
    pub dry_run: bool,
    pub json: bool,
}

/// One download, and where it's going.
#[derive(Serialize)]
struct Planned {
    source: String,
    kind: &'static str,
    /// Empty: it isn't clear (`likely` are the ones it may belong in).
    folder: String,
    name: String,
    version: String,
    /// What the game that's there is called, when it gets versions with this one.
    #[serde(skip)]
    first: String,
    likely: Vec<String>,
    size: u64,
    /// Why it can't be unpacked ("": it can).
    packed: String,
    left_out: Vec<String>,
    #[serde(skip)]
    what: Option<Kind>,
}

fn plan(cfg: &Config, db: &Db, source: &str, a: &Adding) -> Result<Planned> {
    let src = std::path::absolute(source)?;
    let found = import::inspect(cfg, &src)?;
    let kind = if a.kind.is_empty() { found.kind } else { kind_of(a.kind)? };
    let name = a.name.map_or(found.name, str::to_string);
    let at = match a.group {
        Some(g) => sorting::Belongs { group: g.trim_matches('/').to_string(), sure: true, likely: vec![] },
        None => sorting::belongs(db, kind, &found.system, &name)?,
    };
    Ok(Planned {
        source: src.to_string_lossy().into_owned(),
        kind: kind.prefix(),
        folder: if at.sure { at.group } else { String::new() },
        likely: if at.sure { vec![] } else { at.likely },
        name,
        version: a.version.to_string(),
        first: a.first.to_string(),
        size: found.size,
        packed: if a.password.is_empty() { found.packed } else { String::new() },
        left_out: found.clutter,
        what: Some(kind),
    })
}

/// Ask which folder a game belongs in: a number from the list, or a folder's name.
fn ask_folder(p: &Planned) -> Option<String> {
    eprintln!("\nWhere does {} belong? ({})", p.name, p.kind);
    for (n, f) in p.likely.iter().enumerate() {
        eprintln!("  {:>2}  {f}", n + 1);
    }
    eprint!("Its number, or a folder's name (nothing: leave it): ");
    let _ = std::io::stderr().flush();
    let mut said = String::new();
    std::io::stdin().read_line(&mut said).ok()?;
    let said = said.trim();
    match said.parse::<usize>() {
        Ok(n) => n.checked_sub(1).and_then(|n| p.likely.get(n)).cloned(),
        Err(_) => (!said.is_empty()).then(|| said.trim_matches('/').to_string()),
    }
}

pub fn add(sources: &[String], a: Adding) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    if let Err(e) = mine_to_change(&cfg) {
        return fail(e);
    }
    if sources.len() > 1 && (a.name.is_some() || !a.version.is_empty()) {
        return fail(anyhow::anyhow!("--name and --version are for one game: add them one by one"));
    }
    let mut code = 0;
    let mut plans = vec![];
    for s in sources {
        match plan(&cfg, &db, s, &a) {
            Ok(p) => plans.push(p),
            Err(e) => code = fail(e.context(s.clone())),
        }
    }
    if a.dry_run && a.json {
        return json(&plans).max(code);
    }
    // all questions first: then it can run on its own
    let asks = !a.dry_run && std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    for p in plans.iter_mut().filter(|p| p.folder.is_empty() && asks) {
        p.folder = ask_folder(p).unwrap_or_default();
    }
    for p in &plans {
        if a.dry_run || p.folder.is_empty() {
            let file = Path::new(&p.source).file_name().map_or(p.source.clone(), |n| n.to_string_lossy().into_owned());
            println!("{file}\n  {} {} ({})", p.kind, p.name, human(p.size));
            if p.folder.is_empty() {
                println!("  it isn't clear which folder it belongs in: say so with --group \"…\"");
                if !p.likely.is_empty() {
                    println!("  the likely ones: {}", p.likely.join(", "));
                }
                code = WHERE;
            } else {
                println!("  goes into {}", p.folder);
            }
            if !p.packed.is_empty() {
                println!("  {}: it goes onto the shelf packed (download only), or give --password", p.packed);
            }
            if !p.left_out.is_empty() {
                println!("  {}", import::left_out(&p.left_out));
            }
        }
        if a.dry_run || p.folder.is_empty() {
            continue;
        }
        let w = Work::start(&format!("Adding {} to the shelf", [p.name.as_str(), &p.version].join(" ").trim()), "add", None);
        eprintln!("  as {} in {}", p.kind, p.folder);
        let r = put_on_shelf(&cfg, &mut db, p, a.password, &w);
        code = code.max(w.done(r));
        if w.cancel().is_cancelled() {
            break;
        }
    }
    code
}

fn put_on_shelf(cfg: &Config, db: &mut Db, p: &Planned, password: &str, w: &Work) -> Result<String> {
    let (src, kind) = (PathBuf::from(&p.source), p.what.unwrap_or(Kind::Fan));
    let (cancel, mut say, mut bar) = (w.cancel(), w.say(), w.bar());
    if kind.is_program() && !p.version.trim().is_empty() {
        // the game that's there becomes the first version
        let at = format!("{}/{}", p.folder, p.name);
        if let Some(g) = db.games()?.into_iter().find(|g| g.kind == kind && g.version.is_empty() && g.rel.eq_ignore_ascii_case(&at)) {
            say(&format!("{} becomes version {}", g.name, p.first));
            library::relocate(cfg, db, &g, kind, &p.folder, &p.name, &p.first)?;
        }
    }
    const THEN: &str = "`steam-fan sync` (Steam closed) puts it in Steam.";
    if cfg.server_mode() {
        // the server puts it on its shelf (unpacked here first, on the home network)
        let m = remote::import(cfg, db, &src, kind, &p.folder, &p.name, &p.version, password, &cancel, &mut say, &mut bar)?;
        return Ok(format!("{}. {THEN}", m.trim_end_matches('.')));
    }
    let (dst, sums) = import::place(cfg, &src, kind, &p.folder, &p.name, &p.version, password, &cancel, &mut say, &mut bar)?;
    say("reading the shelf");
    library::refresh_after_adding(cfg, db, &dst)?;
    let mut games: Vec<Game> = db.games()?.into_iter().filter(|g| g.shelf_path(cfg) == dst).collect();
    library::find_programs(cfg, db, &mut games, &[], false, |_| {})?;
    say("artwork");
    library::refresh_art(cfg, db, &games, true, false, |_| {});
    for g in &games {
        let _ = steam_fan_core::integrity::write(&steam_fan_core::integrity::manifest_path(cfg, g), &sums);
        db.log(&g.id, "added to the shelf");
    }
    Ok(format!("{} is on the shelf, at {}. {THEN}", p.name, dst.display()))
}

// ---------------------------------------------------------------- taking away, and back

pub fn delete(what: &str, version: Option<&str>) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let r = (|| {
        mine_to_change(&cfg)?;
        fresh(&cfg, &mut db)?;
        let t = find_title(&db, what)?;
        let one = match version {
            Some(v) => Some(a_version(&t, v)?.id.clone()),
            // (its own id says which)
            None => t.versions.iter().find(|v| v.id == what.trim()).map(|v| v.id.clone()),
        };
        trash::remove(&cfg, &mut db, &t, one.as_deref().filter(|_| t.versions.len() > 1))
    })();
    told(r.map(|m| format!("{m}\nBack again: steam-fan trash restore \"…\". Steam's library follows with `steam-fan sync` (Steam closed).")))
}

/// A version by its folder's name or what it's shown as.
fn a_version<'a>(t: &'a library::Title, v: &str) -> Result<&'a Game> {
    let v = v.trim();
    let hit = t.versions.iter().find(|x| x.version == v || x.id == v).or_else(|| t.versions.iter().find(|x| x.version_label().eq_ignore_ascii_case(v) || x.version.eq_ignore_ascii_case(v)));
    hit.with_context(|| {
        if t.versions.is_empty() {
            format!("{} isn't kept in versions", t.game.name)
        } else {
            format!("{} has no version {v}; it has {}", t.game.name, t.versions.iter().map(|x| x.version.as_str()).collect::<Vec<_>>().join(", "))
        }
    })
}

/// One thing in the trash, by its number in the list or its name.
fn in_trash<'a>(all: &'a [trash::Entry], want: &str) -> Result<&'a trash::Entry> {
    let want = want.trim();
    if let Some(e) = all.iter().find(|e| e.key == want) {
        return Ok(e);
    }
    if let Ok(n) = want.parse::<usize>() {
        return n.checked_sub(1).and_then(|n| all.get(n)).with_context(|| format!("there's no number {n} in the trash"));
    }
    let hits: Vec<_> = all.iter().filter(|e| e.name.eq_ignore_ascii_case(want)).collect();
    match hits[..] {
        [] => bail!("the trash has nothing called {want}"),
        [one] => Ok(one),
        _ => bail!("the trash has {} called {want}: give its number (steam-fan trash)", hits.len()),
    }
}

pub fn trash_list(as_json: bool) -> i32 {
    let Ok((cfg, db)) = setup() else { return 2 };
    let all = match trash::list(&cfg) {
        Ok(l) => l,
        Err(e) => return fail(e),
    };
    if as_json {
        return json(&all);
    }
    if all.is_empty() {
        println!("The trash is empty.");
    }
    for (n, e) in all.iter().enumerate() {
        println!("  {:>2}  {:<40} {:>8}  removed {}, for good on {}", n + 1, format!("{}{}", e.name, of(e)), human(e.size), day(&db, e.removed), day(&db, e.until));
    }
    0
}

fn day(db: &Db, at: u64) -> String {
    db.local_time(at as i64).split(' ').next().unwrap_or("").to_string()
}

/// What it was a part of.
fn of(e: &trash::Entry) -> String {
    let (what, game) = match e {
        e if !e.mod_of.is_empty() => ("a mod of", &e.mod_of),
        e if !e.extra_of.is_empty() => ("an extra of", &e.extra_of),
        e if !e.program_of.is_empty() => ("a program of", &e.program_of),
        e if !e.files_of.is_empty() && e.replaced => ("replaced in", &e.files_of),
        e if !e.files_of.is_empty() => ("from", &e.files_of),
        e if e.folder => return " (a folder)".into(),
        e if e.versions > 1 => return format!(" ({} versions)", e.versions),
        _ => return String::new(),
    };
    format!(" ({what} {game})")
}

pub fn trash_restore(what: &str) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    told(trash::list(&cfg).and_then(|all| trash::restore(&cfg, &mut db, &in_trash(&all, what)?.key)))
}

/// For good: only with `yes`. Nothing named: everything in it.
pub fn trash_delete(what: &[String], yes: bool) -> i32 {
    let Ok((cfg, _db)) = setup() else { return 2 };
    let r = (|| {
        let all = trash::list(&cfg)?;
        let go: Vec<&trash::Entry> = if what.is_empty() { all.iter().collect() } else { what.iter().map(|w| in_trash(&all, w)).collect::<Result<_>>()? };
        if go.is_empty() {
            println!("The trash is empty.");
            return Ok(());
        }
        if !yes {
            for e in &go {
                println!("  {}{}  {}", e.name, of(e), human(e.size));
            }
            bail!("these would be deleted for good, which can't be undone: add --yes to do it");
        }
        if what.is_empty() {
            println!("{}", trash::delete(&cfg, None)?);
        } else {
            for e in go {
                println!("{}", trash::delete(&cfg, Some(&e.key))?);
            }
        }
        Ok(())
    })();
    ended(r)
}

// ---------------------------------------------------------------- where games are

pub struct Moving<'a> {
    pub to: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub name: Option<&'a str>,
    /// Only shown there; its folder stays.
    pub softly: bool,
    /// Shown where its folder is again.
    pub back: bool,
}

pub fn relocate(what: &str, m: Moving) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let r = (|| {
        fresh(&cfg, &mut db)?;
        let t = find_title(&db, what)?;
        let shown = library::title_of(&t.game);
        if m.back {
            library::set_place(&cfg, &t, None)?;
            return Ok(format!("{shown} is shown where its folder is again: {}", folder_of(&t.game)));
        }
        let to = m.to.map(|g| g.trim_matches('/').to_string());
        if m.softly {
            let place = artwork::Place { group: to.context("where to? --to \"…\"")?, name: m.name.unwrap_or("").to_string(), ..Default::default() };
            let at = place.group.clone();
            library::set_place(&cfg, &t, Some(place))?;
            return Ok(format!("{shown} is shown in {at}; its folder stays in {}", folder_of(&t.game)));
        }
        mine_to_change(&cfg).context("--softly shows it somewhere else on this PC only")?;
        if to.is_none() && m.kind.is_none() && m.name.is_none() {
            bail!("where to? --to \"…\"");
        }
        let kind = m.kind.map(kind_of).transpose()?.unwrap_or(t.game.kind);
        let name = m.name.map_or_else(|| t.game.title_rel().rsplit('/').next().unwrap_or(&t.game.name).to_string(), str::to_string);
        let id = library::relocate_title(&cfg, &mut db, &t, kind, &to.unwrap_or_else(|| folder_of(&t.game)), &name)?;
        Ok(format!("Done: it's {id} now"))
    })();
    told(r)
}

pub fn folder_list(kind: Option<&str>, as_json: bool) -> i32 {
    let Ok((_cfg, db)) = setup() else { return 2 };
    #[derive(Serialize)]
    struct F {
        kind: &'static str,
        path: String,
        games: usize,
    }
    let r = (|| {
        let kind = kind.map(kind_of).transpose()?;
        let games = library::titles(db.games()?);
        let all: Vec<F> = folders::list(&db)?
            .into_iter()
            .filter(|f| kind.is_none_or(|k| k == f.kind))
            .map(|f| {
                let pre = format!("{}/", f.path);
                let n = games.iter().filter(|t| t.game.kind == f.kind).map(|t| folder_of(&t.game)).filter(|p| *p == f.path || p.starts_with(&pre)).count();
                F { kind: f.kind.prefix(), path: f.path, games: n }
            })
            .collect();
        if as_json {
            json(&all);
        } else {
            for f in all {
                println!("{:<9} {:<50} {}", f.kind, f.path, count(f.games, "game"));
            }
        }
        Ok(())
    })();
    ended(r)
}

/// `kind` left out: the kind that has a folder of that name.
fn folder_kind(db: &Db, kind: Option<&str>, path: &str) -> Result<(Kind, String)> {
    let path = path.trim_matches('/').to_string();
    if let Some(k) = kind {
        return Ok((kind_of(k)?, path));
    }
    let hits: Vec<folders::Folder> = folders::list(db)?.into_iter().filter(|f| f.path.eq_ignore_ascii_case(&path)).collect();
    match &hits[..] {
        [] => bail!("there's no folder {path} (see: steam-fan folder list)"),
        [one] => Ok((one.kind, one.path.clone())),
        _ => bail!("{path} is there for {}: say which with --kind", hits.iter().map(|f| f.kind.prefix()).collect::<Vec<_>>().join(" and ")),
    }
}

pub fn folder_make(kind: &str, path: &str) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let r = mine_to_change(&cfg).and_then(|()| folders::make(&cfg, &mut db, kind_of(kind)?, path));
    told(r.map(|p| format!("{p} is there now")))
}

pub fn folder_rename(kind: Option<&str>, path: &str, new: &str) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let r = (|| {
        mine_to_change(&cfg)?;
        fresh(&cfg, &mut db)?;
        let (kind, path) = folder_kind(&db, kind, path)?;
        let now = folders::rename(&cfg, &mut db, kind, &path, new)?;
        Ok(format!("{path} is {now} now, its games with it"))
    })();
    told(r)
}

pub fn folder_delete(kind: Option<&str>, path: &str, all: bool) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let r = (|| {
        mine_to_change(&cfg)?;
        fresh(&cfg, &mut db)?;
        let (kind, path) = folder_kind(&db, kind, path)?;
        // (one that holds games isn't deleted: said there, with how many)
        let pre = format!("{path}/");
        let games = db.games()?.iter().any(|g| g.kind == kind && format!("{}/", folder_of(g)).starts_with(&pre));
        let left = if games { Default::default() } else { folders::left_in(&cfg, kind, &path)? };
        if left.files > 0 && !all {
            bail!("{path} still holds {} that aren't games ({}): --all puts them into the shelf's trash with it", count(left.files, "file"), left.names.join(", "));
        }
        let gone = folders::delete(&cfg, &mut db, kind, &path, all)?;
        Ok(format!("The folder {gone} is gone{}", if left.files > 0 { "; what was in it is in the shelf's trash" } else { "" }))
    })();
    told(r)
}

// ---------------------------------------------------------------- versions

pub fn versions(what: &str, play: Option<&str>, newest: Option<&str>) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let r = (|| {
        if play.is_some() || newest.is_some() {
            fresh(&cfg, &mut db)?;
        }
        let t = find_title(&db, what)?;
        let all = library::titles(db.games()?);
        let beside = library::listed(&all, &t.id());
        if t.versions.is_empty() && !beside.is_empty() && play.is_none() && newest.is_none() {
            println!("{}", library::title_of(&t.game));
            println!("  {:<40} {}", library::title_of(&t.game), if library::is_installed(&cfg, &t.game) { "on this PC" } else { "" });
        } else if t.versions.is_empty() {
            bail!("{} isn't kept in versions (add one with: steam-fan add … --group … --name … --version …)", t.game.name);
        }
        if let Some(v) = newest {
            mine_to_change(&cfg)?;
            let v = if v.eq_ignore_ascii_case("auto") { String::new() } else { a_version(&t, v)?.version.clone() };
            library::set_newest(&cfg, &t, &v)?;
        }
        if let Some(v) = play {
            let v = if v.eq_ignore_ascii_case("newest") { String::new() } else { a_version(&t, v)?.version.clone() };
            library::set_version(&cfg, &t, &v)?;
        }
        if play.is_some() || newest.is_some() {
            artwork::mirror(&cfg, &t.game);
        }
        let t = find_title(&db, &t.id())?;
        if !t.versions.is_empty() {
            println!("{}", library::title_of(&t.game));
        }
        for (n, v) in t.versions.iter().enumerate() {
            let mut notes = vec![];
            if v.id == t.game.id {
                notes.push(if t.pinned { "Play uses this one (chosen)" } else { "Play uses this one" });
            }
            if n == 0 {
                notes.push(if t.newest_marked { "the newest (marked)" } else { "the newest" });
            }
            if library::is_installed(&cfg, v) {
                notes.push("on this PC");
            }
            if v.packed {
                notes.push("packed");
            }
            println!("  {:<40} {}", v.version, notes.join(", "));
        }
        for b in beside {
            let here = if library::is_installed(&cfg, &b.game) { ", on this PC" } else { "" };
            println!("  {:<40} a game of its own in this list: {}{here}", library::listed_label(&b.game), b.id());
        }
        Ok(())
    })();
    ended(r)
}

// ---------------------------------------------------------------- about it

#[derive(Default)]
pub struct Edit {
    pub version: Option<String>,
    pub title: Option<String>,
    pub about: Option<String>,
    pub developer: Option<String>,
    pub released: Option<String>,
    pub page: Option<String>,
    pub download: Option<String>,
    pub link: Vec<String>,
    pub unlink: Vec<String>,
    pub tag: Vec<String>,
    pub untag: Vec<String>,
}

impl Edit {
    /// Put what was given into a game's info. Did it change anything?
    fn apply(&self, i: &mut artwork::Info) -> bool {
        let was = i.clone();
        for (new, old) in [(&self.about, &mut i.description), (&self.developer, &mut i.developer), (&self.released, &mut i.released), (&self.page, &mut i.page), (&self.download, &mut i.download)] {
            if let Some(n) = new {
                *old = n.trim().to_string();
            }
        }
        let change = |list: &mut Vec<String>, add: &[String], take: &[String]| {
            list.retain(|x| !take.iter().any(|t| t.trim().eq_ignore_ascii_case(x)));
            for a in add.iter().map(|a| a.trim()).filter(|a| !a.is_empty()) {
                if !list.iter().any(|x| x.eq_ignore_ascii_case(a)) {
                    list.push(a.to_string());
                }
            }
        };
        change(&mut i.links, &self.link, &self.unlink);
        change(&mut i.tags, &self.tag, &self.untag);
        *i != was
    }

    fn nothing(&self) -> bool {
        self.title.is_none() && [&self.about, &self.developer, &self.released, &self.page, &self.download].iter().all(|x| x.is_none()) && [&self.link, &self.unlink, &self.tag, &self.untag].iter().all(|x| x.is_empty())
    }
}

/// A game's text, links and collections: shown, or changed.
pub fn edit(what: &str, mut e: Edit, as_json: bool) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let r = (|| {
        if !e.nothing() {
            fresh(&cfg, &mut db)?;
        }
        // (a longer text from a file: --about @text.txt)
        if let Some(f) = e.about.as_deref().and_then(|a| a.strip_prefix('@')) {
            e.about = Some(std::fs::read_to_string(f).with_context(|| format!("cannot read {f}"))?);
        }
        let t = find_title(&db, what)?;
        let id = t.id();
        if let Some(v) = &e.version {
            let v = a_version(&t, v)?;
            if e.title.is_some() || !e.tag.is_empty() || !e.untag.is_empty() {
                bail!("the title and the collections are the whole game's: without --version");
            }
            let mut i = own::info(v);
            if i.links.is_empty() && !(e.link.is_empty() && e.unlink.is_empty()) {
                i.links = own::effective_info(&t, v).links;
            }
            if e.apply(&mut i) {
                own::save_info_alone(&cfg, &t, v, &i)?;
            }
            return Ok((own::effective_info(&t, v), v.full_name()));
        }
        if let Some(title) = &e.title {
            library::set_title(&cfg, &t, title)?;
        }
        let mut i = artwork::info(&t.game);
        if e.apply(&mut i) {
            // a Steam game keeps only what differs from its store page
            if t.game.kind == Kind::Steam {
                i = steam_fan_core::steam_store::only_own(&i, &steam_fan_core::steam_store::info(t.game.appid));
            }
            artwork::save_info(&cfg, &t.game, &i)?;
        }
        if !e.nothing() {
            db.log(&id, "its info was changed");
        }
        Ok((artwork::info(&t.game), library::title_of(&t.game)))
    })();
    match r {
        Ok((i, _)) if as_json => json(&i),
        Ok((i, name)) => {
            println!("{name}");
            print_info(&i);
            0
        }
        Err(e) => fail(e),
    }
}

// ---------------------------------------------------------------- pictures

pub struct Pictures<'a> {
    pub version: Option<&'a str>,
    pub set: &'a [String],
    pub remove: &'a [String],
    pub screenshots: &'a [String],
    pub remove_screenshots: &'a [String],
}

fn art_called(s: &str) -> Result<Art> {
    let s = s.trim().to_lowercase();
    Art::parse(if s == "banner" { "hero" } else { &s }).context("the pictures are cover, banner, logo, icon and wide")
}

pub fn picture(what: &str, p: Pictures) -> i32 {
    let Ok((cfg, db)) = setup() else { return 2 };
    let r = (|| {
        let t = find_title(&db, what)?;
        let v = p.version.map(|v| a_version(&t, v)).transpose()?;
        let g = v.unwrap_or(&t.game);
        let shots = artwork::Shots::of(g, v.is_some());
        let web = |s: &str| s.starts_with("http://") || s.starts_with("https://");
        let mut changed = false;
        for s in p.set {
            let (art, from) = s.split_once('=').context("--set wants WHAT=FILE, like cover=picture.png")?;
            let art = art_called(art)?;
            let bytes = if web(from) { artwork::download(from)? } else { std::fs::read(from).with_context(|| format!("cannot read {from}"))? };
            match v {
                Some(v) => own::store(&cfg, v, art, &bytes)?,
                None => artwork::store(&cfg, g, art, &bytes)?,
            };
            println!("{}: new {}", g.full_name(), art.name());
            changed = true;
        }
        for s in p.remove {
            let art = art_called(s)?;
            let was = artwork::local(g, art).and_then(|p| std::fs::read(p).ok());
            match v {
                Some(v) => own::remove(&cfg, v, art)?,
                None => artwork::remove(&cfg, g, art)?,
            }
            // a real Steam game: Steam shows its own again
            if let (Kind::Steam, Some(was)) = (g.kind, was) {
                let _ = artwork::take_from_steam(&cfg, g.appid, art, &was);
            }
            println!("{}: its {} is gone", g.full_name(), art.name());
            changed = true;
        }
        let (urls, files): (Vec<String>, Vec<String>) = p.screenshots.iter().cloned().partition(|s| web(s));
        if !files.is_empty() {
            println!("{} added", count(artwork::add_shots(&cfg, shots, &files.iter().map(PathBuf::from).collect::<Vec<_>>())?, "screenshot"));
        }
        if !urls.is_empty() {
            artwork::add_shots_from_urls(&cfg, shots, &urls)?;
            println!("{} fetched", count(urls.len(), "picture"));
        }
        for s in p.remove_screenshots {
            artwork::remove_shot(&cfg, shots, s)?;
            println!("{s} is gone");
        }
        if changed {
            // in Steam's artwork folder too
            let ids = steam_fan_core::into_steam::ids(&cfg, &db);
            let mine = if g.kind == Kind::Steam { vec![g.appid] } else { [g.title_id(), g.id.clone()].iter().filter_map(|i| ids.get(i).copied()).collect() };
            for appid in mine {
                let _ = artwork::apply_to_steam(&cfg, g, appid);
            }
        }
        if !changed && p.screenshots.is_empty() && p.remove_screenshots.is_empty() {
            println!("{}", g.full_name());
            for a in Art::all() {
                let at = if v.is_some() { own::effective_art(&t, g, a).map(|x| x.0) } else { artwork::local(g, a) };
                println!("  {:<6} {}", if a == Art::Hero { "banner" } else { a.name() }, at.map_or("none".into(), |p| p.display().to_string()));
            }
            for s in artwork::shot_names(shots) {
                println!("  shot   {s}");
            }
        }
        Ok(())
    })();
    ended(r)
}

// ---------------------------------------------------------------- single files

pub struct Files<'a> {
    pub add: &'a [String],
    pub to: Option<&'a str>,
    pub get: &'a [String],
    pub rename: Option<(&'a str, &'a str)>,
    pub remove: &'a [String],
    pub json: bool,
}

/// The files of a game on the shelf: shown, added, fetched, renamed, taken out.
pub fn files(what: &str, f: Files) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    let changes = !f.add.is_empty() || f.rename.is_some() || !f.remove.is_empty();
    if let Err(e) = if changes { mine_to_change(&cfg) } else { Ok(()) } {
        return fail(e);
    }
    let mut code = 0;
    for s in f.add {
        let name = Path::new(s).file_name().map_or(s.clone(), |n| n.to_string_lossy().into_owned());
        let w = Work::start(&format!("Putting {name} into {} on the shelf", g.full_name()), "files", Some(&g.id));
        let r = std::path::absolute(s).map_err(Into::into).and_then(|p| game_files::add(&cfg, &mut db, &g, &p, f.to.unwrap_or(""), &w.cancel(), &mut w.say(), &mut w.bar()));
        code = code.max(w.done(r));
    }
    for s in f.get {
        let to = match f.to.map_or_else(|| Ok(steam_fan_core::kept::downloads()), std::path::absolute) {
            Ok(t) => t,
            Err(e) => return fail(e.into()),
        };
        let w = Work::start(&format!("Downloading {} of {}", s.trim_end_matches('/').rsplit('/').next().unwrap_or(s), g.full_name()), "files", Some(&g.id));
        let r = game_files::get(&cfg, &g, s, &to, &w.cancel(), &mut w.bar());
        code = code.max(w.done(r.map(|at| at.display().to_string())));
    }
    if let Some((old, new)) = f.rename {
        code = code.max(told(game_files::rename(&cfg, &mut db, &g, old, new)));
    }
    if !f.remove.is_empty() {
        code = code.max(told(game_files::remove(&cfg, &mut db, &g, f.remove)));
    }
    if changes || !f.get.is_empty() {
        return code;
    }
    match game_files::list(&cfg, &g) {
        Ok(l) if f.json => json(&l),
        Ok(l) => {
            for p in &l {
                println!("  {:>8}  {}", human(p.size), p.path);
            }
            println!("{}: {}, {}", g.full_name(), count(l.len(), "file"), human(l.iter().map(|p| p.size).sum()));
            0
        }
        Err(e) => fail(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_changes_only_what_was_given() {
        let mut i = artwork::Info { description: "old".into(), links: vec!["https://a".into(), "https://b".into()], tags: vec!["3D".into()], ..Default::default() };
        let e = Edit { developer: Some(" Zed ".into()), link: vec!["https://c".into(), "https://A".into()], unlink: vec!["https://b".into()], tag: vec!["3d".into(), "Good".into()], ..Default::default() };
        assert!(e.apply(&mut i));
        assert_eq!((i.description.as_str(), i.developer.as_str()), ("old", "Zed"));
        assert_eq!(i.links, ["https://a", "https://c"]);
        assert_eq!(i.tags, ["3D", "Good"]);
        assert!(!e.apply(&mut i), "the same again changes nothing");
        assert!(Edit::default().nothing() && !e.nothing());
    }

    #[test]
    fn the_trash_by_number_or_name() {
        let e = |k: &str, n: &str| trash::Entry { key: k.into(), name: n.into(), ..Default::default() };
        let all = [e("k1", "Sonic"), e("k2", "Mario"), e("k3", "Mario")];
        assert_eq!(in_trash(&all, "1").unwrap().key, "k1");
        assert_eq!(in_trash(&all, "sonic").unwrap().key, "k1");
        assert_eq!(in_trash(&all, "k3").unwrap().key, "k3");
        assert!(in_trash(&all, "Mario").unwrap_err().to_string().contains("number"));
        assert!(in_trash(&all, "4").is_err() && in_trash(&all, "0").is_err() && in_trash(&all, "Luigi").is_err());
    }
}
