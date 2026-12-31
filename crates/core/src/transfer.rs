//! Copying between shelf and box.
//!
//! Files that are already there with the same size and date are skipped, so an
//! interrupted copy continues where it stopped. Each file is written under a
//! temporary name and renamed when complete, so a half-copied file never looks
//! finished.

use anyhow::{Context, Result};
use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub done_bytes: u64,
    /// Of `done_bytes`: what was there already, so nothing moved for it.
    pub skipped: u64,
    pub total_bytes: u64,
    pub done_files: u64,
    pub total_files: u64,
    pub current: String,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            if self.total_files == 0 { 1.0 } else { self.done_files as f32 / self.total_files as f32 }
        } else {
            self.done_bytes as f32 / self.total_bytes as f32
        }
    }
}

/// How fast something goes, from what moved in the last few seconds: it follows the network, and
/// doesn't jump with every file.
#[derive(Debug, Clone, Default)]
pub struct Speed(VecDeque<(Instant, u64)>);

const LOOK_BACK: Duration = Duration::from_secs(8);

impl Speed {
    /// Bytes a second. None: too early to say, or there are no bytes to count.
    pub fn follow(&mut self, p: &Progress) -> Option<u64> {
        self.at(p, Instant::now())
    }

    fn at(&mut self, p: &Progress, now: Instant) -> Option<u64> {
        let moved = p.done_bytes.saturating_sub(p.skipped);
        // less than before: the next step began, or a damaged file comes again
        while self.0.back().is_some_and(|s| s.1 > moved) {
            self.0.pop_back();
        }
        if self.0.back().is_none_or(|s| now.duration_since(s.0) >= Duration::from_millis(250)) {
            self.0.push_back((now, moved));
        }
        while self.0.get(1).is_some_and(|s| now.duration_since(s.0) >= LOOK_BACK) {
            self.0.pop_front();
        }
        let (since, was) = *self.0.front()?;
        let took = now.duration_since(since);
        (p.done_bytes < p.total_bytes && took >= Duration::from_secs(1)).then(|| ((moved - was) as f64 / took.as_secs_f64()) as u64)
    }
}

/// Seconds until it's done, at this speed.
pub fn time_left(p: &Progress, speed: Option<u64>) -> Option<u64> {
    let left = p.total_bytes.saturating_sub(p.done_bytes);
    speed.filter(|s| *s > 0 && left > 0).map(|s| left.div_ceil(s))
}

/// `4.8 MB/s · 3.8 GB left · about 14 min`, as far as it's known.
pub fn pace(p: &Progress, speed: Option<u64>) -> String {
    let left = p.total_bytes.saturating_sub(p.done_bytes);
    let mut parts = vec![];
    if let Some(s) = speed.filter(|s| *s > 0) {
        parts.push(per_second(s));
    }
    if left > 0 {
        parts.push(format!("{} left", human(left)));
    }
    if let Some(t) = time_left(p, speed) {
        parts.push(time_text(t));
    }
    parts.join(" · ")
}

/// `4.8 MB/s`: finer than `human`, small differences matter here.
pub fn per_second(speed: u64) -> String {
    match speed {
        1_000_000..100_000_000 => format!("{:.1} MB/s", speed as f64 / 1e6),
        _ => format!("{}/s", human(speed)),
    }
}

pub fn time_text(secs: u64) -> String {
    match secs.div_ceil(60) {
        0 | 1 => "under a minute".into(),
        m if m < 60 => format!("about {m} min"),
        m if m % 60 == 0 => format!("about {} h", m / 60),
        m => format!("about {} h {} min", m / 60, m % 60),
    }
}

/// Lets another thread stop a copy.
#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);
impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed)
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Which files to leave out, by name, anywhere in the tree.
pub type Filter<'a> = &'a dyn Fn(&Path) -> bool;

fn skip_name(name: &str) -> bool {
    matches!(name, "@eaDir" | "#recycle" | "#snapshot" | "__MACOSX" | ".DS_Store" | "Thumbs.db")
}

struct Item {
    rel: PathBuf,
    len: u64,
    link: Option<PathBuf>,
}

fn list_files(src: &Path, exclude: Filter) -> Result<Vec<Item>> {
    let mut out = vec![];
    if src.is_file() {
        let len = fs::metadata(src)?.len();
        out.push(Item { rel: PathBuf::from(src.file_name().unwrap()), len, link: None });
        return Ok(out);
    }
    for e in walkdir::WalkDir::new(src).into_iter().filter_entry(|e| !skip_name(&e.file_name().to_string_lossy())) {
        let e = e.with_context(|| format!("cannot read {}", src.display()))?;
        let rel = e.path().strip_prefix(src).unwrap().to_path_buf();
        if rel.as_os_str().is_empty() || exclude(&rel) {
            continue;
        }
        let ft = e.file_type();
        if ft.is_symlink() {
            out.push(Item { rel, len: 0, link: Some(fs::read_link(e.path())?) });
        } else if ft.is_file() {
            out.push(Item { rel, len: e.metadata()?.len(), link: None });
        }
    }
    Ok(out)
}

/// Modification time in whole seconds (network shares often keep nothing finer).
pub(crate) fn secs(m: &fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

fn same(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    a.len() == b.len() && secs(a) == secs(b)
}

/// A file's date, in seconds.
pub fn date(p: &Path) -> Option<i64> {
    fs::metadata(p).ok().map(|m| secs(&m) as i64)
}

/// Both there, with the same size and date.
pub fn same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::metadata(a), fs::metadata(b)), (Ok(a), Ok(b)) if a.is_file() && b.is_file() && same(&a, &b))
}

fn copy_file(src: &Path, dst: &Path, p: &mut Progress, cb: &mut dyn FnMut(&Progress), cancel: &Cancel) -> Result<()> {
    let tmp = dst.with_file_name(format!(".{}.steam-fan-part", dst.file_name().unwrap().to_string_lossy()));
    let mut r = fs::File::open(src).with_context(|| format!("cannot open {}", src.display()))?;
    let mut w = fs::File::create(&tmp).with_context(|| format!("cannot write {}", tmp.display()))?;
    let mut buf = vec![0u8; 4 << 20];
    let mut last = std::time::Instant::now();
    loop {
        if cancel.is_cancelled() {
            drop(w);
            let _ = fs::remove_file(&tmp);
            anyhow::bail!("stopped");
        }
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n])?;
        p.done_bytes += n as u64;
        if last.elapsed().as_millis() > 150 {
            cb(p);
            last = std::time::Instant::now();
        }
    }
    let meta = fs::metadata(src)?;
    if let Ok(t) = meta.modified() {
        w.set_times(fs::FileTimes::new().set_modified(t))?;
    }
    w.sync_all()?;
    drop(w);
    fs::set_permissions(&tmp, meta.permissions())?;
    crate::platform::runnable(&tmp);
    fs::rename(&tmp, dst)?;
    Ok(())
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}
#[cfg(not(unix))]
fn link(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("no links here"))
}

/// The file a link in a folder points to, when that's in the folder too: such a link travels as a
/// copy of its file. (Python comes with some: `python3` → `python3.12`.)
pub fn linked_file(root: &Path, at: &Path) -> Option<fs::Metadata> {
    let to = at.canonicalize().ok()?;
    to.starts_with(root.canonicalize().ok()?).then(|| fs::metadata(to).ok())?.filter(|m| m.is_file())
}

/// Copy `src` (a folder, or a single file) into the folder `dst`.
/// Only new or changed files are copied. Nothing in `dst` is deleted.
pub fn copy_tree(src: &Path, dst: &Path, exclude: Filter, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Progress> {
    let items = list_files(src, exclude)?;
    let mut p = Progress {
        total_bytes: items.iter().map(|i| i.len).sum(),
        total_files: items.len() as u64,
        ..Default::default()
    };
    cb(&p);
    let base = if src.is_file() { src.parent().unwrap().to_path_buf() } else { src.to_path_buf() };
    for it in items {
        let s = base.join(&it.rel);
        let d = dst.join(&it.rel);
        p.current = it.rel.to_string_lossy().into_owned();
        fs::create_dir_all(d.parent().unwrap())?;
        if let Some(target) = it.link {
            if fs::read_link(&d).ok().as_ref() != Some(&target) {
                let _ = fs::remove_file(&d);
                // (a network share or Windows may not take links: the file it points to then)
                if link(&target, &d).is_err() && s.is_file() {
                    copy_file(&s, &d, &mut p, cb, cancel)?;
                }
            }
        } else {
            let sm = fs::metadata(&s)?;
            match fs::metadata(&d) {
                Ok(dm) if same(&sm, &dm) => {
                    p.done_bytes += it.len;
                    p.skipped += it.len;
                }
                _ => copy_file(&s, &d, &mut p, cb, cancel)?,
            }
        }
        p.done_files += 1;
        cb(&p);
    }
    Ok(p)
}

/// Copy files from `src` to `dst` when they are new there or newer than the copy there.
/// Used for saves: run it both ways and each side ends up with the latest of every file.
pub fn copy_newer(src: &Path, dst: &Path, exclude: Filter) -> Result<u64> {
    if !src.exists() {
        return Ok(0);
    }
    let mut n = 0;
    let none = Cancel::default();
    for it in list_files(src, exclude)? {
        if it.link.is_some() {
            continue;
        }
        let s = src.join(&it.rel);
        let d = dst.join(&it.rel);
        let sm = fs::metadata(&s)?;
        let newer = match fs::metadata(&d) {
            Ok(dm) => secs(&sm) > secs(&dm),
            Err(_) => true,
        };
        if newer {
            fs::create_dir_all(d.parent().unwrap())?;
            copy_file(&s, &d, &mut Progress::default(), &mut |_| {}, &none)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Files in `local` that differ from the original in `original` (or don't exist there).
/// That is what a game wrote: saves and settings.
pub fn changed_files(local: &Path, original: &Path, exclude: Filter) -> Result<Vec<PathBuf>> {
    let mut out = vec![];
    for it in list_files(local, exclude)? {
        if it.link.is_some() {
            continue;
        }
        let lm = fs::metadata(local.join(&it.rel))?;
        match fs::metadata(original.join(&it.rel)) {
            Ok(om) if same(&lm, &om) => {}
            _ => out.push(it.rel),
        }
    }
    Ok(out)
}

pub(crate) fn copy_one(src: &Path, dst: &Path) -> Result<()> {
    copy_file(src, dst, &mut Progress::default(), &mut |_| {}, &Cancel::default())
}

/// Copy these files of `src` (paths in there).
pub fn copy_listed(src: &Path, dst: &Path, files: &[PathBuf]) -> Result<()> {
    let none = Cancel::default();
    for rel in files {
        let d = dst.join(rel);
        fs::create_dir_all(d.parent().unwrap())?;
        copy_file(&src.join(rel), &d, &mut Progress::default(), &mut |_| {}, &none)?;
    }
    Ok(())
}

pub fn dir_size(p: &Path) -> u64 {
    walkdir::WalkDir::new(p).into_iter().flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}

pub fn human(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} kB", b / 1e3)
    } else {
        format!("{bytes} B")
    }
}

/// Free space where `p` lives.
pub fn free_space(p: &Path) -> Option<u64> {
    let mut q = p.to_path_buf();
    while !q.exists() {
        q = q.parent()?.to_path_buf();
    }
    let out = std::process::Command::new("df").arg("-PB1").arg(&q).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_fast_and_how_long() {
        const MB: u64 = 1_000_000;
        let start = Instant::now();
        let at = |s: f64| start + Duration::from_secs_f64(s);
        let p = |done: u64, skipped: u64| Progress { done_bytes: done, skipped, total_bytes: 1000 * MB, ..Default::default() };
        let mut v = Speed::default();
        assert_eq!(v.at(&p(0, 0), at(0.0)), None);
        assert_eq!(v.at(&p(2 * MB, 0), at(0.5)), None, "too early to say");
        for i in 1..=20 {
            v.at(&p(5 * MB * i, 0), at(i as f64));
        }
        assert_eq!(v.at(&p(100 * MB, 0), at(20.0)), Some(5 * MB));
        // 400 MB that were there already don't make it look fast
        assert_eq!(v.at(&p(505 * MB, 400 * MB), at(21.0)), Some(5 * MB));
        // slower: seen within seconds
        for i in 1..=10 {
            v.at(&p((505 + i) * MB, 400 * MB), at(21.0 + i as f64));
        }
        assert_eq!(v.at(&p(515 * MB, 400 * MB), at(31.0)), Some(MB));
        // nothing comes any more
        for i in 1..=10 {
            v.at(&p(515 * MB, 400 * MB), at(31.0 + i as f64));
        }
        assert_eq!(v.at(&p(515 * MB, 400 * MB), at(41.0)), Some(0));
        // the next step starts at 0 again
        assert_eq!(v.at(&p(0, 0), at(42.0)), None);
        assert_eq!(v.at(&p(20 * MB, 0), at(44.0)), Some(10 * MB));
        // all of it is there; or only files are counted
        assert_eq!(v.at(&p(1000 * MB, 0), at(46.0)), None);
        assert_eq!(v.at(&Progress { total_files: 9, ..Default::default() }, at(47.0)), None);
    }

    #[test]
    fn a_damaged_file_that_comes_again_keeps_the_speed() {
        let start = Instant::now();
        let mut v = Speed::default();
        let mut go = |s: f64, done: u64| v.at(&Progress { done_bytes: done, total_bytes: 10_000, ..Default::default() }, start + Duration::from_secs_f64(s));
        for i in 0..=5 {
            go(i as f64, 100 * i);
        }
        go(5.5, 450);
        assert_eq!(go(7.0, 700), Some(100));
    }

    #[test]
    fn the_pace_in_words() {
        let p = Progress { done_bytes: 13_300_000_000, total_bytes: 17_100_000_000, ..Default::default() };
        assert_eq!(pace(&p, Some(4_800_000)), "4.8 MB/s · 3.8 GB left · about 14 min");
        assert_eq!(pace(&p, None), "3.8 GB left");
        assert_eq!(pace(&p, Some(0)), "3.8 GB left", "nothing moves: no time to tell");
        assert_eq!(pace(&Progress::default(), Some(5)), "5 B/s");
        assert_eq!((per_second(800_000), per_second(112_400_000)), ("800 kB/s".into(), "112 MB/s".into()));
        assert_eq!([30, 61, 3600, 3900, 7210].map(time_text), ["under a minute", "about 2 min", "about 1 h", "about 1 h 5 min", "about 2 h 1 min"]);
    }

    #[test]
    fn files_that_are_there_already_count_as_skipped() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::write(a.join("one"), "12345").unwrap();
        let go = || copy_tree(&a, &b, &|_| false, &Cancel::default(), &mut |_| {}).unwrap();
        let p = go();
        assert_eq!((p.done_bytes, p.skipped), (5, 0));
        fs::write(a.join("two"), "123").unwrap();
        let p = go();
        assert_eq!((p.done_bytes, p.skipped, p.total_bytes), (8, 5, 8));
    }
    #[test]
    fn copy_resume_and_newer() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        fs::create_dir_all(a.join("x/@eaDir")).unwrap();
        fs::write(a.join("x/f.txt"), "hello").unwrap();
        fs::write(a.join("x/@eaDir/thumb"), "no").unwrap();
        fs::write(a.join("top.bin"), vec![1u8; 1000]).unwrap();
        let none = |_: &Path| false;
        let p = copy_tree(&a, &b, &none, &Cancel::default(), &mut |_| {}).unwrap();
        assert_eq!(p.total_files, 2);
        assert_eq!(fs::read_to_string(b.join("x/f.txt")).unwrap(), "hello");
        assert!(!b.join("x/@eaDir").exists());
        // second run copies nothing new
        assert_eq!(changed_files(&b, &a, &none).unwrap().len(), 0);
        // a save written by the game
        fs::write(b.join("save.dat"), "s").unwrap();
        assert_eq!(changed_files(&b, &a, &none).unwrap(), vec![PathBuf::from("save.dat")]);
        let c = t.path().join("c");
        assert_eq!(copy_newer(&b, &c, &none).unwrap(), 3);
        assert_eq!(copy_newer(&b, &c, &none).unwrap(), 0);
    }
}
