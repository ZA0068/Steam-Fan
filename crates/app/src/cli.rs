//! The terminal commands. Each returns the exit code.

use steam_fan_core::{archive, import, library, steam, transfer, Config, Db, Game, Kind};

fn setup() -> Result<(Config, Db), i32> {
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

fn fail(e: anyhow::Error) -> i32 {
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

pub fn find(db: &Db, what: &str) -> anyhow::Result<Game> {
    let games = db.games()?;
    if let Some(g) = games.iter().find(|g| g.id == what) {
        return Ok(g.clone());
    }
    let l = what.to_lowercase();
    let hits: Vec<&Game> = games.iter().filter(|g| g.name.to_lowercase() == l).collect();
    let hits = if hits.len() == 1 { hits } else { games.iter().filter(|g| g.id.to_lowercase().contains(&l)).collect() };
    match hits.len() {
        0 => anyhow::bail!("no game matches '{what}' (see: steam-fan list)"),
        1 => Ok(hits[0].clone()),
        _ => {
            for h in &hits {
                eprintln!("  {}", h.id);
            }
            anyhow::bail!("several games match '{what}'; be more specific")
        }
    }
}

pub fn list(only_installed: bool) -> i32 {
    let Ok((cfg, db)) = setup() else { return 2 };
    match db.games() {
        Ok(games) => {
            for g in games {
                let on_pc = library::is_installed(&cfg, &g);
                if only_installed && !on_pc {
                    continue;
                }
                println!("{:<4} {:<15} {}", if on_pc { "PC" } else { "" }, g.kind.prefix(), g.id);
            }
            0
        }
        Err(e) => fail(e),
    }
}

fn bar() -> impl FnMut(&transfer::Progress) {
    let mut speed = transfer::Speed::default();
    move |p| {
        let pace = transfer::pace(p, speed.follow(p));
        let line = format!("{:>3.0}%  {} of {}  {pace}", p.fraction() * 100.0, transfer::human(p.done_bytes), transfer::human(p.total_bytes));
        // (as wide as the longest: what was there before is gone)
        eprint!("\r  {line:<76}");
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
        let ready = up::prepare(&way, &new, &transfer::Cancel::default(), &mut bar())?;
        eprintln!();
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
    eprintln!("Copying {} from the shelf", g.version_name());
    match library::install(&cfg, &db, g, &transfer::Cancel::default(), &mut bar()) {
        Ok(()) => {
            eprintln!("\nDone: {} is on this PC.", g.name);
            0
        }
        Err(e) => fail(e),
    }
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
    eprintln!("Installing {appid} from the shelf into Steam");
    match archive::restore(&cfg, appid, None, &transfer::Cancel::default(), &mut bar()) {
        Ok(()) => {
            eprintln!("\nDone. Start Steam: the game shows as installed.");
            0
        }
        Err(e) => fail(e),
    }
}

pub fn archive_upload(appid: u32) -> i32 {
    let Ok((cfg, _db)) = setup() else { return 2 };
    eprintln!("Copying {appid} from this PC to the shelf");
    match archive::upload(&cfg, appid, &transfer::Cancel::default(), &mut bar()) {
        Ok(()) => {
            eprintln!("\nDone.");
            0
        }
        Err(e) => fail(e),
    }
}

/// Open the library window, which is its own program next to this one.
pub fn open_window() -> i32 {
    let me = std::env::current_exe().ok();
    let beside = me.as_ref().and_then(|p| p.parent()).map(|d| d.join(steam_fan_core::platform::exe_name("steam-fan-app")));
    let prog = beside.filter(|p| p.exists()).map(|p| p.into_os_string()).unwrap_or_else(|| "steam-fan-app".into());
    replace_with(&mut std::process::Command::new(&prog), "the window (run ./install.sh in the Steam-Fan folder)")
}

pub fn add(source: &str, kind: &str, group: &str, name: Option<&str>, version: &str) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let src = std::path::PathBuf::from(source);
    let info = match import::inspect(&cfg, &src) {
        Ok(i) => i,
        Err(e) => return fail(e),
    };
    let kind = match kind {
        "" => info.kind,
        k => match Kind::from_prefix(k) {
            Some(k) => k,
            None => {
                eprintln!("steam-fan: --kind must be fan, nonsteam, recomp or rom");
                return 2;
            }
        },
    };
    let name = name.map(str::to_string).unwrap_or(info.name.clone());
    eprintln!("Adding {name} as {} in {group}", kind.label());
    if cfg.server_mode() {
        // the server puts it on its shelf (unpacked here first, on the home network)
        let mut last = String::new();
        let res = steam_fan_core::remote::import(&cfg, &mut db, &src, kind, group, &name, version, &transfer::Cancel::default(), &mut |s| {
            if s != last {
                eprintln!("\n  {s} ...");
                last = s.to_string();
            }
        }, &mut bar());
        return match res {
            Ok(msg) => {
                eprintln!("\n{msg}. Run `steam-fan sync` (Steam closed) to put it in Steam.");
                0
            }
            Err(e) => fail(e),
        };
    }
    let res = import::place(&cfg, &src, kind, group, &name, version, &transfer::Cancel::default(), &mut |s| eprintln!("  {s} ..."), &mut bar());
    match res {
        Ok((dst, sums)) => {
            eprintln!("\nOn the shelf at {}", dst.display());
            if let Err(e) = library::refresh(&cfg, &mut db, false, |_| {}) {
                return fail(e);
            }
            for g in db.games().unwrap_or_default().iter().filter(|g| g.shelf_path(&cfg) == dst) {
                let _ = steam_fan_core::integrity::write(&steam_fan_core::integrity::manifest_path(&cfg, g), &sums);
            }
            eprintln!("Run `steam-fan sync` (Steam closed) to put it in Steam.");
            0
        }
        Err(e) => fail(e),
    }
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
fn find_title(db: &Db, what: &str) -> anyhow::Result<library::Title> {
    // a game kept in versions, by its own id (its versions' ids all start with it)
    let mut all = library::titles(db.games()?);
    if let Some(i) = all.iter().position(|t| t.id().eq_ignore_ascii_case(what.trim())) {
        return Ok(all.swap_remove(i));
    }
    let g = find(db, what)?;
    let id = g.title_id();
    library::titles(db.games()?).into_iter().find(|t| t.id() == id).ok_or_else(|| anyhow::anyhow!("{} isn't in the library", g.name))
}

/// The server's library as it is now (the last read may be old).
fn fresh(cfg: &Config, db: &mut Db) -> anyhow::Result<()> {
    if cfg.server_mode() {
        steam_fan_core::remote::refresh(cfg, db)?;
    }
    Ok(())
}

pub fn join(host: &str, guest: &str, name: Option<&str>, first: Option<&str>, label: Option<&str>) -> i32 {
    let Ok((cfg, mut db)) = setup() else { return 2 };
    if let Err(e) = fresh(&cfg, &mut db) {
        return fail(e);
    }
    let (h, g) = match (find_title(&db, host), find_title(&db, guest)) {
        (Ok(h), Ok(g)) => (h, g),
        (Err(e), _) | (_, Err(e)) => return fail(e),
    };
    let name = name.map(str::to_string).unwrap_or_else(|| h.game.title_rel().rsplit('/').next().unwrap_or(&h.game.name).to_string());
    // what the guest's name has more than the host's: "Sonic Mugen V2" joining "Sonic Mugen" is "V2"
    let rest = g.game.name.get(h.game.name.len()..).filter(|_| g.game.name.to_lowercase().starts_with(&h.game.name.to_lowercase()));
    let label = label.map(str::to_string).unwrap_or_else(|| {
        rest.map(|r| r.trim_start_matches(|c: char| c.is_whitespace() || "-_:.".contains(c)).trim().to_string()).filter(|r| !r.is_empty()).unwrap_or_else(|| g.game.name.clone())
    });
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
    match steam_fan_core::integrity::verify(&cfg, &g, &transfer::Cancel::default(), &mut |s| eprintln!("  {s} ..."), &mut bar()) {
        Ok(rep) => {
            eprintln!();
            println!("{}", rep.summary());
            for f in rep.shelf.iter().flat_map(|s| s.missing.iter().chain(&s.damaged)) {
                println!("  shelf: {f}");
            }
            for f in &rep.repaired {
                println!("  repaired: {f}");
            }
            if rep.ok() { 0 } else { 1 }
        }
        Err(e) => fail(e),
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
    let cancel = transfer::Cancel::default();
    let r = if check {
        let n = if server { remote::game_update_check(&cfg, &g) } else { game_updater::check(&g.shelf_path(&cfg), true) };
        n.map(|n| if n.newer() && !n.notes.trim().is_empty() { format!("{}\n\n{}", n.text(), n.notes.trim()) } else { n.text() })
    } else if undo {
        if server { remote::game_update_undo(&cfg, &g, &cancel, &mut |s| eprintln!("  {s} ..."), &mut bar()) } else { game_updater::undo(&cfg, &g) }
    } else if server {
        remote::game_update(&cfg, &g, &cancel, &mut |s| eprintln!("  {s} ..."), &mut bar())
    } else {
        game_updater::update(&cfg, &g, false, &cancel, &mut |s| eprintln!("  {s} ..."), &mut bar())
    };
    match r {
        Ok(msg) => {
            if !server && !check {
                db.log(&g.id, &msg);
            }
            eprintln!();
            println!("{msg}");
            0
        }
        Err(e) => fail(e),
    }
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
        let mut say = |s: &str| eprintln!("  {s} ...");
        let r = extras::missing(&cfg, &g).and_then(|want| {
            extras::get(&cfg, &db, &g, &want, &transfer::Cancel::default(), &mut say, &mut bar())?;
            Ok(want.len())
        });
        match r {
            Ok(0) => println!("this PC has them all"),
            Ok(n) => println!("\n{n} came from the shelf"),
            Err(e) => return fail(e),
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
        return fail(anyhow::anyhow!(if cfg.guest() { "this PC is a guest: its saves aren't on the shelf, so there are no earlier ones to go back to" } else { "Steam keeps the saves of its games itself" }));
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

pub fn extra_add(what: &str, source: &str, place: Option<&str>) -> i32 {
    use steam_fan_core::kept;
    let Ok((cfg, db)) = setup() else { return 2 };
    let r = find(&db, what).and_then(|g| {
        let place = kept::Place::parse(place.unwrap_or(""))?;
        let mut say = |s: &str| eprintln!("  {s} ...");
        kept::add(&cfg, &db, &g, &std::path::absolute(source)?, place, &transfer::Cancel::default(), &mut say, &mut bar())
    });
    match r {
        Ok(m) => {
            println!("\n{m}");
            0
        }
        Err(e) => fail(e),
    }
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
    let r = find(&db, what).and_then(|g| {
        let to = to.map_or_else(|| Ok(kept::downloads()), std::path::absolute)?;
        kept::get(&cfg, &g, &extra(&cfg, &g, name)?, &to, &transfer::Cancel::default(), &mut bar())
    });
    match r {
        Ok(at) => {
            println!("\n{}", at.display());
            0
        }
        Err(e) => fail(e),
    }
}

pub fn extra_remove(what: &str, name: &str) -> i32 {
    let Ok((cfg, db)) = setup() else { return 2 };
    match find(&db, what).and_then(|g| steam_fan_core::kept::remove(&cfg, &db, &g, &extra(&cfg, &g, name)?)) {
        Ok(m) => {
            println!("{m}");
            0
        }
        Err(e) => fail(e),
    }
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
        let mut say = |s: &str| eprintln!("  {s} ...");
        match recomps::send(&cfg, &db, &g, &transfer::Cancel::default(), &mut say, &mut bar()) {
            Ok(said) => println!("\n{said}"),
            Err(e) => return fail(e),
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

/// The Linux games that have a Windows version on the shelf, and the recomps that don't.
pub fn windows_list() -> i32 {
    use steam_fan_core::{windows, Kind, Platform};
    let Ok((cfg, db)) = setup() else { return 2 };
    let games = match db.games() {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    let mut without = vec![];
    for g in games.iter().filter(|g| g.kind.is_program() && (g.platform == Platform::Linux || windows::here(&cfg))) {
        match windows::look(&cfg, g) {
            Some(s) if !s.why.is_empty() => return fail(anyhow::anyhow!("{}", s.why)),
            Some(windows::State { version: Some(v), .. }) => println!("  {:<50} {:>8}  {}{}", g.full_name(), transfer::human(v.size), v.program, if v.ready { "" } else { "  (not set up yet)" }),
            Some(_) if g.kind == Kind::Recomp => without.push(g.full_name()),
            _ => {}
        }
    }
    if !without.is_empty() {
        println!("only for Linux: {}", without.join(", "));
    }
    0
}

/// One game's: show it, add one, take it away.
pub fn windows(what: &str, add: Option<&str>, remove: bool) -> i32 {
    use steam_fan_core::windows;
    let Ok((cfg, mut db)) = setup() else { return 2 };
    let g = match find(&db, what) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    let mut say = |s: &str| eprintln!("  {s} ...");
    let done = match (add, remove) {
        (Some(from), _) => std::path::absolute(from).map_err(Into::into).and_then(|p| windows::add(&cfg, &mut db, &g, &p, &transfer::Cancel::default(), &mut say, &mut bar())),
        (None, true) => windows::remove(&cfg, &mut db, &g),
        _ => {
            let Some(s) = windows::look(&cfg, &g) else { return fail(anyhow::anyhow!("{} needs none: every PC gets it as it is", g.full_name())) };
            if !s.why.is_empty() {
                return fail(anyhow::anyhow!("{}", s.why));
            }
            match s.version {
                None => println!("{}: only the Linux version is on the shelf", g.full_name()),
                Some(v) => println!("{}: {} ({}, {} files), {}", g.full_name(), v.program, transfer::human(v.size), v.files, if v.ready { "ready to play" } else { "not set up yet: each Windows PC does that at its first start, until one puts the finished game on the shelf" }),
            }
            return 0;
        }
    };
    match done {
        Ok(m) => {
            println!("\n{m}");
            0
        }
        Err(e) => fail(e),
    }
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
        return match mods::add(&cfg, &db, &g, &source, name.unwrap_or(""), to.unwrap_or(""), &transfer::Cancel::default(), &mut say, &mut bar()) {
            Ok(m) => {
                eprintln!();
                println!("{m}");
                0
            }
            Err(e) => fail(e),
        };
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
    match library::redownload(&cfg, &mut db, &g, version, file.map(std::path::Path::new), &transfer::Cancel::default(), &mut |s| eprintln!("  {s} ..."), &mut bar()) {
        Ok(dst) => {
            eprintln!("\nOn the shelf at {}", dst.display());
            0
        }
        Err(e) => fail(e),
    }
}
