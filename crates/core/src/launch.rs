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
pub fn retarget(cfg: &Config, g: &Game, cmd: &[String]) -> Vec<String> {
    if g.version.is_empty() || g.program.is_empty() {
        return cmd.to_vec();
    }
    let want = g.local_path(cfg).join(&g.program);
    // the folder that holds every version on this PC
    let mut versions = g.local_path(cfg);
    versions.pop();
    cmd.iter()
        .map(|a| {
            let p = Path::new(a.trim_matches('"'));
            if p.starts_with(&versions) && !p.starts_with(g.local_path(cfg)) && crate::shelf::is_program(&a.to_lowercase()) {
                want.to_string_lossy().into_owned()
            } else {
                a.clone()
            }
        })
        .collect()
}

pub fn run_program(cfg: &Config, db: &Db, g: &Game, cmd: &[String]) -> Result<i32> {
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
    let cmd = retarget(cfg, g, cmd);
    let cmd = &cmd[..];
    db.log(&g.id, "started");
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
    command.args(&cmd[1..]).current_dir(&dir);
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
    let status = command.status().with_context(|| format!("cannot start {}", cmd[0]))?;
    let rc = status.code().unwrap_or(1);
    db.log(&g.id, &format!("exited ({rc})"));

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
        crate::notify(&format!("{}: saves not backed up", g.name), "The shelf isn't reachable. They are copied next time you play while it's on.");
    } else {
        db.log(&g.id, "saves backed up");
    }
    Ok(rc)
}

/// The emulator Steam-Fan keeps for a system, if the settings pick one.
pub fn rom_emulator(cfg: &Config, g: &Game) -> Option<&'static crate::emulators::Def> {
    cfg.emulator(&g.system).filter(|e| !e.uses.is_empty()).and_then(|e| crate::emulators::def(&e.uses))
}

/// Why an emulator game can't start at all: its folder has no file its emulator starts (it's
/// often still packed: a .rar, a .7z). None: it has one.
pub fn rom_unstartable(cfg: &Config, g: &Game) -> Option<String> {
    if g.kind != Kind::Rom || !g.program.is_empty() {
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
            "{} is still packed, so there's nothing the emulator can start yet:\n\n{}\n\nUnpack it in its folder on the shelf ({}): the game file ({types}) has to be there. Then Read shelf in Steam-Fan.",
            g.name,
            packed.join("\n"),
            d.display()
        ),
        _ => format!("{} has no file the emulator starts ({types}).", g.name),
    })
}

/// The command line as it will be, for showing: without copying the emulator from the shelf
/// first (that waits until Play).
pub fn rom_command_shown(cfg: &Config, g: &Game) -> String {
    if let Some(why) = rom_unstartable(cfg, g) {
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
    if let Some(why) = rom_unstartable(cfg, g) {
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
    if let Some(why) = rom_unstartable(cfg, g) {
        bail!("{why}");
    }
    // an emulator Steam-Fan keeps: from the shelf, set up, its saves and settings synced
    let kept = match rom_emulator(cfg, g) {
        Some(d) => {
            let ready = crate::emulators::prepare(cfg, d, &crate::transfer::Cancel::default(), &mut |_| {}, &mut |_| {})?;
            if cfg.shelf_online() {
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
    let status = Command::new(&cmd[0])
        .args(&cmd[1..])
        .current_dir(if local.is_dir() { &local } else { local.parent().unwrap_or(&local) })
        .status()
        .with_context(|| format!("cannot start {}. Is it installed? (settings: emulator for {})", cmd[0], g.system))?;
    let rc = status.code().unwrap_or(1);
    db.log(&g.id, &format!("exited ({rc})"));
    if let Some((d, ready)) = &kept {
        match crate::emulators::push_data(cfg, d, ready) {
            Ok(n) => db.log(&g.id, &format!("{n} {} files (saves, states, settings) backed up", d.name)),
            Err(e) => db.log(&g.id, &format!("{} data not backed up: {e:#}", d.name)),
        }
    }
    match saves::backup(cfg, g) {
        Ok(()) => db.log(&g.id, "saves backed up"),
        Err(e) => db.log(&g.id, &format!("saves not backed up: {e:#}")),
    }
    Ok(rc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::{Kind, Platform};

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
        let why = rom_unstartable(&cfg, g).unwrap();
        assert!(why.contains("still packed") && why.contains("Smash [01006A800016E000].xci.rar") && why.contains(".xci"), "{why}");
        assert!(rom_command(&cfg, g).is_err());
        // unpacked: it starts
        let mut g = g.clone();
        g.program = "Smash.xci".into();
        assert!(rom_unstartable(&cfg, &g).is_none());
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
            built: 0,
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
