//! What happens when you press Play in Steam.
//!
//! Steam runs `steam-fan launch "<id>" %command%`. The app first makes sure the
//! game is on this PC (copying it from the shelf if not; that part is in the
//! app so it can show a progress window), then this module starts it and backs
//! up the saves when it exits.

use crate::config::{expand, Config};
use crate::db::Db;
use crate::saves;
use crate::shelf::{Game, Kind};
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

/// The game whose start file runs, for a `steam-fan launch` in it.
const STARTED_BY: &str = "STEAM_FAN_GAME";

/// Find a game by id, reading the shelf again if it isn't known yet.
pub fn find_game(cfg: &Config, db: &mut Db, id: &str) -> Result<Game> {
    // moved or renamed since Steam's library was last updated: Steam still passes the old id
    let renamed = db.renames().ok().and_then(|r| r.get(id).cloned());
    let id = renamed.as_deref().unwrap_or(id);
    let find = |db: &Db| -> Result<Option<Game>> {
        let games = db.games()?;
        // a game kept in versions: the version Play uses
        let Some(g) = crate::library::resolve(&games, id) else { return Ok(None) };
        let mut one = [g];
        crate::library::find_programs(cfg, db, &mut one, &[], false, |_| {})?;
        let [g] = one;
        Ok(Some(g))
    };
    if let Some(g) = find(db)? {
        return Ok(g);
    }
    if cfg.shelf_online() {
        crate::library::refresh(cfg, db, false, |_| {})?;
        if let Some(g) = find(db)? {
            return Ok(g);
        }
    }
    bail!("{id} isn't on the shelf (or the shelf isn't reachable)")
}

/// Where Proton's log of a game's last run is kept.
pub fn log_dir(g: &Game) -> std::path::PathBuf {
    crate::config::data_dir().join("logs").join(format!("{:08x}", crc32fast::hash(g.id.as_bytes())))
}

/// Whether the next start writes Proton's full log (slow; for finding problems). It's for that
/// one start: starting the game switches it off again.
pub fn detailed_log(g: &Game) -> bool {
    log_dir(g).join("detailed").exists()
}

pub fn set_detailed_log(g: &Game, on: bool) -> Result<()> {
    let f = log_dir(g).join("detailed");
    if on {
        std::fs::create_dir_all(log_dir(g))?;
        std::fs::write(f, "")?;
    } else {
        let _ = std::fs::remove_file(f);
    }
    Ok(())
}

/// The lines of the last Proton log that say what went wrong (errors, crashes), at most `n`.
pub fn log_summary(g: &Game, n: usize) -> Option<(std::path::PathBuf, Vec<String>)> {
    let newest = std::fs::read_dir(log_dir(g)).ok()?.flatten().filter(|e| e.file_name() != "detailed").max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())?.path();
    let text = String::from_utf8_lossy(&std::fs::read(&newest).ok()?).into_owned();
    let interesting = |l: &str| {
        let low = l.to_lowercase();
        (low.contains("err:") || low.contains("unhandled exception") || low.contains("page fault") || low.contains("could not load") || low.contains("not found") || low.contains("fatal"))
            && !low.contains("xalia")
    };
    let mut lines: Vec<String> = text.lines().filter(|l| interesting(l)).map(|l| l.chars().take(220).collect()).collect();
    lines.dedup();
    let keep = lines.split_off(lines.len().saturating_sub(n));
    Some((newest, keep))
}

/// Is the game running from this folder? Looks for programs started from it (also through
/// Proton, which names them `Z:\\home\\...`) or working in it. Shells are ignored: a terminal
/// that merely mentions the folder isn't the game.
pub fn game_running(dir: &Path) -> bool {
    crate::platform::running_in(dir)
}

/// Start a fan or non-Steam game. `cmd` is what Steam passed as %command%.
/// Steam passes the program its entry knew. When another version was chosen since,
/// the program of that version (in the same games folder on this PC) is put in its place.
/// So is a program an update gave another name (`Game-v1.3.AppImage`).
pub fn retarget(cfg: &Config, g: &Game, cmd: &[String]) -> Vec<String> {
    if g.program.is_empty() {
        return cmd.to_vec();
    }
    let here = g.local_path(cfg);
    let want = here.join(&g.program);
    let program = |a: &str| crate::shelf::is_program(&a.trim_matches('"').to_lowercase()) || crate::shelf::no_ending(a);
    if g.version.is_empty() {
        let renamed = |a: &String| {
            let p = Path::new(a.trim_matches('"'));
            p.parent() == Some(&here) && !p.exists() && want.is_file() && program(a)
        };
        return cmd.iter().map(|a| if renamed(a) { want.to_string_lossy().into_owned() } else { a.clone() }).collect();
    }
    // the folder that holds every version on this PC
    let mut versions = here.clone();
    versions.pop();
    cmd.iter()
        .map(|a| {
            let p = Path::new(a.trim_matches('"'));
            if p.starts_with(&versions) && !p.starts_with(&here) && program(a) {
                want.to_string_lossy().into_owned()
            } else {
                a.clone()
            }
        })
        .collect()
}

/// The game's program that its setup made on this PC (`totk.exe`): the shelf, and Steam's entry,
/// only know the setup.
fn made_since(here: &Path, g: &Game) -> Option<String> {
    if g.kind != Kind::Recomp || g.platform != crate::shelf::Platform::Windows {
        return None;
    }
    crate::recomps::card(here).filter(|c| c.is_built(here)).and_then(|c| c.program(here)).filter(|p| *p != g.program && crate::shelf::is_windows_program(p))
}

pub fn run_program(cfg: &Config, db: &Db, g: &Game, cmd: &[String]) -> Result<i32> {
    // the shelf has another version of it since, whose program is called something else: this PC's
    // copy starts its own
    let here = g.local_path(cfg);
    let windows = crate::shelf::Platform::Windows;
    let mine = if !cmd.is_empty() {
        None
    } else if here.join(&g.program).is_file() {
        made_since(&here, g).map(|p| (p, windows))
    } else {
        let mac = crate::platform::MACOS.then_some(crate::shelf::Platform::Mac);
        mac.into_iter().chain([windows]).find_map(|on| Some((crate::shelf::pick_program_for(&here, &g.name, on)?, on)))
    };
    let mine = mine.map(|(program, platform)| Game { program, platform, ..g.clone() });
    let g = mine.as_ref().unwrap_or(g);
    // Windows and macOS: Steam runs `steam-fan launch <id>` and passes nothing; we start the program
    let own;
    let cmd = if cmd.is_empty() {
        own = crate::platform::game_command(cfg, &g.local_path(cfg).join(&g.program), g.platform)?;
        &own[..]
    } else {
        cmd
    };
    if cmd.len() == 1 && cmd[0] == "%command%" {
        bail!(
            "this line only works when Steam runs it: Steam replaces %command% with the command that starts \
             the game through Proton. To start the game, press Play in Steam (or in Steam-Fan)."
        );
    }
    let local = g.local_path(cfg);
    crate::unsent::send_first(cfg, db, g);
    // a recomp that was set up without Steam-Fan: its things go into the game's own folder
    match crate::recomps::move_in(cfg, db, g) {
        Ok(Some(was)) => db.log(&g.id, &format!("its game files and saves moved from {} into its own folder", was.display())),
        Err(e) => db.log(&g.id, &format!("its game files and saves stay where the program put them: {e:#}")),
        Ok(None) => {}
    }
    // mods added (or removed) on the shelf since this PC got the game
    match crate::mods::follow(cfg, g, true) {
        Ok((0, 0)) => {}
        Ok((came, went)) => db.log(&g.id, &format!("its mods are up to date with the shelf: {came} files came, {went} went")),
        Err(e) => db.log(&g.id, &format!("its mods weren't brought up to date: {e:#}")),
    }
    match saves::restore_outside(cfg, g) {
        Ok(n) if n > 0 => db.log(&g.id, &format!("{n} newer save files taken from the shelf")),
        Err(e) => db.log(&g.id, &format!("saves not taken from the shelf: {e:#}")),
        _ => {}
    }
    match crate::mend::before_start(g, &local) {
        Ok(0) => {}
        Ok(_) => db.log(&g.id, "its save had a file that ends the game when it's chosen (a blank one, written by the title screen): that file is empty again"),
        Err(e) => db.log(&g.id, &format!("its save couldn't be looked at: {e:#}")),
    }
    let mut restore_after = false;
    if let Ok(compat) = std::env::var("STEAM_COMPAT_DATA_PATH") {
        std::fs::write(local.join(saves::PREFIX_FILE), &compat)?;
        let user = Path::new(&compat).join("pfx/drive_c/users/steamuser");
        let done = Path::new(&compat).join(".steam-fan-restored");
        let done_old = Path::new(&compat).join(".nas-restored");
        if saves::has_prefix_saves(cfg, g) && !done.exists() && !done_old.exists() {
            if user.is_dir() {
                saves::restore_prefix(cfg, g, &user)?;
                std::fs::write(&done, "")?;
                db.log(&g.id, "saves restored into the Proton prefix");
            } else {
                restore_after = true; // Proton creates the prefix during this first start
            }
        }
    }
    // Steam's entry may still point at the version played before: start the chosen one
    let mut cmd = retarget(cfg, g, cmd);
    // a recomp says itself what it's started with; not built yet, its own launcher comes first
    let card = crate::recomps::card(&local).filter(|c| c.program(&local).as_deref() == Some(g.program.as_str()));
    if let Some(p) = card.as_ref().and_then(|c| c.setup(&local)) {
        let play = local.join(&g.program);
        for a in cmd.iter_mut().filter(|a| Path::new(a.trim_matches('"')) == play) {
            *a = p.to_string_lossy().into_owned();
        }
        crate::platform::runnable(&p);
        db.log(&g.id, "it isn't set up on this PC yet: its launcher opens");
    }
    let cmd = &cmd[..];
    // a start file of another game can start this one (Retro Rewind starts from Mario Kart Wii's
    // folder): then that one was played, not this one
    match std::env::var(STARTED_BY) {
        Ok(by) if !by.is_empty() && by != g.id => db.log(&g.id, &format!("started from {by}")),
        _ => db.log(&g.id, "started"),
    }
    // Start in the program's own folder. Steam would use the shortcut's "Start in"
    // folder, but on the first Play that folder didn't exist yet (the game was only
    // just copied), so Steam fell back to its own folder and games that load files
    // next to themselves (GameMaker, ...) couldn't find them.
    let exe = local.join(&g.program);
    let dir = if exe.is_file() { exe.parent().map(Path::to_path_buf).unwrap_or(local.clone()) } else { local.clone() };
    // Proton writes what went wrong into a log; keep the last run of each game
    // Linux, Windows games: gamescope around the game, and extra settings from Settings > This PC
    let windows_game = crate::platform::LINUX && g.platform == crate::shelf::Platform::Windows;
    let wrapped: Vec<String>;
    let cmd = if windows_game && cfg.gamescope {
        wrapped = ["gamescope", "-f", "--"].iter().map(|s| s.to_string()).chain(cmd.iter().cloned()).collect();
        &wrapped[..]
    } else {
        cmd
    };
    let mut command = Command::new(&cmd[0]);
    command.args(&cmd[1..]).current_dir(&dir).env(STARTED_BY, &g.id);
    if g.platform == crate::shelf::Platform::Linux {
        crate::platform::runnable(&exe);
    }
    if let Some((k, v)) = seen_by_steam(g.kind, g.platform, |k| std::env::var_os(k)) {
        command.env(k, v);
    }
    if g.kind == Kind::Recomp {
        no_crash_file(&mut command);
        // (its card, below, knows better; what the player set wins)
        if let Some((k, v)) = crate::recomps::nx_root(&local).filter(|(k, _)| std::env::var_os(k).is_none()) {
            command.env(k, v);
        }
    }
    if let Some(card) = &card {
        let (args, env) = card.start(&local);
        command.args(args).envs(env);
    }
    if let Some((k, v)) = crate::recomps::start_env(cfg, g) {
        command.env(k, v);
    }
    let unfinished = crate::recomps::unfinished(cfg, g);
    if windows_game {
        for kv in &cfg.windows_env {
            if let Some((k, v)) = kv.split_once('=') {
                if !k.trim().is_empty() {
                    command.env(k.trim(), v.trim());
                }
            }
        }
    }
    if crate::platform::LINUX && std::env::var_os("PROTON_LOG").is_none() {
        let logdir = log_dir(g);
        let _ = std::fs::create_dir_all(&logdir);
        if let Ok(rd) = std::fs::read_dir(&logdir) {
            for e in rd.flatten().filter(|e| e.file_name() != "detailed") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        command.env("PROTON_LOG", "1").env("PROTON_LOG_DIR", &logdir);
        // Proton's full log (every debug message a game prints) slows 3D games down until they
        // look frozen. Errors and crashes are enough to say what went wrong; the full log only
        // when asked for (the game's page: "Full Proton log", which puts a `detailed` file in the
        // log folder), and for one start only: left on, it grew to over 100 GB.
        let full = logdir.join("detailed").exists();
        if full {
            let _ = std::fs::remove_file(logdir.join("detailed"));
            db.log(&g.id, "full Proton log for this start; the next start writes the normal log again");
        }
        if std::env::var_os("WINEDEBUG").is_none() && !full {
            command.env("WINEDEBUG", "-all,err+all,+seh");
        }
    }
    let began = std::time::SystemTime::now();
    // (a first start gets the shelf's saves afterwards: nothing to back up)
    let playing = if restore_after { None } else { crate::unsent::begin(g, None) };
    let status = match command.status() {
        Ok(s) => s,
        Err(e) => {
            // it never ran: nothing to back up
            if let Some(p) = playing {
                p.sent();
            }
            return Err(e).with_context(|| format!("cannot start {}", cmd[0]));
        }
    };
    let rc = status.code().unwrap_or(1);
    db.log(&g.id, &format!("exited ({rc})"));
    shelf_follows(cfg, db, g, &local, began);
    if unfinished && !cfg.guest() && !crate::recomps::unfinished(cfg, g) {
        db.log(&g.id, "it's set up on this PC now: its page can put the finished game on the shelf");
        crate::notify(&format!("{} is set up", g.name), "Its page in Steam-Fan can put the finished game on the shelf, so it never has to be set up again.");
    }

    if restore_after {
        // first start on this PC: put the shelf saves into the new prefix instead of backing up empty ones
        if let Ok(compat) = std::env::var("STEAM_COMPAT_DATA_PATH") {
            let user = Path::new(&compat).join("pfx/drive_c/users/steamuser");
            if user.is_dir() {
                saves::restore_prefix(cfg, g, &user)?;
                std::fs::write(Path::new(&compat).join(".steam-fan-restored"), "")?;
                db.log(&g.id, "saves restored after the first start; they are there next time you play");
                crate::notify(&format!("{}: saves restored", g.name), "Your earlier saves are back from the next time you play.");
            }
        }
    } else if let Err(e) = saves::backup(cfg, g) {
        db.log(&g.id, &format!("saves not backed up: {e:#}"));
        // (a guest's are on this PC anyway)
        if !cfg.guest() {
            crate::notify(&format!("{}: saves not backed up", g.name), "The shelf isn't reachable. Steam-Fan sends them when it's back.");
        }
    } else {
        db.log(&g.id, "saves backed up");
        if let Some(p) = playing {
            p.sent();
        }
    }
    Ok(rc)
}

/// Linux: a recomp started by Steam opens an X11 window instead of a Wayland one. Steam gives the
/// controller to the game whose window is in front, and it only sees X11 windows: with a Wayland
/// one it switches the controller to its desktop layout seconds after the start, and the game only
/// hears the keyboard. SDL 3 picks Wayland by itself, so it's told (Wayland stays the way out where
/// there's no X11). What the player or the recomp itself sets wins.
fn seen_by_steam(kind: Kind, platform: crate::shelf::Platform, var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<(&'static str, &'static str)> {
    let set = |k: &str| var(k).is_some_and(|v| !v.is_empty());
    let wanted = crate::platform::LINUX && kind == Kind::Recomp && platform == crate::shelf::Platform::Linux;
    (wanted && set("SteamGameId") && set("DISPLAY") && !set("SDL_VIDEO_DRIVER") && !set("SDL_VIDEODRIVER")).then_some(("SDL_VIDEO_DRIVER", "x11,wayland"))
}

/// This program is ended when Steam-Fan is (its window before a game starts).
pub fn ends_with_us(command: &mut Command) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: between fork and exec, only prctl is called: a plain system call
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = command;
}

/// No crash file (core dump) of this program. Recomps end the moment their window is closed, while
/// their game still draws, and some crash doing so. Linux then writes all their memory to the disk,
/// over 10 GB: the window hung there for half a minute. The system's log still says it crashed.
fn no_crash_file(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: between fork and exec, only getrlimit and setrlimit are called: plain system calls
        unsafe {
            command.pre_exec(|| {
                let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                if libc::getrlimit(libc::RLIMIT_CORE, &mut l) == 0 {
                    l.rlim_cur = 0;
                    libc::setrlimit(libc::RLIMIT_CORE, &l);
                }
                // (it starts without this too)
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = command;
}

/// A game that updates itself may have done so while it ran (its updater writes into
/// `updater/`): the shelf gets the same update, which the server downloads from the game's update
/// server itself (nothing goes over this PC's network). It only does when there's a newer version.
fn shelf_follows(cfg: &Config, db: &Db, g: &Game, local: &Path, began: std::time::SystemTime) {
    if cfg.guest() || crate::game_updater::here(local).is_none() {
        return;
    }
    let touched = std::fs::read_dir(local.join("updater"))
        .map(|rd| rd.flatten().any(|e| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t >= began)))
        .unwrap_or(false);
    if !touched {
        return;
    }
    if cfg.server_mode() {
        match crate::remote::game_update_auto(cfg, g) {
            Ok(msg) if !msg.is_empty() => db.log(&g.id, &msg),
            Ok(_) => {}
            Err(e) => db.log(&g.id, &format!("the shelf wasn't asked to update too: {e:#}")),
        }
    } else {
        db.log(&g.id, "the game may have updated itself: press Update on its page so the shelf gets it too");
    }
}

/// The emulator Steam-Fan keeps for a system, if the settings pick one.
pub fn rom_emulator(cfg: &Config, g: &Game) -> Option<&'static crate::emulators::Def> {
    cfg.emulator(&g.system).filter(|e| !e.uses.is_empty()).and_then(|e| crate::emulators::def(&e.uses))
}

/// Why a game can't start at all: it's still packed (a .rar, a .7z), or its folder has no file
/// its emulator starts. None: it has one.
pub fn unstartable(cfg: &Config, g: &Game) -> Option<String> {
    if !g.program.is_empty() || (g.kind != Kind::Rom && !g.packed) {
        return None;
    }
    let types = cfg.emulator(&g.system).map(|e| e.extensions.iter().map(|x| format!(".{x}")).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let dir = [g.shelf_path(cfg), g.local_path(cfg)].into_iter().find(|p| p.is_dir());
    let mut packed: Vec<String> = dir
        .iter()
        .flat_map(|d| walkdir::WalkDir::new(d).max_depth(2).into_iter().flatten())
        .filter(|e| crate::import::is_archive(e.path()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    packed.sort();
    Some(match (packed.is_empty(), &dir) {
        (false, Some(d)) => format!(
            "{} is still packed, so there's nothing to start yet:\n\n{}\n\nIt's in {}. Unpack it (it may need a password), then add what comes out to the shelf: {}.",
            g.name,
            packed.join("\n"),
            d.display(),
            if types.is_empty() { "the game's folder".to_string() } else { format!("the game file ({types})") }
        ),
        _ if g.packed => format!("{} is still packed, so there's nothing to start yet. Download it, unpack it (it may need a password), then add what comes out to the shelf.", g.name),
        _ => format!("{} has no file the emulator starts ({types}).", g.name),
    })
}

/// The command line as it will be, for showing: without copying the emulator from the shelf
/// first (that waits until Play).
pub fn rom_command_shown(cfg: &Config, g: &Game) -> String {
    if let Some(why) = unstartable(cfg, g) {
        return why;
    }
    if let Some(d) = rom_emulator(cfg, g) {
        use crate::emulators as emu;
        let local = g.local_path(cfg);
        let rom = if local.is_dir() { local.join(&g.program) } else { local.clone() };
        let program = d
            .build(emu::this_os())
            .and_then(|b| emu::find_program(&emu::local_dir(cfg, d.id), b))
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("<{} from the shelf>", d.name));
        return emu::command(d, &emu::Ready { command: vec![program], data: vec![] }, &rom).join(" ");
    }
    rom_command(cfg, g).map(|c| c.join(" ")).unwrap_or_else(|e| format!("{e:#}"))
}

/// The command line for an emulator game.
pub fn rom_command(cfg: &Config, g: &Game) -> Result<Vec<String>> {
    if let Some(why) = unstartable(cfg, g) {
        bail!("{why}");
    }
    if let Some(d) = rom_emulator(cfg, g) {
        let local = g.local_path(cfg);
        let rom = if local.is_dir() { local.join(&g.program) } else { local.clone() };
        let ready = crate::emulators::prepare(cfg, d, &crate::transfer::Cancel::default(), &mut |_| {}, &mut |_| {})?;
        return Ok(crate::emulators::command(d, &ready, &rom));
    }
    let emu = cfg.emulator(&g.system).with_context(|| format!("no emulator set for {}", g.system))?;
    if emu.command.is_empty() {
        bail!("the emulator for {} has no command in the settings", g.system);
    }
    let local = g.local_path(cfg);
    let rom = if local.is_dir() { local.join(&g.program) } else { local.clone() };
    Ok(emu
        .command
        .iter()
        .map(|a| {
            let a = a.replace("{rom}", &rom.to_string_lossy()).replace("{dir}", &local.to_string_lossy());
            expand(&a).to_string_lossy().into_owned()
        })
        .collect())
}

/// Start an emulator game: newest saves from the shelf first, back to the shelf after.
pub fn run_rom(cfg: &Config, db: &Db, g: &Game) -> Result<i32> {
    if g.kind != Kind::Rom {
        bail!("not an emulator game");
    }
    if let Some(why) = unstartable(cfg, g) {
        bail!("{why}");
    }
    crate::unsent::send_first(cfg, db, g);
    // an emulator Steam-Fan keeps: from the shelf, set up, its saves and settings synced
    let kept = match rom_emulator(cfg, g) {
        Some(d) => {
            let ready = crate::emulators::prepare(cfg, d, &crate::transfer::Cancel::default(), &mut |_| {}, &mut |_| {})?;
            if cfg.shelf_online() || cfg.guest() {
                match crate::emulators::pull_data(cfg, d, &ready) {
                    Ok(n) if n > 0 => db.log(&g.id, &format!("{n} newer {} files (saves, states, settings) taken from the shelf", d.name)),
                    Err(e) => db.log(&g.id, &format!("{} data not taken from the shelf: {e:#}", d.name)),
                    _ => {}
                }
            }
            Some((d, ready))
        }
        None => None,
    };
    let cmd = match &kept {
        Some((d, ready)) => {
            let local = g.local_path(cfg);
            let rom = if local.is_dir() { local.join(&g.program) } else { local.clone() };
            crate::emulators::command(d, ready, &rom)
        }
        None => rom_command(cfg, g)?,
    };
    if kept.is_none() && cfg.shelf_online() {
        if let Ok(n) = saves::restore_emulator(cfg, g) {
            if n > 0 {
                db.log(&g.id, &format!("{n} newer save files taken from the shelf"));
            }
        }
    }
    db.log(&g.id, "started");
    let local = g.local_path(cfg);
    let playing = crate::unsent::begin(g, kept.as_ref().map(|(d, ready)| (*d, ready)));
    let mut command = Command::new(&cmd[0]);
    command.args(&cmd[1..]).current_dir(if local.is_dir() { &local } else { local.parent().unwrap_or(&local) });
    if let Some((_, ready)) = &kept {
        crate::emulators::own_home(&mut command, ready);
    }
    // an emulator only uses the updates and DLC it knows of
    if let Some((d, ready)) = &kept {
        for did in crate::extras::use_them(cfg, g, d, ready) {
            db.log(&g.id, &did);
        }
    }
    let mut learn = crate::switch_updates::Learner::new(&g.id);
    let (status, hung) = match crate::stuck::status(command, move |line| learn.line(line)) {
        Ok(s) => s,
        Err(e) => {
            if let Some(p) = playing {
                p.sent();
            }
            return Err(e).with_context(|| format!("cannot start {}. Is it installed? (settings: emulator for {})", cmd[0], g.system));
        }
    };
    // stopped by the player, then ended by Steam-Fan: that isn't a crash
    let rc = if hung { 0 } else { status.code().unwrap_or(1) };
    if hung {
        db.log(&g.id, "Ryujinx got stuck after the game was stopped, so Steam-Fan closed it");
    }
    db.log(&g.id, &format!("exited ({rc})"));
    let mut sent = true;
    if let Some((d, ready)) = &kept {
        match crate::emulators::push_data(cfg, d, ready) {
            Ok(_) if cfg.guest() => {}
            Ok(n) => db.log(&g.id, &format!("{n} {} files (saves, states, settings) backed up", d.name)),
            Err(e) => {
                sent = false;
                db.log(&g.id, &format!("{} data not backed up: {e:#}", d.name));
            }
        }
    }
    match saves::backup(cfg, g) {
        Ok(()) => db.log(&g.id, "saves backed up"),
        Err(e) => {
            sent = false;
            db.log(&g.id, &format!("saves not backed up: {e:#}"));
        }
    }
    // otherwise the note stays, and the app sends them later
    if let Some(p) = playing.filter(|_| sent) {
        p.sent();
    }
    if hung {
        let how = if cfg.guest() { "Your saves are on this PC." } else if sent { "Your saves are backed up." } else { "Your saves are on this PC; Steam-Fan sends them to the shelf when it can." };
        crate::notify("Ryujinx was stuck, so Steam-Fan closed it", how);
    }
    Ok(rc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::{Kind, Platform};

    /// The shelf only knows the setup; what that made is what's played from then on.
    #[test]
    fn what_the_setup_made_is_started() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let g = crate::shelf::Game {
            id: "recomp:Zelda/Tears".into(), kind: Kind::Recomp, rel: "Zelda/Tears".into(), system: String::new(), name: "Tears".into(), version: String::new(),
            group: "Zelda".into(), program: "Setup.exe".into(), platform: Platform::Windows, appid: 0, buildid: String::new(), installdir: String::new(), size: 0, built: 0, packed: false,
        };
        let put = |n: &str, x: &str| std::fs::write(d.join(n), x).unwrap();
        put("Setup.exe", "x");
        assert_eq!(made_since(d, &g), None);
        put("recomplauncher.json", r#"{"start": {"program": ["game.exe", "Setup.exe"]}, "prepare": {"done": ["{install}/game.exe"]}}"#);
        assert_eq!(made_since(d, &g), None, "not made yet");
        put("game.exe", "x");
        assert_eq!(made_since(d, &g).as_deref(), Some("game.exe"));
        assert_eq!(made_since(d, &Game { platform: Platform::Linux, ..g.clone() }), None);
        assert_eq!(made_since(d, &Game { program: "game.exe".into(), ..g }), None);
    }

    /// An update gave the program another name, and Steam still starts the old one.
    #[test]
    fn a_program_with_a_new_name_is_started() {
        let t = tempfile::tempdir().unwrap();
        let cfg = Config { recomp_local: t.path().to_string_lossy().into(), ..Default::default() };
        let mut g = crate::shelf::Game {
            id: "recomp:Mario/Wonder".into(), kind: Kind::Recomp, rel: "Mario/Wonder".into(), system: String::new(), name: "Wonder".into(), version: String::new(),
            group: "Mario".into(), program: "Wonder-v1.3.0.AppImage".into(), platform: crate::shelf::Platform::Linux, appid: 0, buildid: String::new(), installdir: String::new(), size: 0, built: 0, packed: false,
        };
        let here = g.local_path(&cfg);
        std::fs::create_dir_all(&here).unwrap();
        std::fs::write(here.join(&g.program), "").unwrap();
        let s = |n: &str| here.join(n).to_string_lossy().into_owned();
        let cmd = |n: &str| vec!["reaper".to_string(), "--".into(), s(n), "--play".into(), s("song.txt")];
        assert_eq!(retarget(&cfg, &g, &cmd("Wonder-v1.2.0.AppImage")), cmd("Wonder-v1.3.0.AppImage"));
        assert_eq!(retarget(&cfg, &g, &cmd(&g.program)), cmd(&g.program));
        // the old one is still there: that's what Steam means
        std::fs::write(here.join("Wonder-v1.2.0.AppImage"), "").unwrap();
        assert_eq!(retarget(&cfg, &g, &cmd("Wonder-v1.2.0.AppImage")), cmd("Wonder-v1.2.0.AppImage"));
        g.program = String::new();
        assert_eq!(retarget(&cfg, &g, &cmd("gone.AppImage")), cmd("gone.AppImage"));
    }

    /// A recomp that crashes while it closes is gone at once: no crash file is written.
    #[cfg(unix)]
    #[test]
    fn a_recomp_leaves_no_crash_file() {
        let mut c = Command::new("sh");
        c.args(["-c", "ulimit -S -c"]);
        no_crash_file(&mut c);
        assert_eq!(String::from_utf8(c.output().unwrap().stdout).unwrap().trim(), "0");
    }

    /// Steam only hands the controller to a window it can see: recomps get an X11 one from it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_recomp_started_by_steam_opens_a_window_steam_sees() {
        let with = |set: &[(&str, &str)], kind| {
            let set: Vec<(String, String)> = set.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            seen_by_steam(kind, Platform::Linux, |k| set.iter().find(|(n, _)| n == k).map(|(_, v)| v.into()))
        };
        let steam = [("SteamGameId", "1"), ("DISPLAY", ":1")];
        assert_eq!(with(&steam, Kind::Recomp), Some(("SDL_VIDEO_DRIVER", "x11,wayland")));
        assert_eq!(with(&steam, Kind::Fan), None);
        assert_eq!(with(&steam[1..], Kind::Recomp), None, "not started by Steam");
        assert_eq!(with(&steam[..1], Kind::Recomp), None, "no X11 here");
        assert_eq!(with(&[steam[0], steam[1], ("SDL_VIDEO_DRIVER", "wayland")], Kind::Recomp), None, "set by hand");
        assert_eq!(with(&[steam[0], steam[1], ("SDL_VIDEODRIVER", "wayland")], Kind::Recomp), None, "set by hand, the old name");
    }

    /// A game still packed says what to unpack instead of being copied to the PC for nothing.
    #[test]
    fn a_packed_emulator_game_says_so() {
        let t = tempfile::tempdir().unwrap();
        let cfg = Config { shelf: t.path().to_string_lossy().into(), rom_local: t.path().join("pc").to_string_lossy().into(), ..Default::default() };
        let game = t.path().join("roms/Switch/Games/Super Smash Bros Ultimate");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("Smash [01006A800016E000].xci.rar"), b"Rar!").unwrap();
        let scan = crate::shelf::read_rom_system(t.path(), "Switch", cfg.emulator("switch").unwrap()).unwrap();
        let g = &scan.games[0];
        assert!(g.program.is_empty());
        let why = unstartable(&cfg, g).unwrap();
        assert!(why.contains("still packed") && why.contains("Smash [01006A800016E000].xci.rar") && why.contains(".xci"), "{why}");
        assert!(rom_command(&cfg, g).is_err());
        // unpacked: it starts
        let mut g = g.clone();
        g.program = "Smash.xci".into();
        assert!(unstartable(&cfg, &g).is_none());
    }

    /// The full Proton log is for one start: left on, it grew to over 100 GB.
    #[test]
    fn full_log_is_for_one_start_only() {
        if !crate::platform::LINUX {
            return;
        }
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        std::env::remove_var("PROTON_LOG");
        std::env::remove_var("WINEDEBUG");
        std::env::remove_var("STEAM_COMPAT_DATA_PATH");
        let shelf = t.path().join("shelf");
        std::fs::create_dir_all(shelf.join("fangames")).unwrap();
        let cfg = Config { shelf: shelf.to_string_lossy().into(), fan_local: t.path().join("games").to_string_lossy().into(), ..Default::default() };
        let g = Game {
            id: Game::make_id(Kind::Fan, "", "Sonic/Sonic Boll Deluxe"),
            kind: Kind::Fan,
            rel: "Sonic/Sonic Boll Deluxe".into(),
            system: String::new(),
            name: "Sonic Boll Deluxe".into(),
            version: String::new(),
            group: "Sonic".into(),
            program: "boll.exe".into(),
            platform: Platform::Windows,
            appid: 0,
            buildid: String::new(),
            installdir: String::new(),
            size: 0,
            built: 0, packed: false,
        };
        std::fs::create_dir_all(g.local_path(&cfg)).unwrap();
        let db = Db::open(&t.path().join("library.db")).unwrap();
        // stands in for Proton: notes what WINEDEBUG it was given
        let seen = t.path().join("winedebug");
        let cmd = vec!["sh".to_string(), "-c".into(), format!("printf '%s' \"$WINEDEBUG\" > '{}'", seen.display())];
        set_detailed_log(&g, true).unwrap();
        assert!(detailed_log(&g));
        run_program(&cfg, &db, &g, &cmd).unwrap();
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), "", "this start: Proton's own full log");
        assert!(!detailed_log(&g), "switched off by the start");
        run_program(&cfg, &db, &g, &cmd).unwrap();
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), "-all,err+all,+seh", "the next start: the normal log");
        std::env::remove_var("XDG_DATA_HOME");
    }
}
