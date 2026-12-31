//! A game's files from the server: several at a time, and several games side by side.
//!
//! Most files of a game are small. One after another, the time goes to asking for the next one
//! (Wi-Fi above all), so several come at once.
//!
//! When more games download, the one that started first goes first: it gets most of the
//! connections, and the others hold back while it has a big file on the way, which fills the
//! line by itself. What it leaves over, they use. When it's done, the next one goes first.

use crate::remote::FileEntry;
use crate::transfer::{Cancel, Progress};
use anyhow::{bail, Result};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Files at once of the game that goes first.
pub const FIRST: usize = 6;
/// Files at once of each game after it.
const AFTER: usize = 1;
/// A file of this size fills the line by itself.
const BIG: u64 = 8 * 1024 * 1024;
/// How long a game that holds back waits after each piece (256 KB at most): it goes on slowly,
/// so its connection stays open.
const HOLD: Duration = Duration::from_millis(250);

/// The games downloading now, the one that goes first in front.
pub struct Road {
    games: Mutex<Vec<OnRoad>>,
    changed: Condvar,
}

struct OnRoad {
    id: usize,
    name: String,
    /// Small things games need (emulators, updates) go before games.
    ahead: bool,
    /// Big files on the way.
    big: usize,
}

/// This program's downloads.
static ROAD: Road = Road::new();

/// A game's place on the road: given up when dropped.
struct Place<'r> {
    road: &'r Road,
    id: usize,
}

/// A big file on the way, until dropped.
struct BigFile<'p>(&'p Place<'p>);

impl Road {
    pub const fn new() -> Road {
        Road { games: Mutex::new(vec![]), changed: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<OnRoad>> {
        self.games.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn enter(&self, name: &str, ahead: bool) -> Place<'_> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut games = self.lock();
        // behind everything that was there, but before games when it goes ahead of them
        let at = if ahead { games.iter().position(|g| !g.ahead).unwrap_or(games.len()) } else { games.len() };
        games.insert(at, OnRoad { id, name: name.to_string(), ahead, big: 0 });
        Place { road: self, id }
    }
}

impl Default for Road {
    fn default() -> Self {
        Road::new()
    }
}

impl Place<'_> {
    /// How many files it may have on the way now.
    fn share(&self) -> usize {
        if self.road.lock().first().is_some_and(|g| g.id == self.id) { FIRST } else { AFTER }
    }

    /// The game that goes first, when it isn't this one.
    fn behind(&self) -> Option<String> {
        self.road.lock().first().filter(|g| g.id != self.id).map(|g| g.name.clone())
    }

    /// A game before it has a big file on the way.
    fn holds_back(&self) -> bool {
        self.road.lock().iter().take_while(|g| g.id != self.id).any(|g| g.big > 0)
    }

    fn big(&self) -> BigFile<'_> {
        self.count(1);
        BigFile(self)
    }

    fn count(&self, n: isize) {
        if let Some(g) = self.road.lock().iter_mut().find(|g| g.id == self.id) {
            g.big = g.big.saturating_add_signed(n);
        }
        self.road.changed.notify_all();
    }

    /// Until something changes on the road, or a moment.
    fn wait(&self, at_most: Duration) {
        let games = self.road.lock();
        let _ = self.road.changed.wait_timeout(games, at_most);
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.road.lock().retain(|g| g.id != self.id);
        self.road.changed.notify_all();
    }
}

impl Drop for BigFile<'_> {
    fn drop(&mut self) {
        self.0.count(-1);
    }
}

enum Msg {
    /// Bytes that came (less than 0: they have to come again).
    Bytes(i64),
    Done(String),
    Failed(anyhow::Error),
}

/// Gets one file: told to stop by the `Cancel`, says how many bytes came.
pub type Get<'a> = &'a (dyn Fn(&FileEntry, &Cancel, &mut dyn FnMut(i64)) -> Result<()> + Sync);

/// Get `files` of `name`. The first one that fails stops the rest; what came stays for the next try.
/// `ahead`: something small that games need, which goes before them.
pub fn fetch(name: &str, ahead: bool, files: &[&FileEntry], get: Get, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    fetch_on(&ROAD, name, ahead, files, get, cancel, cb)
}

fn fetch_on(road: &Road, name: &str, ahead: bool, files: &[&FileEntry], get: Get, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<()> {
    let place = road.enter(name, ahead);
    let next = AtomicUsize::new(0);
    // Stop pressed, or one failed
    let stop = Cancel::default();
    let (tx, rx) = std::sync::mpsc::channel::<Msg>();
    let mut p = Progress { total_bytes: files.iter().map(|f| f.size).sum(), total_files: files.len() as u64, ..Default::default() };
    let mut failed = None;
    std::thread::scope(|sc| {
        for n in 0..FIRST.min(files.len()) {
            let tx = tx.clone();
            let (place, next, stop) = (&place, &next, &stop);
            sc.spawn(move || loop {
                if stop.is_cancelled() || next.load(Ordering::Relaxed) >= files.len() {
                    return;
                }
                if n >= place.share() {
                    place.wait(HOLD);
                    continue;
                }
                let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)) else { return };
                let _big = (f.size >= BIG).then(|| place.big());
                let mut on = |bytes: i64| {
                    let _ = tx.send(Msg::Bytes(bytes));
                    let since = std::time::Instant::now();
                    while place.holds_back() && !stop.is_cancelled() && since.elapsed() < HOLD {
                        place.wait(HOLD.saturating_sub(since.elapsed()));
                    }
                };
                match get(f, stop, &mut on) {
                    Ok(()) => {
                        let _ = tx.send(Msg::Done(f.path.clone()));
                    }
                    Err(e) => {
                        // what went wrong is told first, then the others stop: here already, or
                        // one more file would be begun
                        let _ = tx.send(Msg::Failed(e));
                        stop.cancel();
                        return;
                    }
                }
            });
        }
        drop(tx);
        loop {
            if cancel.is_cancelled() {
                stop.cancel();
            }
            match place.behind() {
                Some(first) => cb(&Progress { current: format!("slower while {first} goes first"), ..p.clone() }),
                None => cb(&p),
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Msg::Bytes(n)) => {
                    p.done_bytes = p.done_bytes.saturating_add_signed(n);
                    // (more than comes at a time: the part of it that's here from the last try)
                    if n > crate::remote::PIECE as i64 {
                        p.skipped += n as u64;
                    }
                }
                Ok(Msg::Done(path)) => {
                    p.done_files += 1;
                    p.current = path;
                }
                Ok(Msg::Failed(e)) => {
                    stop.cancel();
                    failed.get_or_insert(e);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    if cancel.is_cancelled() {
        bail!("stopped");
    }
    failed.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::time::Instant;

    fn files(n: usize, size: u64) -> Vec<FileEntry> {
        (0..n).map(|i| FileEntry { path: format!("f{i}"), size, mtime: 1, sha256: None }).collect()
    }

    fn until(what: &str, ok: impl Fn() -> bool) {
        let t = Instant::now();
        while !ok() {
            assert!(t.elapsed() < Duration::from_secs(20), "never: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A download whose files come when the test lets them.
    #[derive(Default)]
    struct Game {
        now: AtomicUsize,
        came: AtomicUsize,
        open: AtomicBool,
    }

    impl Game {
        fn start(self: &Arc<Self>, road: &'static Road, name: &'static str, ahead: bool, n: usize, size: u64) -> std::thread::JoinHandle<(Progress, Vec<String>)> {
            let me = self.clone();
            std::thread::spawn(move || {
                let all = files(n, size);
                let (mut last, mut said) = (Progress::default(), vec![]);
                let get = |f: &FileEntry, stop: &Cancel, on: &mut dyn FnMut(i64)| {
                    me.now.fetch_add(1, Ordering::SeqCst);
                    until("a file may come", || me.open.load(Ordering::SeqCst) || stop.is_cancelled());
                    on(f.size as i64);
                    me.now.fetch_sub(1, Ordering::SeqCst);
                    me.came.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                };
                fetch_on(road, name, ahead, &all.iter().collect::<Vec<_>>(), &get, &Cancel::default(), &mut |p| {
                    last = p.clone();
                    if said.last() != Some(&p.current) {
                        said.push(p.current.clone());
                    }
                })
                .unwrap();
                (last, said)
            })
        }
        fn now(&self) -> usize {
            self.now.load(Ordering::SeqCst)
        }
    }

    fn road() -> &'static Road {
        Box::leak(Box::default())
    }

    #[test]
    fn the_first_game_gets_most_and_the_next_takes_over() {
        let road = road();
        let (a, b, c) = (Arc::new(Game::default()), Arc::new(Game::default()), Arc::new(Game::default()));
        let first = a.start(road, "A", false, 40, 10);
        until("A has its files on the way", || a.now() == FIRST);
        let second = b.start(road, "B", false, 40, 10);
        until("B gets one file along with it", || b.now() == AFTER);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!((a.now(), b.now()), (FIRST, AFTER), "B has no more than that while A downloads");
        // something a game needs goes before both
        let third = c.start(road, "C", true, 40, 10);
        until("C goes first", || c.now() == FIRST);
        c.open.store(true, Ordering::SeqCst);
        third.join().unwrap();
        a.open.store(true, Ordering::SeqCst);
        let (p, _) = first.join().unwrap();
        assert_eq!((p.done_files, p.done_bytes, p.total_bytes), (40, 400, 400));
        until("B goes first now", || b.now() == FIRST);
        b.open.store(true, Ordering::SeqCst);
        let (p, said) = second.join().unwrap();
        assert_eq!((p.done_files, p.done_bytes), (40, 400));
        assert!(said.contains(&"slower while A goes first".to_string()), "{said:?}");
        assert!(p.current.starts_with('f'), "it says the file once it goes first: {}", p.current);
        assert!(road.lock().is_empty());
    }

    #[test]
    fn the_others_hold_back_for_a_big_file() {
        let road = road();
        let (first, second) = (road.enter("A", false), road.enter("B", false));
        assert!(!first.holds_back() && !second.holds_back(), "small files leave room");
        let file = first.big();
        assert!(second.holds_back() && !first.holds_back());
        let own = second.big();
        assert!(!first.holds_back(), "the first never waits for one after it");
        drop(file);
        assert!(!second.holds_back(), "over with the file");
        drop(own);
        let file = first.big();
        drop(file);
        drop(first);
        assert_eq!((second.share(), second.behind()), (FIRST, None), "it goes first now");
    }

    #[test]
    fn what_came_the_last_time_isnt_speed() {
        let all = files(2, 1_000_000);
        let get = |f: &FileEntry, _: &Cancel, on: &mut dyn FnMut(i64)| {
            if f.path == "f0" {
                on(900_000); // here from the last try
                on(100_000);
            } else {
                (0..10).for_each(|_| on(100_000));
            }
            Ok(())
        };
        let mut last = Progress::default();
        fetch_on(road(), "A", false, &all.iter().collect::<Vec<_>>(), &get, &Cancel::default(), &mut |p| last = p.clone()).unwrap();
        assert_eq!((last.done_bytes, last.skipped), (2_000_000, 900_000));
    }

    #[test]
    fn one_that_fails_stops_the_rest() {
        let all = files(200, 10);
        let all: Vec<&FileEntry> = all.iter().collect();
        let asked = AtomicUsize::new(0);
        let get = |f: &FileEntry, stop: &Cancel, _: &mut dyn FnMut(i64)| {
            asked.fetch_add(1, Ordering::SeqCst);
            if f.path == "f3" {
                bail!("the disk is full");
            }
            until("told to stop", || stop.is_cancelled());
            bail!("stopped")
        };
        let e = fetch_on(road(), "A", false, &all, &get, &Cancel::default(), &mut |_| {}).unwrap_err();
        assert_eq!(e.to_string(), "the disk is full", "what went wrong, not that the others stopped");
        assert!(asked.load(Ordering::SeqCst) <= FIRST);
        // Stop
        let (cancel, t) = (Cancel::default(), Instant::now());
        cancel.cancel();
        let wait = |_: &FileEntry, stop: &Cancel, _: &mut dyn FnMut(i64)| {
            until("told to stop", || stop.is_cancelled());
            bail!("cut off")
        };
        assert_eq!(fetch_on(road(), "A", false, &all, &wait, &cancel, &mut |_| {}).unwrap_err().to_string(), "stopped");
        assert!(t.elapsed() < Duration::from_secs(10));
        // nothing to get
        fetch_on(road(), "A", false, &[], &wait, &Cancel::default(), &mut |_| {}).unwrap();
    }
}
