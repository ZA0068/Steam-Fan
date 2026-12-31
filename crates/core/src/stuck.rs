//! Ryujinx sometimes hangs when a game is stopped: it says it's stopping, but one of the game's
//! threads never ends, so neither its menu nor its window reacts any more. Steam then keeps
//! showing the game as running, and the saves aren't backed up, as Steam-Fan waits for the end.
//!
//! So Steam-Fan reads along with what Ryujinx prints while a game runs. When it's still stuck
//! some seconds after it began stopping, Steam-Fan ends it. A stop that works (back to
//! Ryujinx's own list) or its Restart (a game loads again) is left alone.

use anyhow::Result;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long stopping a game may take.
pub const PATIENCE: Duration = Duration::from_secs(15);

/// Is this the emulator that hangs? (`ryujinx`, `Ryujinx.exe`, `ryujinx-canary-…AppImage`)
pub fn may_hang(program: &str) -> bool {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    name.to_lowercase().starts_with("ryujinx")
}

/// When the game that runs now began to stop, from the lines Ryujinx prints.
#[derive(Default)]
struct Watch {
    stopping: Option<Instant>,
}

impl Watch {
    fn line(&mut self, line: &str, now: Instant) {
        // "Gpu : Flushing threaded commands...": the last thing it does with the picture
        if line.contains("Flushing threaded commands") {
            self.stopping.get_or_insert(now);
        // "Application LoadGuestApplication: …": a game loads (again)
        } else if line.contains("LoadGuestApplication:") {
            self.stopping = None;
        }
    }
}

/// Run the emulator and wait for its end; `heard` gets each line it prints. True: it hung after
/// its game was stopped, and was ended.
pub fn run(mut command: Command, patience: Duration, mut heard: impl FnMut(&str) + Send + 'static) -> std::io::Result<(ExitStatus, bool)> {
    let mut child = command.stdout(Stdio::piped()).spawn()?;
    let watch = Arc::new(Mutex::new(Watch::default()));
    if let Some(out) = child.stdout.take() {
        let watch = watch.clone();
        // Not waited for at the end: an AppImage's helper keeps this open a little longer.
        std::thread::spawn(move || {
            let mut out = BufReader::new(out);
            let mut line = Vec::new();
            while matches!(out.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                let text = String::from_utf8_lossy(&line);
                watch.lock().unwrap().line(&text, Instant::now());
                heard(&text);
                // on to where it went before: Steam's log, or the terminal
                let _ = std::io::stdout().write_all(&line);
                line.clear();
            }
        });
    }
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((status, false));
        }
        let late = |w: &Mutex<Watch>| w.lock().unwrap().stopping.is_some_and(|t| t.elapsed() >= patience);
        // (looked at again after checking its threads: a game may have begun to load meanwhile)
        if late(&watch) && game_lives(&child) && late(&watch) {
            child.kill()?;
            return Ok((child.wait()?, true));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Does the emulator still run (a part of) a game? On Linux by the names of its threads: those
/// of a game are called so (a name holds 15 characters). Elsewhere: it keeps the processor busy, which its list of games
/// doesn't.
fn game_lives(child: &Child) -> bool {
    #[cfg(target_os = "linux")]
    {
        const GAME: &[&str] = &["HLE.OsThread", "HLE.GuestThread", "HLE.KThread"];
        std::fs::read_dir(format!("/proc/{}/task", child.id()))
            .map(|rd| rd.flatten().any(|t| std::fs::read_to_string(t.path().join("comm")).is_ok_and(|n| GAME.iter().any(|g| n.starts_with(g)))))
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        let pid = Pid::from_u32(child.id());
        let mut sys = System::new();
        let mut look = || sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_cpu());
        look();
        std::thread::sleep(Duration::from_secs(3));
        look();
        sys.process(pid).is_some_and(|p| p.cpu_usage() >= 50.0)
    }
}

/// `run`, or simply waiting for a program that isn't known to hang.
pub fn status(mut command: Command, heard: impl FnMut(&str) + Send + 'static) -> Result<(ExitStatus, bool)> {
    if may_hang(&command.get_program().to_string_lossy()) {
        Ok(run(command, PATIENCE, heard)?)
    } else {
        Ok((command.status()?, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STOP: &str = "00:01:11.177 |I| GPU.MainThread Gpu : Flushing threaded commands...";
    const LOAD: &str = "00:00:00.458 |N| Application LoadGuestApplication: Using Firmware Version: 23.5.0";

    #[test]
    fn knows_ryujinx_by_its_program() {
        for p in ["ryujinx", "/opt/Ryujinx", "C:\\Emulators\\Ryujinx.exe", "/e/ryujinx/ryujinx-canary-1.4.18-x64.AppImage"] {
            assert!(may_hang(p), "{p}");
        }
        for p in ["/games/ryujinx/cemu", "dolphin-emu", ""] {
            assert!(!may_hang(p), "{p}");
        }
    }

    #[test]
    fn a_restart_is_not_a_hang() {
        let mut w = Watch::default();
        let t = Instant::now();
        w.line(LOAD, t);
        assert!(w.stopping.is_none());
        w.line(STOP, t);
        w.line(STOP, t + Duration::from_secs(5));
        assert_eq!(w.stopping, Some(t), "counted from the first");
        w.line("Application RestartEmulation: Restart requested for 'X'", t);
        assert!(w.stopping.is_some(), "asked for, but nothing loads yet");
        w.line(LOAD, t);
        assert!(w.stopping.is_none());
    }

    /// Stand-ins for Ryujinx: a shell whose thread is named as a game's are.
    #[cfg(target_os = "linux")]
    fn stand_in(script: &str) -> (ExitStatus, bool, Duration) {
        let mut c = Command::new("bash");
        c.args(["-c", script]);
        let t = Instant::now();
        let (s, hung) = run(c, Duration::from_secs(2), |_| {}).unwrap();
        (s, hung, t.elapsed())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ends_only_one_that_hangs() {
        let game = "printf HLE.OsThread.26 > /proc/$$/comm";
        std::thread::scope(|s| {
            // stuck: ended, soon after the time it gets
            let stuck = s.spawn(move || stand_in(&format!("{game}; echo '{LOAD}'; echo '{STOP}'; while :; do sleep 0.2; done")));
            // no stop: a game that runs on is left alone
            let plays = s.spawn(move || stand_in(&format!("{game}; echo '{LOAD}'; sleep 5; exit 3")));
            // stopped well, back in Ryujinx's list
            let list = s.spawn(move || stand_in(&format!("{game}; echo '{STOP}'; printf Ryujinx > /proc/$$/comm; sleep 5; exit 4")));
            // restarted
            let again = s.spawn(move || stand_in(&format!("{game}; echo '{STOP}'; sleep 1; echo '{LOAD}'; sleep 5; exit 5")));
            let (_, hung, took) = stuck.join().unwrap();
            assert!(hung && took >= Duration::from_secs(2) && took < Duration::from_secs(5), "{took:?}");
            for (h, code) in [(plays, 3), (list, 4), (again, 5)] {
                let (status, hung, _) = h.join().unwrap();
                assert!(!hung);
                assert_eq!(status.code(), Some(code));
            }
        });
    }
}
