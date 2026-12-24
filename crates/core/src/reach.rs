//! Is the shelf there? Asked rarely and remembered, so nothing waits each time on the network
//! or on a NAS mount that hangs (a mounted NAS that is off makes every look at its folder wait
//! about 10 seconds, and the app wants to know in many places).
//!
//! - While the shelf is there, it's asked again after a minute. While it's away, after 30
//!   seconds, then less and less often: 1, 2, 4, then every 5 minutes.
//! - Asking again happens in the background: whoever wants to know gets the remembered answer
//!   at once. Only with nothing remembered does one wait, and not for long (no answer in time
//!   counts as away, until the answer comes).
//! - The answers are kept in `reach.json` in Steam-Fan's folder, so a new steam-fan (Play from
//!   Steam starts one each time) uses what the window found out instead of asking again.
//! - `recheck` asks now: Update library, and "Check now" next to "Shelf offline".
//!
//! Changes made while the shelf is away are kept on this PC (`pending`) and sent once it's back.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static ON: AtomicBool = AtomicBool::new(false);
static MEM: Mutex<Option<Mem>> = Mutex::new(None);
/// Rung when an answer comes in.
static ANSWER: Condvar = Condvar::new();

/// Remember the answers (PCs). Steam-Fan-Server's shelf is its own disk: it looks each time.
pub fn enable() {
    ON.store(true, Ordering::Relaxed);
}

fn on() -> bool {
    #[cfg(test)]
    return TEST_ON.with(|c| c.get());
    #[cfg(not(test))]
    ON.load(Ordering::Relaxed)
}

// tests turn it on for their own thread only
#[cfg(test)]
thread_local! {
    static TEST_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Seen {
    /// What answered (a server's address; "" for a folder). None: nothing did.
    found: Option<String>,
    /// When it was asked, in seconds since 1970.
    at: u64,
    /// How many times in a row nothing answered.
    #[serde(default)]
    misses: u32,
}

impl Seen {
    /// Seconds until it's asked again.
    fn rest(&self) -> u64 {
        if self.found.is_some() {
            60
        } else {
            (30u64 << self.misses.saturating_sub(1).min(4)).min(300)
        }
    }
    fn due(&self) -> bool {
        now().saturating_sub(self.at) >= self.rest()
    }
}

#[derive(Default)]
struct Mem {
    seen: HashMap<String, Seen>,
    /// being asked right now
    asking: HashSet<String>,
    /// answered a moment ago but failed since: asked at the next look
    doubted: HashSet<String>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn file() -> PathBuf {
    crate::config::data_dir().join("reach.json")
}

fn read_file() -> HashMap<String, Seen> {
    std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Keep the answers for the next steam-fan, with the newer of each from the file (another
/// steam-fan may have asked meanwhile). Answers older than a day are dropped.
fn write_file(m: &Mem) {
    let mut all = read_file();
    for (k, s) in &m.seen {
        if all.get(k).map_or(true, |f| f.at <= s.at) {
            all.insert(k.clone(), s.clone());
        }
    }
    let t = now();
    all.retain(|_, s| t.saturating_sub(s.at) < 86_400);
    let p = file();
    let Some(dir) = p.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    let tmp = p.with_extension("json.new");
    if let Ok(text) = serde_json::to_string_pretty(&all) {
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, p);
        }
    }
}

fn lock() -> MutexGuard<'static, Option<Mem>> {
    MEM.lock().unwrap_or_else(|e| e.into_inner())
}

/// What's remembered, read from the file the first time.
fn mem<'a>(g: &'a mut MutexGuard<'static, Option<Mem>>) -> &'a mut Mem {
    g.get_or_insert_with(|| Mem { seen: read_file(), ..Default::default() })
}

/// Ask in the background (once at a time per question).
fn start<F>(m: &mut Mem, key: &str, probe: F)
where
    F: FnOnce() -> Option<String> + Send + 'static,
{
    if !m.asking.insert(key.to_string()) {
        return;
    }
    let key = key.to_string();
    std::thread::spawn(move || {
        let found = probe();
        let mut g = lock();
        let m = mem(&mut g);
        let misses = if found.is_some() { 0 } else { m.seen.get(&key).map_or(0, |s| s.misses) + 1 };
        m.seen.insert(key.clone(), Seen { found, at: now(), misses });
        m.asking.remove(&key);
        m.doubted.remove(&key);
        write_file(m);
        ANSWER.notify_all();
    });
}

/// The remembered answer to `key` (what answered, None: nothing did). When it's time to ask
/// again, `probe` runs in the background and this answer stands until it's done. With nothing
/// remembered, it's asked now and waited for up to `wait`.
pub(crate) fn ask<F>(key: &str, wait: Duration, probe: F) -> Option<String>
where
    F: FnOnce() -> Option<String> + Send + 'static,
{
    if !on() {
        return probe();
    }
    let mut g = lock();
    let m = mem(&mut g);
    let doubted = m.doubted.contains(key);
    if !m.asking.contains(key) && (doubted || m.seen.get(key).map_or(true, Seen::due)) {
        // another steam-fan may have asked meanwhile (the window, for Play from Steam)
        let newer = (!doubted).then(|| read_file().remove(key)).flatten().filter(|f| !f.due() && m.seen.get(key).map_or(true, |s| s.at < f.at));
        match newer {
            Some(f) => {
                m.seen.insert(key.to_string(), f);
            }
            None => start(m, key, probe),
        }
    }
    if let Some(s) = m.seen.get(key) {
        return s.found.clone();
    }
    let until = Instant::now() + wait;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        g = ANSWER.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        if let Some(s) = mem(&mut g).seen.get(key) {
            return s.found.clone();
        }
    }
    // no answer in time (a mount that hangs): away for now; the answer replaces this when it
    // comes. Kept in the file too: a steam-fan that's done before the answer comes (Play from
    // Steam) would otherwise leave the next one waiting again.
    let m = mem(&mut g);
    m.seen.insert(key.to_string(), Seen { found: None, at: now(), misses: 0 });
    write_file(m);
    None
}

/// Ask now instead of at the next time, and wait up to `wait` for the answer (else what was
/// remembered stands, and the answer replaces it when it comes).
pub(crate) fn recheck<F>(key: &str, wait: Duration, probe: F) -> Option<String>
where
    F: FnOnce() -> Option<String> + Send + 'static,
{
    if !on() {
        return probe();
    }
    let mut g = lock();
    start(mem(&mut g), key, probe);
    let until = Instant::now() + wait;
    while mem(&mut g).asking.contains(key) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        g = ANSWER.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
    }
    mem(&mut g).seen.get(key).and_then(|s| s.found.clone())
}

/// Something that answered a moment ago failed (the server went away): ask again at the next
/// look, in the background. The answers whose key starts with `prefix`.
pub(crate) fn doubt(prefix: &str) {
    let mut g = lock();
    let Some(m) = g.as_mut() else { return };
    let keys: Vec<String> = m.seen.iter().filter(|(k, s)| k.starts_with(prefix) && s.found.is_some()).map(|(k, _)| k.clone()).collect();
    m.doubted.extend(keys);
}

/// Forget the answers whose key starts with `prefix` (the settings changed).
pub(crate) fn forget(prefix: &str) {
    let mut g = lock();
    if let Some(m) = g.as_mut() {
        m.seen.retain(|k, _| !k.starts_with(prefix));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    #[test]
    fn away_is_asked_less_and_less_often() {
        let s = |found: Option<&str>, misses| Seen { found: found.map(String::from), at: 0, misses };
        assert_eq!(s(Some(""), 0).rest(), 60);
        let rests: Vec<u64> = (0..8).map(|m| s(None, m).rest()).collect();
        assert_eq!(rests, vec![30, 30, 60, 120, 240, 300, 300, 300]);
    }

    #[test]
    fn asked_once_then_remembered() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path());
        TEST_ON.with(|c| c.set(true));
        *lock() = None;
        let asked = Arc::new(AtomicUsize::new(0));
        let probe = |answer: Option<&'static str>| {
            let asked = asked.clone();
            move || {
                asked.fetch_add(1, Ordering::SeqCst);
                answer.map(String::from)
            }
        };
        // nothing remembered: asked now, waited for
        assert_eq!(ask("folder:/x", Duration::from_secs(5), probe(None)), None);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // remembered: not asked again, whatever the probe would say
        for _ in 0..20 {
            assert_eq!(ask("folder:/x", Duration::from_secs(5), probe(Some(""))), None);
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1, "away a moment ago: not asked again yet");
        // a new steam-fan reads it from the file instead of asking
        *lock() = None;
        assert_eq!(ask("folder:/x", Duration::from_secs(5), probe(Some(""))), None);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // Check now: asked, and the answer is what counts from then on
        assert_eq!(recheck("folder:/x", Duration::from_secs(5), probe(Some(""))), Some(String::new()));
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        assert_eq!(ask("folder:/x", Duration::from_secs(5), probe(None)), Some(String::new()));
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        // what answered failed since: asked again at the next look (not taken back from the file)
        doubt("folder:");
        assert_eq!(ask("folder:/x", Duration::from_secs(5), probe(None)), Some(String::new()), "the answer stands until the new one comes");
        let t0 = Instant::now();
        while lock().as_ref().unwrap().asking.contains("folder:/x") && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        assert_eq!(ask("folder:/x", Duration::from_secs(5), probe(Some(""))), None, "away now");
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        // a probe that hangs: the first look gives up quickly and says away
        let slow = || {
            std::thread::sleep(Duration::from_millis(600));
            Some(String::new())
        };
        let t0 = Instant::now();
        assert_eq!(ask("folder:/hangs", Duration::from_millis(100), slow), None);
        assert!(t0.elapsed() < Duration::from_millis(500));
        assert_eq!(ask("folder:/hangs", Duration::from_millis(100), || None), None, "remembered as away, not asked again");
        std::thread::sleep(Duration::from_millis(800));
        assert_eq!(ask("folder:/hangs", Duration::from_millis(100), || None), Some(String::new()), "its answer came in after all");
        TEST_ON.with(|c| c.set(false));
        *lock() = None;
        std::env::remove_var("XDG_DATA_HOME");
    }
}
