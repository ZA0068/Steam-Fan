//! What a command is busy with: a line here in the terminal, and a job in Steam-Fan's window
//! (with Stop), where it's seen although it was started here.

use std::io::{IsTerminal, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use steam_fan_core::running::Told;
use steam_fan_core::transfer::{self, human, Cancel, Progress};

#[derive(Clone)]
pub struct Work {
    told: Told,
    line: Arc<Mutex<Line>>,
}

struct Line {
    /// Someone is looking: one line that changes. Else (a log file) a new line now and then.
    live: bool,
    last: Option<Instant>,
    /// The changing line is on the screen: what comes next begins below it.
    open: bool,
    step: String,
}

impl Line {
    fn below(&mut self) {
        if self.open {
            eprintln!();
            self.open = false;
        }
    }
}

/// ` 47%  8.3 GB of 17.6 GB  13.8 MB/s · 9.3 GB left · about 12 min`
fn how_far(p: &Progress, speed: Option<u64>) -> String {
    format!("{:>3.0}%  {} of {}  {}", p.fraction() * 100.0, human(p.done_bytes), human(p.total_bytes), transfer::pace(p, speed))
}

impl Work {
    /// `title`, `what` and `game` as the window's own jobs have them (`Adding X to the shelf`, `add`).
    pub fn start(title: &str, what: &str, game: Option<&str>) -> Work {
        eprintln!("{title}");
        let line = Line { live: std::io::stderr().is_terminal(), last: None, open: false, step: String::new() };
        Work { told: Told::start(title, what, game.map(str::to_string)), line: Arc::new(Mutex::new(line)) }
    }

    /// Set when someone pressed Stop, in the window or with `steam-fan jobs --stop`.
    pub fn cancel(&self) -> Cancel {
        self.told.cancel()
    }

    /// For the steps it goes through.
    pub fn say(&self) -> impl FnMut(&str) + 'static {
        let me = self.clone();
        move |s| {
            me.told.status(s);
            let mut l = me.line.lock().unwrap_or_else(|e| e.into_inner());
            if l.step != s {
                l.below();
                eprintln!("  {s} ...");
                l.step = s.to_string();
                l.last = None;
            }
        }
    }

    /// For how far it is.
    pub fn bar(&self) -> impl FnMut(&Progress) + 'static {
        let me = self.clone();
        move |p| {
            let speed = me.told.progress(p);
            if p.total_bytes == 0 {
                return;
            }
            let mut l = me.line.lock().unwrap_or_else(|e| e.into_inner());
            let every = if l.live { Duration::from_millis(100) } else { Duration::from_secs(10) };
            let end = p.done_bytes == p.total_bytes;
            if !(end && l.live) && l.last.is_some_and(|t| t.elapsed() < every) {
                return;
            }
            l.last = Some(Instant::now());
            if l.live {
                // (as wide as the longest: what was there before is gone)
                eprint!("\r  {:<76}", how_far(p, speed));
                let _ = std::io::stderr().flush();
                l.open = true;
            } else {
                eprintln!("  {}", how_far(p, speed));
            }
        }
    }

    /// It's over: say how it went. The command's exit code.
    pub fn done(&self, how: anyhow::Result<String>) -> i32 {
        self.line.lock().unwrap_or_else(|e| e.into_inner()).below();
        match how {
            Ok(m) => {
                self.told.finish(Ok(&m));
                if !m.trim().is_empty() {
                    println!("{}", m.trim());
                }
                0
            }
            Err(e) => {
                let stopped = self.cancel().is_cancelled();
                self.told.finish(Err(&format!("{e:#}")));
                if stopped {
                    eprintln!("steam-fan: stopped");
                } else {
                    eprintln!("steam-fan: {e:#}");
                }
                1
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_far_it_is() {
        let p = Progress { done_bytes: 8_300_000_000, total_bytes: 17_600_000_000, ..Default::default() };
        let l = how_far(&p, Some(13_800_000));
        assert!(l.starts_with(" 47%  8.3 GB of 17.6 GB  13.8 MB/s · 9.3 GB left"), "{l}");
    }
}
