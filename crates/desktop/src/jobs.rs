//! Work that takes a while (copying, reading the shelf, artwork) runs on its own
//! thread. The window gets a `jobs` event whenever something changes, and a
//! `library-changed` event when the game list should be read again.
//!
//! Heavy work (adding games, downloads, copies, checks) waits in line: a few at once
//! (`queue::AT_ONCE`), the rest start by themselves when one finishes.
//!
//! What another Steam-Fan on this PC does (a command in a terminal) is in the list too, with its
//! own Stop, and the window's jobs are told to the others (`running`).

use serde::Serialize;
use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use steam_fan_core::queue::{self, Line};
use steam_fan_core::running::{self, Work};
use steam_fan_core::transfer::{self, Cancel, Progress, Speed};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct JobView {
    pub id: u64,
    pub title: String,
    /// What it does ("add", "copy", "read", "steam", …): the window keeps only the buttons
    /// that would get in its way waiting.
    pub what: Cow<'static, str>,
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
    /// Started in a terminal, not in this window.
    pub outside: bool,
}

impl From<Work> for JobView {
    fn from(w: Work) -> JobView {
        JobView {
            id: w.id,
            title: w.title,
            what: w.what.into(),
            game: w.game,
            waiting: w.waiting,
            status: w.status,
            done_bytes: w.done_bytes,
            total_bytes: w.total_bytes,
            speed: w.speed,
            time_left: w.time_left,
            fraction: w.fraction,
            done: w.done,
            error: w.error,
            result: w.result,
            outside: true,
        }
    }
}

/// The window's jobs for the others on this PC. (What's long finished isn't news.)
fn told(list: &[JobView]) -> Vec<Work> {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let work = |j: &JobView| Work {
        id: running::id_of(j.id),
        by: "window".into(),
        title: j.title.clone(),
        what: j.what.to_string(),
        game: j.game.clone(),
        waiting: j.waiting,
        status: j.status.clone(),
        done_bytes: j.done_bytes,
        total_bytes: j.total_bytes,
        speed: j.speed,
        time_left: j.time_left,
        fraction: j.fraction,
        at,
        ..Default::default()
    };
    list.iter().filter(|j| !j.done).map(work).collect()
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
    /// What other Steam-Fans on this PC do.
    others: Arc<Mutex<Vec<JobView>>>,
}

impl Default for Jobs {
    fn default() -> Self {
        Jobs { next: AtomicU64::new(0), list: Arc::default(), cancels: Mutex::default(), line: Line::new(queue::AT_ONCE), others: Arc::default() }
    }
}

/// Handed to the work: report progress, check for Stop.
#[derive(Clone)]
pub struct Ctx {
    id: u64,
    list: Arc<Mutex<Vec<JobView>>>,
    others: Arc<Mutex<Vec<JobView>>>,
    handle: AppHandle,
    pub cancel: Cancel,
    last: Arc<Mutex<std::time::Instant>>,
    speed: Arc<Mutex<Speed>>,
}

/// The jobs as they are now, to the window and the tray (which shows them while the window is closed).
fn show(handle: &AppHandle, list: &Mutex<Vec<JobView>>, others: &Mutex<Vec<JobView>>, force: bool) {
    let all = together(list, others);
    crate::tray::jobs(handle, &all, force);
    let _ = handle.emit("jobs", all);
}

fn together(list: &Mutex<Vec<JobView>>, others: &Mutex<Vec<JobView>>) -> Vec<JobView> {
    let mut all = list.lock().unwrap().clone();
    all.extend(others.lock().unwrap().iter().cloned());
    all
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
            show(&self.handle, &self.list, &self.others, force);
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
                what: on.what.into(),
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
            others: self.others.clone(),
            handle: handle.clone(),
            cancel,
            last: Arc::new(Mutex::new(std::time::Instant::now())),
            speed: Arc::default(),
        };
        show(handle, &self.list, &self.others, true);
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
        together(&self.list, &self.others)
    }

    /// Follow what the other Steam-Fans on this PC do, and tell them what this one does.
    pub fn follow(&self, handle: AppHandle) {
        let (list, others) = (self.list.clone(), self.others.clone());
        std::thread::spawn(move || {
            let mut said: Vec<Work> = vec![];
            loop {
                let now = told(&list.lock().unwrap());
                if now != said {
                    running::publish(&now);
                    said = now;
                }
                for n in running::stops_for_me() {
                    handle.state::<crate::App>().jobs.cancel(n);
                }
                let fresh: Vec<JobView> = running::others().into_iter().map(Into::into).collect();
                let was = std::mem::replace(&mut *others.lock().unwrap(), fresh.clone());
                if was != fresh {
                    let ended = |j: &&JobView| j.done && !was.iter().any(|w| w.id == j.id && w.done);
                    let some_ended = fresh.iter().any(|j| ended(&j));
                    show(&handle, &list, &others, some_ended || was.len() != fresh.len());
                    // it may have added or removed a game
                    if some_ended {
                        let _ = handle.emit("library-changed", ());
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(1000));
            }
        });
    }

    /// Is work of this kind going on?
    pub fn running(&self, what: &str) -> bool {
        self.list.lock().unwrap().iter().any(|j| !j.done && j.what == what)
    }

    pub fn cancel(&self, id: u64) {
        if let Some((_, c)) = self.cancels.lock().unwrap().iter().find(|(i, _)| *i == id) {
            c.cancel();
        } else if self.others.lock().unwrap().iter().any(|j| j.id == id && !j.done) {
            running::stop(id);
        }
    }
}
