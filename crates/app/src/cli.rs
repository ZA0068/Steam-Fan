//! The terminal commands. Each returns the exit code.

use crate::work::Work;
use steam_fan_core::{archive, library, steam, transfer, Config, Db, Game, Kind};

pub fn setup() -> Result<(Config, Db), i32> {
    let cfg = Config::load().map_err(|e| {
        eprintln!("steam-fan: {e:#}");
        2
    })?;
    let db = Db::open_default().map_err(|e| {
        eprintln!("steam-fan: cannot open the library database: {e:#}");
        2
    })?;
    Ok((cfg, db))
}

pub fn fail(e: anyhow::Error) -> i32 {
    eprintln!("steam-fan: {e:#}");
    1
}

pub fn sync(dry_run: bool, only: &[String], rescan: bool) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    // asked for: look whether the shelf is there now, not what was found out a while ago
    cfg.recheck_shelf();
    let res = library::sync_to_steam(&cfg, &mut db, only, rescan, dry_run, |s| eprintln!("  {s} ..."));
    match res {
        Ok(out) => {
            for e in &out.refresh.errors {
                eprintln!("  ! could not read {e}");
            }
            for id in &out.steam.added {
                println!("  + {id}");
            }
            for id in &out.steam.updated {
                println!("  ~ {id}");
            }
            for id in &out.steam.removed {
                println!("  - {id}");
            }
            for id in &out.not_playable {
                println!("  ! can't be played on this PC (no program found, or only for Linux), skipped: {id}");
            }
            println!("\n{} (Windows games use {})", out.steam.summary(), out.steam.proton);
            if dry_run {
                println!("Dry run: nothing written.");
            }
            0
        }
        Err(e) => fail(e),
    }
}

/// Read the shelf: what's new, changed or gone.
pub fn read(all: bool) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    cfg.recheck_shelf();
    match library::refresh(&cfg, &mut db, all, |_| {}) {
        Ok(rep) => {
            for e in &rep.errors {
                eprintln!("  ! could not read {e}");
            }
            let n = library::titles(db.games().unwrap_or_default()).len();
            println!("{n} game{} in the library", if n == 1 { "" } else { "s" });
            0
        }
        Err(e) => fail(e),
    }
}

/// Used by the Steam menu entry: update the library first, quietly, then start Steam.
pub fn steam(args: &[String]) -> i32 {
    if let Ok((cfg, mut db)) = setup() {
        // what's remembered about the shelf: a NAS that is away doesn't hold up Steam's start
        if !steam::running() && cfg.shelf_online() {
            match library::sync_to_steam(&cfg, &mut db, &[], false, false, |_| {}) {
                Ok(out) if !out.steam.is_empty() => steam_fan_core::notify("Steam-Fan", &out.steam.summary()),
                Ok(_) => {}
                Err(e) => steam_fan_core::notify("Steam-Fan: library not updated", &format!("{e:#}")),
            }
        }
    }
    // closing Steam's window quits it (instead of hiding it in the tray)
    replace_with(steam_fan_core::platform::steam_env(&mut std::process::Command::new("steam")).args(args), "steam")
}

/// Become another program (Linux, macOS), or start it and wait (Windows).
fn replace_with(cmd: &mut std::process::Command, what: &str) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        eprintln!("steam-fan: cannot start {what}: {err}");
        1
    }
    #[cfg(not(unix))]
    {
        match cmd.status() {
            Ok(s) => s.code().unwrap_or(0),
            Err(err) => {
                eprintln!("steam-fan: cannot start {what}: {err}");
                1
            }
        }
    }
}

/// The game a name, a part of its name or its id points at. For a game kept in versions: the
/// version Play uses, or the one named (`Sonic World (V2)`, its id).
pub fn find(db: &Db, what: &str) -> anyhow::Result<Game> {
    let games = db.games()?;
    let what = what.trim();
    if let Some(g) = library::resolve(&games, what) {
        return Ok(g);
    }
    let l = what.to_lowercase();
    let same = |s: &str| s.to_lowercase() == l;
    let mut hits: Vec<&Game> = games.iter().filter(|g| same(&g.name) || same(&g.full_name()) || same(&g.version_name())).collect();
    if hits.is_empty() {
        // (the name it's shown with is in a file of its own: only looked at now)
        hits = games.iter().filter(|g| same(&library::title_of(g))).collect();
    }
    if hits.is_empty() && !l.is_empty() {
        hits = games.iter().filter(|g| g.id.to_lowercase().contains(&l)).collect();
    }
    match hits[..] {
        [] => anyhow::bail!("no game matches '{what}' (see: steam-fan list)"),
        [one] => Ok(one.clone()),
        [first, ..] => {
            let titles: std::collections::BTreeSet<String> = hits.iter().map(|g| g.title_id()).collect();
            if titles.len() == 1 {
                // one game's versions
                return library::resolve(&games, &first.title_id()).ok_or_else(|| anyhow::anyhow!("no game matches '{what}'"));
            }
            for t in &titles {
                eprintln!("  {t}");
            }
            anyhow::bail!("several games match '{what}'; be more specific")
        }
    }
}

pub fn self_update(check: bool) -> i32 {
    use steam_fan_core::app_update::{self as up, Way};
    let way = up::way();
    let done = (|| -> anyhow::Result<()> {
        let Some(new) = up::look(&way)? else {
            println!("Steam-Fan {} is the newest.", up::VERSION);
            return Ok(());
        };
        println!("Steam-Fan {} is out (this is {}): {}", new.version, up::VERSION, new.page);
        if check {
            return Ok(());
        }
        if let Way::ByHand(why) = &way {
            anyhow::bail!("it can't be put in from here: {why}. Get it from {}", up::PAGE);
        }
        let w = Work::start(&format!("Downloading Steam-Fan {}", new.version), "app", None);
        let ready = match up::prepare(&way, &new, &w.cancel(), &mut w.bar()) {
            Ok(r) => r,
            Err(e) => std::process::exit(w.done(Err(e))),
        };
        w.done(Ok(String::new()));
        // a setup can't replace this program while it runs
        if matches!(way, Way::Setup(_) | Way::Msi(_)) {
            println!("It's downloaded: open Steam-Fan to put it in.");
            return Ok(());
        }
        up::put_in(&way, &ready, &[])?;
        println!("It's in. If Steam-Fan's window is open, restart it.");
        Ok(())
    })();
    match done {
        Ok(()) => 0,
        Err(e) => fail(e),
    }
}

pub fn install(what: &str) -> i32 {
    let Ok((cfg, db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    let mut games = vec![g];
    if let Err(e) = library::find_programs(&cfg, &db, &mut games, &[], false, |_| {}) {
        return fail(e);
    }
    let g = &games[0];
    let w = Work::start(&format!("Copying {} to this PC", g.version_name()), "copy", Some(&g.id));
    let r = library::install(&cfg, &db, g, &w.cancel(), &mut w.bar());
    w.done(r.map(|()| {
        if g.packed {
            format!("{} is on this PC, in {}. It's still packed: unpack it yourself to play it.", g.name, g.local_path(&cfg).display())
        } else {
            format!("Done: {} is on this PC.", g.name)
        }
    }))
}

pub fn remove(what: &str) -> i32 {
    let Ok((cfg, db)) = setup() else { return 2 };
    match find(&db, what).and_then(|g| library::remove(&cfg, &db, &g).map(|_| g)) {
        Ok(g) => {
            println!("Removed {} from this PC ({}); it copies again when you press Play.", g.name, library::saves_are(&cfg));
            0
        }
        Err(e) => fail(e),
    }
}

pub fn archive_list() -> i32 {
    let Ok((cfg, db)) = setup() else { return 2 };
    let games = match db.games() {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    for g in games.iter().filter(|g| g.kind == Kind::Steam) {
        let pc = steam::installed(&cfg.steam_root(), g.appid).map(|(_, m)| m);
        let shelf = archive::shelf_manifest(&cfg, g.appid);
        let f = archive::freshness(shelf.as_ref(), pc.as_ref());
        println!("{:<10} {:<18} {}", g.appid, f.label(), g.name);
    }
    0
}

pub fn archive_restore(appid: u32) -> i32 {
    let Ok((cfg, _db)) = setup() else { return 2 };
    let w = Work::start(&format!("Installing {appid} from the shelf into Steam"), "copy", None);
    w.done(archive::restore(&cfg, appid, None, &w.cancel(), &mut w.bar()).map(|()| "Done. Start Steam: the game shows as installed.".into()))
}

pub fn archive_upload(appid: u32) -> i32 {
    let Ok((cfg, _db)) = setup() else { return 2 };
    let w = Work::start(&format!("Copying {appid} from this PC to the shelf"), "upload", None);
    w.done(archive::upload(&cfg, appid, &w.cancel(), &mut w.bar()).map(|()| "Done.".into()))
}

/// Open the library window, which is its own program next to this one.
pub fn open_window() -> i32 {
    let me = std::env::current_exe().ok();
    let beside = me.as_ref().and_then(|p| p.parent()).map(|d| d.join(steam_fan_core::platform::exe_name("steam-fan-app")));
    let prog = beside.filter(|p| p.exists()).map(|p| p.into_os_string()).unwrap_or_else(|| "steam-fan-app".into());
    replace_with(&mut std::process::Command::new(&prog), "the window (run ./install.sh in the Steam-Fan folder)")
}

pub fn art(again: bool) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let rep = match library::update_art(&cfg, &mut db, again, |s| eprintln!("  {s}")) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    for e in &rep.errors {
        eprintln!("  ! {e}");
    }
    println!("{} copied from the shelf, {} found on SteamGridDB, {} with nothing there", rep.copied, rep.fetched, rep.not_found);
    println!("{} new pictures put into Steam{}", rep.in_steam, if rep.in_steam > 0 { " (it shows them when it starts next)" } else { "" });
    0
}

/// The whole game a name or id points at (a version: the game it's a version of).
pub fn find_title(db: &Db, what: &str) -> anyhow::Result<library::Title> {
    let mut all = library::titles(db.games()?);
    if let Some(i) = all.iter().position(|t| t.id().eq_ignore_ascii_case(what.trim())) {
        return Ok(all.swap_remove(i));
    }
    let g = find(db, what)?;
    let id = g.title_id();
    all.into_iter().find(|t| t.id() == id).ok_or_else(|| anyhow::anyhow!("{} isn't in the library", g.name))
}

/// The server's library as it is now (the last read may be old).
pub fn fresh(cfg: &Config, db: &mut Db) -> anyhow::Result<()> {
    if cfg.server_mode() {
        steam_fan_core::remote::refresh(cfg, db)?;
    }
    Ok(())
}

pub fn join(host: &str, guest: &str, softly: bool, name: Option<&str>, first: Option<&str>, label: Option<&str>) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    if let Err(e) = fresh(&cfg, &mut db) {
        return fail(e);
    }
    let (h, g) = match (find_title(&db, host), find_title(&db, guest)) {
        (Ok(h), Ok(g)) => (h, g),
        (Err(e), _) | (_, Err(e)) => return fail(e),
    };
    let name_given = name.is_some();
    let name = name.map(str::to_string).unwrap_or_else(|| h.game.title_rel().rsplit('/').next().unwrap_or(&h.game.name).to_string());
    // what the guest's name has more than the host's: "Sonic Mugen V2" joining "Sonic Mugen" is "V2"
    let rest = g.game.name.get(h.game.name.len()..).filter(|_| g.game.name.to_lowercase().starts_with(&h.game.name.to_lowercase()));
    let label = label.map(str::to_string).unwrap_or_else(|| {
        rest.map(|r| r.trim_start_matches(|c: char| c.is_whitespace() || "-_:.".contains(c)).trim().to_string()).filter(|r| !r.is_empty()).unwrap_or_else(|| g.game.name.clone())
    });
    if softly || (h.game.kind == Kind::Recomp && g.game.kind == Kind::Recomp) {
        if name_given || first.is_some() {
            return fail(anyhow::anyhow!("--name and --first are for folders that move; here nothing does"));
        }
        let all = library::titles(db.games().unwrap_or_default());
        return match library::list_as_version(&cfg, &all, &h, &g, &label) {
            Ok(()) => {
                println!("Done: {} is in {}'s version list as {label}. Nothing moved (steam-fan separate \"{}\" takes it out again)", g.game.name, h.game.name, g.game.name);
                0
            }
            Err(e) => fail(e),
        };
    }
    eprintln!("{} joins {} as {}", g.game.name, name, if g.versions.is_empty() { format!("version {label}") } else { format!("its {} versions", g.versions.len()) });
    match library::make_versions(&cfg, &mut db, &h, &g, &name, first.unwrap_or("V1"), &label) {
        Ok(id) => {
            let t = library::titles(db.games().unwrap_or_default()).into_iter().find(|t| t.id() == id);
            println!("Done: {id}, versions: {}", t.map(|t| t.versions.iter().map(|v| v.version.clone()).collect::<Vec<_>>().join(", ")).unwrap_or_default());
            0
        }
        Err(e) => fail(e),
    }
}

pub fn rename(what: &str, title: Option<&str>, folder: Option<&str>, versions: &[String]) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    if let Err(e) = fresh(&cfg, &mut db) {
        return fail(e);
    }
    let t = match find_title(&db, what) {
        Ok(t) => t,
        Err(e) => return fail(e),
    };
    let folder = folder.map(str::to_string).unwrap_or_else(|| t.game.title_rel().rsplit('/').next().unwrap_or(&t.game.name).to_string());
    // no title given: the one it has of its own stays, else it's shown with the folder's name
    let own = steam_fan_core::artwork::info(&t.game).title;
    let title = title.map(str::to_string).unwrap_or_else(|| {
        if own.trim().is_empty() { std::path::Path::new(&folder).file_stem().map_or(folder.clone(), |s| s.to_string_lossy().into_owned()) } else { own }
    });
    let mut pairs = vec![];
    for v in versions {
        let Some((old, new)) = v.split_once('=') else { return fail(anyhow::anyhow!("--version wants OLD=NEW, not {v}")) };
        match t.versions.iter().find(|x| x.version == old.trim() || x.version_label() == old.trim()) {
            Some(x) => pairs.push((x.id.clone(), new.trim().to_string())),
            None => return fail(anyhow::anyhow!("{} has no version {old}; it has {}", t.game.name, t.versions.iter().map(|x| x.version.as_str()).collect::<Vec<_>>().join(", "))),
        }
    }
    match library::rename(&cfg, &mut db, &t, &title, &folder, &pairs) {
        Ok(id) => {
            let now = library::titles(db.games().unwrap_or_default()).into_iter().find(|x| x.id() == id);
            let vs = now.as_ref().map(|t| t.versions.iter().map(|v| v.version.clone()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            println!("Done: {id}, shown as \"{}\"{}", now.as_ref().map(|t| library::title_of(&t.game)).unwrap_or(title), if vs.is_empty() { String::new() } else { format!(", versions: {vs}") });
            0
        }
        Err(e) => fail(e),
    }
}

pub fn separate(what: &str, separate: bool) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    if let Err(e) = fresh(&cfg, &mut db) {
        return fail(e);
    }
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    // in another game's version list with a folder of its own: only out of the list
    if separate && library::placement(&g).is_some_and(|p| !p.version_of.is_empty()) {
        let r = find_title(&db, &g.title_id()).and_then(|t| library::set_place(&cfg, &t, None));
        return match r {
            Ok(()) => {
                println!("Done: {} is a game of its own again", g.name);
                0
            }
            Err(e) => fail(e),
        };
    }
    match library::set_separate(&cfg, &mut db, &g, separate) {
        Ok(()) => {
            println!("Done: {}", if separate { "each one is a game of its own now" } else { "they're versions of one game now" });
            0
        }
        Err(e) => fail(e),
    }
}

pub fn verify(what: &str) -> i32 {
    let Ok((cfg, db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    let w = Work::start(&format!("Verifying {}", g.full_name()), "verify", Some(&g.id));
    match steam_fan_core::integrity::verify(&cfg, &g, &w.cancel(), &mut w.say(), &mut w.bar()) {
        Ok(rep) => {
            w.done(Ok(rep.summary()));
            for f in rep.shelf.iter().flat_map(|s| s.missing.iter().chain(&s.damaged)) {
                println!("  shelf: {f}");
            }
            for f in &rep.repaired {
                println!("  repaired: {f}");
            }
            if rep.ok() { 0 } else { 1 }
        }
        Err(e) => w.done(Err(e)),
    }
}

pub fn game_update(what: &str, check: bool, undo: bool) -> i32 {
    use steam_fan_core::{game_updater, remote};
    let Ok((cfg, db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    let server = cfg.server_mode();
    if check {
        let n = if server { remote::game_update_check(&cfg, &g) } else { game_updater::check(&g.shelf_path(&cfg), true) };
        return match n {
            Ok(n) => {
                println!("{}", if n.newer() && !n.notes.trim().is_empty() { format!("{}\n\n{}", n.text(), n.notes.trim()) } else { n.text() });
                0
            }
            Err(e) => fail(e),
        };
    }
    let w = Work::start(&format!("{} {}", if undo { "Undoing the update of" } else { "Updating" }, g.full_name()), "update", Some(&g.id));
    let (cancel, mut say, mut bar) = (w.cancel(), w.say(), w.bar());
    let r = match (undo, server) {
        (true, true) => remote::game_update_undo(&cfg, &g, &cancel, &mut say, &mut bar),
        (true, false) => game_updater::undo(&cfg, &g),
        (false, true) => remote::game_update(&cfg, &g, &cancel, &mut say, &mut bar),
        (false, false) => game_updater::update(&cfg, &g, false, &cancel, &mut say, &mut bar),
    };
    if let (Ok(msg), false) = (&r, server) {
        db.log(&g.id, msg);
    }
    w.done(r)
}

/// An emulator game's updates and DLC.
pub fn extras(what: &str, get: bool) -> i32 {
    use steam_fan_core::extras;
    let Ok((cfg, db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    if get {
        let w = Work::start(&format!("Getting the updates and DLC of {}", g.full_name()), "extras", Some(&g.id));
        let r = extras::missing(&cfg, &g).and_then(|want| {
            extras::get(&cfg, &db, &g, &want, &w.cancel(), &mut w.say(), &mut w.bar())?;
            Ok(if want.is_empty() { "this PC has them all".to_string() } else { format!("{} came from the shelf", want.len()) })
        });
        match w.done(r) {
            0 => {}
            code => return code,
        }
    }
    let kept = steam_fan_core::kept::look(&cfg, &g);
    let Some(l) = extras::look(&cfg, &g) else {
        return match kept {
            Some(k) => kept_list(&g, &k),
            None => fail(anyhow::anyhow!("Steam games have no extras")),
        };
    };
    println!("{} (id {}): {}", g.full_name(), if l.id.is_empty() { "unknown" } else { &l.id }, if l.rows.is_empty() { "no updates or DLC found".into() } else { format!("{} found", l.rows.len()) });
    for r in &l.rows {
        let place = match (r.on_shelf, r.here) {
            (true, true) => "shelf + this PC",
            (true, false) => "shelf",
            _ => "this PC",
        };
        let state = if r.state == "broken" { format!("not whole: {} files are missing", r.extra.missing) } else { r.state.to_string() };
        println!("  {:<18} {:<10} {:>8}  {:<15}  {}  ({state})", if r.extra.what == extras::What::Inside { "in the game's file".to_string() } else { format!("{:?}", r.extra.what) }, r.extra.version, transfer::human(r.extra.size), place, r.extra.name);
    }
    if !l.why.is_empty() {
        println!("  the shelf: {}", l.why);
    }
    kept.map_or(0, |k| kept_list(&g, &k))
}

/// A game's earlier saves; `back`: go back to the one with this number.
pub fn saves(what: &str, back: Option<usize>) -> i32 {
    use steam_fan_core::save_history;
    let Ok((cfg, db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    let Some(st) = save_history::look(&cfg, &g) else {
        return fail(anyhow::anyhow!("Steam keeps the saves of its games itself"));
    };
    if !st.why.is_empty() {
        return fail(anyhow::anyhow!("{}", st.why));
    }
    let items: Vec<_> = st.items.iter().filter(|i| !i.now).collect();
    if let Some(n) = back {
        let Some(i) = n.checked_sub(1).and_then(|n| items.get(n)) else {
            return fail(anyhow::anyhow!("{} has no earlier save number {n}", g.full_name()));
        };
        return match save_history::go_back(&cfg, &db, &g, &i.key) {
            Ok(at) => {
                println!("{} has its save of {} again; the one it had is kept too", g.full_name(), db.local_time(at));
                0
            }
            Err(e) => fail(e),
        };
    }
    let line = |i: &save_history::Entry| format!("{}  {:>8}  {}{}", db.local_time(i.at), transfer::human(i.size), if i.files == 1 { "1 file".into() } else { format!("{} files", i.files) }, if i.part.is_empty() { String::new() } else { format!("  ({})", i.part) });
    println!("{}: {}", g.full_name(), match items.len() { 0 => "no earlier saves yet".into(), 1 => "1 earlier save".to_string(), n => format!("{n} earlier saves") });
    if let Some(now) = &st.now {
        println!("  now  {}", line(now));
    }
    for (n, i) in items.iter().enumerate() {
        println!("  {:>3}  {}", n + 1, line(i));
    }
    0
}

/// The files kept with a game that it doesn't use.
fn kept_list(g: &Game, k: &steam_fan_core::kept::State) -> i32 {
    if !k.why.is_empty() {
        return fail(anyhow::anyhow!("{}", k.why));
    }
    println!("{}: {} kept on the shelf", g.full_name(), match k.items.len() { 0 => "no extras".into(), 1 => "1 extra".to_string(), n => format!("{n} extras") });
    for i in &k.items {
        println!("  {:>8}  {}{}", transfer::human(i.size), i.key, if i.folder { format!("  ({} files)", i.files) } else { String::new() });
    }
    0
}

pub fn extra_add(what: &str, sources: &[String], place: Option<&str>) -> i32 {
    use steam_fan_core::kept;
    let Ok((cfg, db)) = setup() else { return 2 };
    let (g, place) = match find(&db, what).and_then(|g| Ok((g, kept::Place::parse(place.unwrap_or(""))?))) {
        Ok(x) => x,
        Err(e) => return fail(e),
    };
    let mut code = 0;
    for source in sources {
        let name = std::path::Path::new(source).file_name().map_or(source.clone(), |n| n.to_string_lossy().into_owned());
        let w = Work::start(&format!("Keeping {name} with {}", g.full_name()), "kept", Some(&g.id));
        let r = std::path::absolute(source).map_err(Into::into).and_then(|p| kept::add(&cfg, &db, &g, &p, place, &w.cancel(), &mut w.say(), &mut w.bar()));
        code = code.max(w.done(r));
        if w.cancel().is_cancelled() {
            break;
        }
    }
    code
}

/// The extra called that: `Updates/x.nsp`, or its name alone.
fn extra(cfg: &Config, g: &Game, want: &str) -> anyhow::Result<String> {
    let st = steam_fan_core::kept::look(cfg, g).unwrap_or_default();
    anyhow::ensure!(st.why.is_empty(), "{}", st.why);
    let hit = st.items.iter().find(|i| i.key == want || i.name.eq_ignore_ascii_case(want));
    hit.map(|i| i.key.clone()).ok_or_else(|| anyhow::anyhow!("{} has no extra called {want}", g.full_name()))
}

pub fn extra_get(what: &str, name: &str, to: Option<&str>) -> i32 {
    use steam_fan_core::kept;
    let Ok((cfg, db)) = setup() else { return 2 };
    let ready = find(&db, what).and_then(|g| {
        let to = to.map_or_else(|| Ok(kept::downloads()), std::path::absolute)?;
        let key = extra(&cfg, &g, name)?;
        Ok((g, key, to))
    });
    let (g, key, to) = match ready {
        Ok(x) => x,
        Err(e) => return fail(e),
    };
    let w = Work::start(&format!("Downloading {}", key.rsplit('/').next().unwrap_or(&key)), "kept", Some(&g.id));
    w.done(kept::get(&cfg, &g, &key, &to, &w.cancel(), &mut w.bar()).map(|at| at.display().to_string()))
}

/// Change one or more of a game's extras: take them away, give one another name or sort it
/// under something else.
pub fn extra_change(what: &str, remove: &[String], rename: Option<(&str, &str)>, sort: Option<(&str, &str)>) -> i32 {
    use steam_fan_core::kept;
    let Ok((cfg, db)) = setup() else { return 2 };
    let r = find(&db, what).and_then(|g| {
        for name in remove {
            println!("{}", kept::remove(&cfg, &db, &g, &extra(&cfg, &g, name)?)?);
        }
        if let Some((old, new)) = rename {
            println!("{}", kept::rename(&cfg, &db, &g, &extra(&cfg, &g, old)?, new)?);
        }
        if let Some((name, place)) = sort {
            let Some(place) = kept::Place::parse(place)? else { anyhow::bail!("sort it under what?") };
            println!("{}", kept::sort(&cfg, &g, &extra(&cfg, &g, name)?, place)?);
        }
        Ok(())
    });
    r.map_or_else(fail, |()| 0)
}

/// A recomp: finished here, finished on the shelf; `send`: put it there.
pub fn recomp(what: &str, send: bool) -> i32 {
    use steam_fan_core::recomps;
    let Ok((cfg, db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    if send {
        let w = Work::start(&format!("Putting the finished {} on the shelf", g.full_name()), "recomp", Some(&g.id));
        let r = recomps::send(&cfg, &db, &g, &w.cancel(), &mut w.say(), &mut w.bar());
        match w.done(r) {
            0 => {}
            code => return code,
        }
    }
    let Some(l) = recomps::look(&cfg, &g) else { return fail(anyhow::anyhow!("{} isn't a game that has to be set up from a console game", g.name)) };
    println!("{}", g.full_name());
    println!("  this PC:   {}", if !l.on_pc { "not here" } else if l.finished { "finished, ready to play" } else { "not set up yet: its setup opens when you start it" });
    println!("  the shelf: {}", if !l.why.is_empty() { l.why.clone() } else if l.shelf.finished { format!("has the finished game ({} built)", transfer::human(l.shelf.size)) } else { "has only the program".into() });
    if l.files > 0 {
        println!("  not on the shelf yet: {} files, {} (--send puts them there)", l.files, transfer::human(l.size));
    }
    0
}

/// Which systems each game on the shelf has a program for. Only the ones with several, and the
/// recomps (each is made for every system by itself).
pub fn programs_list() -> i32 {
    use steam_fan_core::{programs, Kind};
    let Ok((cfg, db)) = setup() else { return 2 };
    let games = match db.games() {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    for g in games.iter().filter(|g| g.kind.is_program()) {
        let Some(s) = programs::look(&cfg, g) else { continue };
        if !s.why.is_empty() {
            return fail(anyhow::anyhow!("{}", s.why));
        }
        if s.programs.len() > 1 || g.kind == Kind::Recomp {
            let all: Vec<String> = s.programs.iter().map(|p| format!("{}{}", p.system.name(), if p.ready { "" } else { " (not set up yet)" })).collect();
            println!("  {:<50} {}", g.full_name(), all.join(", "));
        }
    }
    0
}

/// One game's: show them, add one, take one away.
pub fn programs(what: &str, add: Option<&str>, system: Option<&str>, remove: Option<&str>) -> i32 {
    use steam_fan_core::programs::{self, System};
    let asked = match (remove.or(system), remove.or(system).and_then(System::from_key)) {
        (Some(s), None) => return fail(anyhow::anyhow!("{s:?} isn't a system: linux, windows or mac")),
        (_, s) => s,
    };
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    if let Some(from) = add {
        let w = Work::start(&format!("Adding a program of {}", g.full_name()), "programs", Some(&g.id));
        let r = std::path::absolute(from).map_err(Into::into).and_then(|p| programs::add(&cfg, &mut db, &g, &p, asked, &w.cancel(), &mut w.say(), &mut w.bar()));
        return w.done(r);
    }
    if let (Some(_), Some(sys)) = (remove, asked) {
        return match programs::remove(&cfg, &mut db, &g, sys) {
            Ok(m) => {
                println!("{m}");
                0
            }
            Err(e) => fail(e),
        };
    }
    let Some(s) = programs::look(&cfg, &g) else { return fail(anyhow::anyhow!("{} has no program of its own", g.full_name())) };
    println!("{}", g.full_name());
    for p in &s.programs {
        let more = [(p.size > 0).then(|| format!("{}, {} files", transfer::human(p.size), p.files)), (!p.ready).then(|| "not set up yet".to_string()), (p.system == s.here).then(|| "this PC's".to_string())];
        let more: Vec<String> = more.into_iter().flatten().collect();
        println!("  {:<8} {}{}", p.system.name(), p.program, if more.is_empty() { String::new() } else { format!("  ({})", more.join("; ")) });
    }
    if !s.why.is_empty() {
        return fail(anyhow::anyhow!("the shelf can't be asked for the others: {}", s.why));
    }
    0
}

pub fn mods(what: &str, add: Option<&str>, name: Option<&str>, to: Option<&str>, remove: Option<&str>) -> i32 {
    use steam_fan_core::mods;
    let Ok((cfg, db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    let mut say = |s: &str| eprintln!("  {s} ...");
    if let Some(source) = add {
        // a path from here, not from where the server is
        let link = source.contains("://");
        let source = if link { source.to_string() } else { std::path::absolute(source).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| source.into()) };
        let w = Work::start(&format!("Adding {} to {}", name.unwrap_or_else(|| source.rsplit('/').next().unwrap_or(&source)), g.full_name()), "mod", Some(&g.id));
        let r = mods::add(&cfg, &db, &g, &source, name.unwrap_or(""), to.unwrap_or(""), &w.cancel(), &mut w.say(), &mut w.bar());
        return w.done(r);
    }
    let st = match mods::look(&cfg, &g) {
        Some(s) => s,
        None => return fail(anyhow::anyhow!("mods can be added to fan games and non-Steam games")),
    };
    if let Some(want) = remove {
        if !st.why.is_empty() {
            return fail(anyhow::anyhow!("{}", st.why));
        }
        let hits: Vec<_> = st.mods.iter().filter(|m| m.key == want || m.name.eq_ignore_ascii_case(want)).collect();
        return match hits[..] {
            [] => fail(anyhow::anyhow!("{} has no mod called {want}", g.full_name())),
            [one] => match mods::remove(&cfg, &db, &g, &one.key, &mut say) {
                Ok(m) => {
                    println!("{m}");
                    0
                }
                Err(e) => fail(e),
            },
            _ => fail(anyhow::anyhow!("which one? {}", hits.iter().map(|m| m.key.as_str()).collect::<Vec<_>>().join(", "))),
        };
    }
    println!("{}: {} mod{} in {}", g.full_name(), st.mods.len(), if st.mods.len() == 1 { "" } else { "s" }, st.place.folder);
    for m in &st.mods {
        let state = if m.empty {
            "  EMPTY: get it again"
        } else if m.unusable {
            "  the game can't load this"
        } else {
            ""
        };
        println!("  {:>8}  {}{}{state}", transfer::human(m.size), if m.kind.is_empty() { String::new() } else { format!("{}/", m.kind) }, m.name);
    }
    if !st.why.is_empty() {
        println!("(can't be changed now: {})", st.why);
    }
    0
}

pub fn redownload(what: &str, version: Option<&str>, file: Option<&str>) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    let w = Work::start(&format!("Downloading {}", g.full_name()), "download", Some(&g.id));
    let r = library::redownload(&cfg, &mut db, &g, version, file.map(std::path::Path::new), &w.cancel(), &mut w.say(), &mut w.bar());
    w.done(r.map(|dst| format!("On the shelf at {}", dst.display())))
}
