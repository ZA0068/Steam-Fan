//! Heavy work (adding games, downloads, copies, checks) waits its turn: a few run at once,
//! the rest start by themselves, first come first served. Light work doesn't wait.

use crate::transfer::Cancel;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// How many run at once: a few games added and a download side by side, without the disks
/// (a NAS's above all) going back and forth between too many.
pub const AT_ONCE: usize = 3;

pub struct Line {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    limit: usize,
    running: usize,
    waiting: VecDeque<u64>,
}

/// A place among the work running now: given back when dropped.
pub struct Turn(Arc<Line>);

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.lock().running -= 1;
        self.0.changed.notify_all();
    }
}

/// What a waiting job says.
pub fn waiting_text(ahead: usize) -> String {
    match ahead {
        0 => "waiting: it's next".into(),
        n => format!("waiting: {n} ahead of it"),
    }
}

impl Line {
    pub fn new(limit: usize) -> Arc<Line> {
        Arc::new(Line { state: Mutex::new(State { limit: limit.max(1), running: 0, waiting: VecDeque::new() }), changed: Condvar::new() })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wait for a turn. `ahead` hears how many wait before this one, each time that changes.
    /// None: stopped while waiting (it never started).
    pub fn wait(self: &Arc<Self>, id: u64, cancel: &Cancel, mut ahead: impl FnMut(usize)) -> Option<Turn> {
        let mut s = self.lock();
        s.waiting.push_back(id);
        let mut told = None;
        loop {
            let pos = s.waiting.iter().position(|w| *w == id).unwrap_or(0);
            if pos == 0 && s.running < s.limit {
                s.waiting.pop_front();
                s.running += 1;
                drop(s);
                // the next one may have a place too
                self.changed.notify_all();
                return Some(Turn(self.clone()));
            }
            if cancel.is_cancelled() {
                s.waiting.retain(|w| *w != id);
                drop(s);
                self.changed.notify_all();
                return None;
            }
            if told != Some(pos) {
                told = Some(pos);
                drop(s);
                ahead(pos);
                s = self.lock();
                continue;
            }
            // woken when a place frees up; now and then anyway, to see a Stop
            s = self.changed.wait_timeout(s, Duration::from_millis(250)).map(|r| r.0).unwrap_or_else(|e| e.into_inner().0);
        }
    }

    /// How many run and how many wait.
    pub fn counts(&self) -> (usize, usize) {
        let s = self.lock();
        (s.running, s.waiting.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_at_once_in_the_order_they_came() {
        // not by time: a busy computer (all tests at once) starts threads late
        let until = |ok: &dyn Fn() -> bool| {
            let t = std::time::Instant::now();
            while !ok() && t.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let line = Line::new(3);
        let order = Arc::new(Mutex::new(vec![]));
        let (mut threads, mut ends) = (vec![], vec![]);
        for id in 1..=8u64 {
            let (line2, order) = (line.clone(), order.clone());
            let (end, ended) = std::sync::mpsc::channel::<()>();
            ends.push(end);
            threads.push(std::thread::spawn(move || {
                let _t = line2.wait(id, &Cancel::default(), |_| {}).unwrap();
                order.lock().unwrap().push(id);
                let _ = ended.recv();
            }));
            // they arrive one after another
            until(&|| line.counts().0 + line.counts().1 == id as usize);
        }
        assert_eq!(line.counts(), (3, 5), "never more than 3 at once, and 3 when there's work");
        until(&|| order.lock().unwrap().len() == 3);
        let mut first = order.lock().unwrap().clone();
        first.sort();
        assert_eq!(first, [1, 2, 3]);
        // whenever one ends, the next in line has its turn
        for (n, end) in ends.iter().enumerate() {
            end.send(()).unwrap();
            let next = n + 4;
            if next <= 8 {
                until(&|| order.lock().unwrap().len() == next);
                assert_eq!(order.lock().unwrap().last(), Some(&(next as u64)), "first come, first served");
                assert_eq!(line.counts(), (3, 8 - next));
            }
        }
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(line.counts(), (0, 0));
    }

    #[test]
    fn a_stopped_job_leaves_the_line() {
        let line = Line::new(1);
        let first = line.wait(1, &Cancel::default(), |_| {}).unwrap();
        // job 2 waits behind job 1 and is stopped; job 3 behind it
        let stop = Cancel::default();
        let (l2, s2) = (line.clone(), stop.clone());
        let said = Arc::new(Mutex::new(vec![]));
        let said2 = said.clone();
        let two = std::thread::spawn(move || l2.wait(2, &s2, |a| said2.lock().unwrap().push(a)).is_none());
        // not by time: a busy computer (all tests at once) starts threads late
        let until = |want: (usize, usize)| {
            let t = std::time::Instant::now();
            while line.counts() != want && t.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until((1, 1));
        let l3 = line.clone();
        let heard = Arc::new(Mutex::new(vec![]));
        let heard3 = heard.clone();
        let three = std::thread::spawn(move || l3.wait(3, &Cancel::default(), |a| heard3.lock().unwrap().push(a)).is_some());
        until((1, 2));
        stop.cancel();
        assert!(two.join().unwrap(), "stopped while waiting: no turn");
        assert_eq!(*said.lock().unwrap(), vec![0], "it was next");
        assert_eq!(line.counts(), (1, 1), "job 3 still waits for job 1");
        // (it hears that before job 1 ends: else it would start without having been next)
        let t = std::time::Instant::now();
        while heard.lock().unwrap().len() < 2 && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(first);
        assert!(three.join().unwrap());
        assert_eq!(*heard.lock().unwrap(), vec![1, 0], "1 ahead, then next");
        assert_eq!(line.counts(), (0, 0), "its turn was given back when it finished");
    }
}
