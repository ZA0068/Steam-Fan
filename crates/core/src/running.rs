//! What every Steam-Fan on this PC is busy with. The window shows an upload that was started in a
//! terminal (or by a program in the background) like its own, with Stop, and `steam-fan jobs`
//! shows the window's.
//!
//! Each program keeps its list in a small file of its own, `running/<its process>.json` in the
//! data folder. A file whose program is gone (Ctrl+C, a crash) counts as nothing and is cleared
//! away. Stop is a file too, `running/<the job>.stop`: the job's program looks for it.

use crate::transfer::{self, Cancel, Progress, Speed};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a finished one stays to be seen.
const SHOWN: u64 = 60;
/// How often a program writes how far it is.
const EVERY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Work {
    /// One number for it on the whole PC.
    pub id: u64,
    /// Where it was started: `terminal` or `window`.
    pub by: String,
    pub title: String,
    /// What it does ("add", "copy", …), as the window's jobs say it.
    pub what: String,
    /// The game it works on.
    pub game: Option<String>,
    pub waiting: bool,
    pub status: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub speed: Option<u64>,
    pub time_left: Option<u64>,
    pub fraction: Option<f32>,
    pub done: bool,
    pub error: Option<String>,
    pub result: Option<String>,
    /// When this was written (seconds since 1970).
    pub at: u64,
}

fn dir() -> PathBuf {
    crate::config::data_dir().join("running")
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A job's number on the whole PC, from its number in its program. (Small enough for the window,
/// which counts exactly up to 2^53.)
pub fn id_of(n: u64) -> u64 {
    (1 << 50) | ((std::process::id() as u64) << 20) | (n & 0xf_ffff)
}

/// The number in this program, when it's one of its own.
pub fn own(id: u64) -> Option<u64> {
    let n = id & 0xf_ffff;
    (id_of(n) == id).then_some(n)
}

/// Say what this program is busy with (nothing: its file goes).
pub fn publish(list: &[Work]) {
    let file = dir().join(format!("{}.json", std::process::id()));
    if list.is_empty() {
        let _ = fs::remove_file(&file);
        return;
    }
    let _ = fs::create_dir_all(dir());
    let part = file.with_extension("part");
    if let Ok(b) = serde_json::to_vec(list) {
        // (written beside and renamed: nobody reads half a list)
        let _ = fs::write(&part, b).and_then(|_| fs::rename(&part, &file));
    }
}

/// What the other Steam-Fans on this PC are busy with, and what they finished just now.
pub fn others() -> Vec<Work> {
    let me = std::process::id();
    let mut out = vec![];
    for e in fs::read_dir(dir()).into_iter().flatten().flatten() {
        let p = e.path();
        let Some(pid) = p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<u32>().ok()).filter(|_| p.extension().is_some_and(|x| x == "json")) else {
            clear_old(&p);
            continue;
        };
        if pid == me {
            continue;
        }
        let list: Vec<Work> = fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let gone = !crate::platform::alive(pid);
        let t = now();
        let shown: Vec<Work> = list.into_iter().filter(|w| if w.done { t.saturating_sub(w.at) < SHOWN } else { !gone }).collect();
        if gone && shown.is_empty() {
            let _ = fs::remove_file(&p);
        }
        out.extend(shown);
    }
    out.sort_by_key(|w| w.id);
    out
}

/// A half-written file or a Stop nobody took, from long ago.
fn clear_old(p: &std::path::Path) {
    if fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(3600)) {
        let _ = fs::remove_file(p);
    }
}

/// Ask the program it runs in to stop a job.
pub fn stop(id: u64) {
    let _ = fs::create_dir_all(dir());
    let _ = fs::write(dir().join(format!("{id}.stop")), "");
}

/// Was this one asked to stop? (Asked once: the note is taken away.)
pub fn stop_asked(id: u64) -> bool {
    fs::remove_file(dir().join(format!("{id}.stop"))).is_ok()
}

/// This program's own jobs that were asked to stop, by their number here.
pub fn stops_for_me() -> Vec<u64> {
    let all = fs::read_dir(dir()).into_iter().flatten().flatten();
    let ids = all.filter_map(|e| e.file_name().to_str()?.strip_suffix(".stop")?.parse::<u64>().ok());
    ids.filter(|id| own(*id).is_some() && stop_asked(*id)).filter_map(own).collect()
}

/// One job a command in the terminal does, told to the others.
#[derive(Clone)]
pub struct Told(Arc<Mutex<Inner>>);

struct Inner {
    work: Work,
    speed: Speed,
    last: Option<Instant>,
    cancel: Cancel,
}

/// What this program told so far: one command can do several things after each other.
static TOLD: Mutex<Vec<Work>> = Mutex::new(vec![]);

impl Told {
    pub fn start(title: &str, what: &str, game: Option<String>) -> Told {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let work = Work { id: id_of(n), by: "terminal".into(), title: title.into(), what: what.into(), game, at: now(), ..Default::default() };
        let t = Told(Arc::new(Mutex::new(Inner { work, speed: Speed::default(), last: None, cancel: Cancel::default() })));
        t.change(true, |_| {});
        t
    }

    fn change(&self, at_once: bool, f: impl FnOnce(&mut Inner)) {
        let mut i = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut i);
        if !at_once && i.last.is_some_and(|l| l.elapsed() < EVERY) {
            return;
        }
        i.last = Some(Instant::now());
        i.work.at = now();
        if !i.work.done && stop_asked(i.work.id) {
            i.cancel.cancel();
            i.work.status = "stopping".into();
        }
        let mut all = TOLD.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|w| w.id != i.work.id && now().saturating_sub(w.at) < SHOWN);
        all.push(i.work.clone());
        publish(&all);
    }

    /// Its number on the whole PC.
    pub fn id(&self) -> u64 {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).work.id
    }

    /// Stops when the window's (or another terminal's) Stop is pressed.
    pub fn cancel(&self) -> Cancel {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).cancel.clone()
    }

    pub fn status(&self, s: &str) {
        // (the steps are few, and each one is worth saying)
        self.change(true, |i| i.work.status = s.into());
    }

    /// How far it is. Returns the speed, for the line in the terminal.
    pub fn progress(&self, p: &Progress) -> Option<u64> {
        let mut speed = None;
        self.change(p.total_bytes > 0 && p.done_bytes == p.total_bytes, |i| {
            speed = i.speed.follow(p);
            let w = &mut i.work;
            w.done_bytes = p.done_bytes;
            w.total_bytes = p.total_bytes;
            w.fraction = Some(p.fraction());
            w.speed = speed;
            w.time_left = transfer::time_left(p, speed);
            if !p.current.is_empty() {
                w.status = p.current.clone();
            }
        });
        speed
    }

    pub fn finish(&self, how: Result<&str, &str>) {
        self.change(true, |i| {
            if i.work.done {
                return;
            }
            i.work.done = true;
            match how {
                Ok(m) => i.work.result = Some(m.trim().into()),
                Err(_) if i.cancel.is_cancelled() => i.work.error = Some("stopped".into()),
                Err(e) => i.work.error = Some(e.into()),
            }
        });
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_terminals_upload_is_seen_and_stopped_from_elsewhere() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path());
        let told = Told::start("Adding Pikmin 4", "add", None);
        let speed = told.progress(&Progress { done_bytes: 13, total_bytes: 16, ..Default::default() });
        assert_eq!(speed, None, "too early to say");
        told.status("sending the files to the server");
        let mine = dir().join(format!("{}.json", std::process::id()));
        let seen: Vec<Work> = serde_json::from_slice(&fs::read(&mine).unwrap()).unwrap();
        assert_eq!((seen[0].done_bytes, seen[0].total_bytes, seen[0].title.as_str()), (13, 16, "Adding Pikmin 4"));
        assert!(others().is_empty(), "its own isn't one of the others");

        // another program's, still there (this test's parent), and one that's gone
        let parent = std::os::unix::process::parent_id();
        let w = |id: u64, done: bool, at: u64| Work { id, done, at, title: "x".into(), ..Default::default() };
        fs::write(dir().join(format!("{parent}.json")), serde_json::to_vec(&[w(7, false, 0), w(8, true, now()), w(9, true, now() - 3600)]).unwrap()).unwrap();
        let gone = dir().join("4194399.json");
        fs::write(&gone, serde_json::to_vec(&[w(10, false, now())]).unwrap()).unwrap();
        assert_eq!(others().iter().map(|w| w.id).collect::<Vec<_>>(), [7, 8], "running, and finished just now");
        assert!(!gone.exists(), "what a gone program left is cleared away");

        // Stop from the window
        assert!(!told.cancel().is_cancelled());
        stop(told.id());
        told.status("sending");
        assert!(told.cancel().is_cancelled());
        assert!(stops_for_me().is_empty(), "asked once");
        told.finish(Err("cancelled"));
        let seen: Vec<Work> = serde_json::from_slice(&fs::read(&mine).unwrap()).unwrap();
        assert!(seen[0].done && seen[0].error.as_deref() == Some("stopped"));
        // the next thing the same command does is another job; the first one's end is still seen
        let next = Told::start("Adding Yoshi", "add", None);
        let seen: Vec<Work> = serde_json::from_slice(&fs::read(&mine).unwrap()).unwrap();
        assert_eq!(seen.iter().map(|w| (w.title.as_str(), w.done)).collect::<Vec<_>>(), [("Adding Pikmin 4", true), ("Adding Yoshi", false)]);
        assert_ne!(next.id(), told.id());
        publish(&[]);
        assert!(!mine.exists());
        std::env::remove_var("XDG_DATA_HOME");
    }

    #[test]
    fn numbers_are_one_on_the_whole_pc() {
        assert_eq!(own(id_of(5)), Some(5));
        assert_eq!(own(5), None);
        assert!(id_of(0xf_ffff) < 1 << 53, "the window counts exactly up to there");
        assert!(((1u64 << 50) | ((u32::MAX as u64) << 20)) < 1 << 53);
    }
}
