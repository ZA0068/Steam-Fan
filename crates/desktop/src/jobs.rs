//! Work that takes a while (copying, reading the shelf, artwork) runs on its own
//! thread. The window gets a `jobs` event whenever something changes, and a
//! `library-changed` event when the game list should be read again.
//!
//! Heavy work (adding games, downloads, copies, checks) waits in line: a few at once
//! (`queue::AT_ONCE`), the rest start by themselves when one finishes.

use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use steam_fan_core::queue::{self, Line};
use steam_fan_core::transfer::{self, Cancel, Progress, Speed};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize, Default)]
pub struct JobView {
    pub id: u64,
    pub title: String,
    /// What it does ("add", "copy", "read", "steam", …): the window keeps only the buttons
    /// that would get in its way waiting.
    pub what: &'static str,
    /// The game or version it works on.
    pub game: Option<String>,
    /// In line: not started yet.
    pub waiting: bool,
    pub status: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// Bytes a second now, and the seconds left at that speed.
    pub speed: Option<u64>,
    pub time_left: Option<u64>,
    pub fraction: Option<f32>,
    pub done: bool,
    pub error: Option<String>,
    pub result: Option<String>,
}

/// What a job is, for the window and the line.
pub struct On {
    what: &'static str,
    game: Option<String>,
    heavy: bool,
}

impl On {
    /// Waits in line for its turn.
    pub fn heavy(what: &'static str, game: Option<String>) -> On {
        On { what, game, heavy: true }
    }
    /// Starts at once.
    pub fn light(what: &'static str, game: Option<String>) -> On {
        On { what, game, heavy: false }
    }
}

pub struct Jobs {
    next: AtomicU64,
    list: Arc<Mutex<Vec<JobView>>>,
    cancels: Mutex<Vec<(u64, Cancel)>>,
    line: Arc<Line>,
}

impl Default for Jobs {
    fn default() -> Self {
        Jobs { next: AtomicU64::new(0), list: Arc::default(), cancels: Mutex::default(), line: Line::new(queue::AT_ONCE) }
    }
}

/// Handed to the work: report progress, check for Stop.
#[derive(Clone)]
pub struct Ctx {
    id: u64,
    list: Arc<Mutex<Vec<JobView>>>,
    handle: AppHandle,
    pub cancel: Cancel,
    last: Arc<Mutex<std::time::Instant>>,
    speed: Arc<Mutex<Speed>>,
}

impl Ctx {
    fn update(&self, f: impl FnOnce(&mut JobView), force: bool) {
        {
            let mut l = self.list.lock().unwrap();
            if let Some(j) = l.iter_mut().find(|j| j.id == self.id) {
                f(j);
            }
        }
        let mut last = self.last.lock().unwrap();
        if force || last.elapsed().as_millis() > 120 {
            *last = std::time::Instant::now();
            let list = self.list.lock().unwrap().clone();
            // the tray shows it too: there while the window is closed
            crate::tray::jobs(&self.handle, &list, force);
            let _ = self.handle.emit("jobs", list);
        }
    }
    pub fn status(&self, s: &str) {
        let s = s.to_string();
        self.update(|j| j.status = s, false);
    }
    pub fn progress(&self, p: &Progress) {
        let (d, t, frac) = (p.done_bytes, p.total_bytes, p.fraction());
        let cur = p.current.clone();
        let speed = self.speed.lock().unwrap().follow(p);
        let time_left = transfer::time_left(p, speed);
        self.update(
            |j| {
                j.done_bytes = d;
                j.total_bytes = t;
                j.speed = speed;
                j.time_left = time_left;
                j.fraction = Some(frac);
                j.status = cur;
            },
            false,
        );
    }
    /// The game list changed: the window reads it again.
    pub fn reload(&self) {
        let _ = self.handle.emit("library-changed", ());
    }
}

impl Jobs {
    pub fn start(&self, handle: &AppHandle, title: &str, on: On, work: impl FnOnce(Ctx) -> anyhow::Result<String> + Send + 'static) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let cancel = Cancel::default();
        {
            let mut l = self.list.lock().unwrap();
            // forget finished jobs older than the last few
            let finished: Vec<u64> = l.iter().filter(|j| j.done).map(|j| j.id).collect();
            if finished.len() > 8 {
                let drop: Vec<u64> = finished[..finished.len() - 8].to_vec();
                l.retain(|j| !drop.contains(&j.id));
            }
            l.push(JobView {
                id,
                title: title.to_string(),
                what: on.what,
                game: on.game,
                waiting: on.heavy,
                status: if on.heavy { "waiting in line".into() } else { String::new() },
                ..Default::default()
            });
        }
        {
            let mut c = self.cancels.lock().unwrap();
            let running: Vec<u64> = self.list.lock().unwrap().iter().filter(|j| !j.done).map(|j| j.id).collect();
            c.retain(|(i, _)| running.contains(i));
            c.push((id, cancel.clone()));
        }
        let ctx = Ctx {
            id,
            list: self.list.clone(),
            handle: handle.clone(),
            cancel,
            last: Arc::new(Mutex::new(std::time::Instant::now())),
            speed: Arc::default(),
        };
        let list = self.list.lock().unwrap().clone();
        crate::tray::jobs(handle, &list, true);
        let _ = handle.emit("jobs", list);
        let line = on.heavy.then(|| self.line.clone());
        std::thread::spawn(move || {
            let turn = match &line {
                Some(line) => match line.wait(id, &ctx.cancel, |ahead| ctx.update(|j| j.status = queue::waiting_text(ahead), true)) {
                    Some(t) => {
                        ctx.update(
                            |j| {
                                j.waiting = false;
                                j.status = "starting".into();
                            },
                            true,
                        );
                        Some(t)
                    }
                    None => {
                        ctx.update(
                            |j| {
                                j.done = true;
                                j.waiting = false;
                                j.error = Some("stopped before it started".into());
                            },
                            true,
                        );
                        return;
                    }
                },
                None => None,
            };
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(ctx.clone()))).unwrap_or_else(|_| Err(anyhow::anyhow!("the job crashed")));
            // the next one in line starts now
            drop(turn);
            let stopped = ctx.cancel.is_cancelled();
            ctx.update(
                |j| {
                    j.done = true;
                    match r {
                        Ok(m) => j.result = Some(m),
                        Err(_) if stopped => j.error = Some("stopped".into()),
                        Err(e) => j.error = Some(format!("{e:#}")),
                    }
                },
                true,
            );
            ctx.reload();
        });
        id
    }

    pub fn list(&self) -> Vec<JobView> {
        self.list.lock().unwrap().clone()
    }

    /// Is work of this kind going on?
    pub fn running(&self, what: &str) -> bool {
        self.list.lock().unwrap().iter().any(|j| !j.done && j.what == what)
    }

    pub fn cancel(&self, id: u64) {
        if let Some((_, c)) = self.cancels.lock().unwrap().iter().find(|(i, _)| *i == id) {
            c.cancel();
        }
    }
}
