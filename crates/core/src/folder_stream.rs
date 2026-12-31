//! A folder as one stream of files: how a PC sends a game it unpacked itself to the server.
//!
//! The server writes each file where it goes as it arrives and takes its checksum on the way,
//! so nothing is unpacked, copied or read again on the NAS. No compression: on the home network
//! sending is quicker than packing, and game files are mostly packed already.
//!
//! `STEAM-FAN-FILES 1\n`, then per file or folder: a little-endian u32 length, a JSON header
//! (`p` path, `s` size, `t` date, `x` program, `d` folder) and the file's bytes; a length of 0 ends it.

use crate::integrity::Manifest;
use crate::transfer::{Cancel, Progress};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

const MAGIC: &[u8] = b"STEAM-FAN-FILES 1\n";
const MAX_HEADER: u32 = 64 * 1024;

#[derive(Serialize, Deserialize)]
struct Header {
    p: String,
    #[serde(default)]
    s: u64,
    #[serde(default)]
    t: i64,
    #[serde(default)]
    x: bool,
    #[serde(default)]
    d: bool,
}

struct Item {
    frame: Vec<u8>,
    /// Inside `root`.
    rel: String,
    size: u64,
    dir: bool,
}

/// A header as it goes over the line: its length first.
fn frame(h: &Header) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(h)?;
    let mut f = (json.len() as u32).to_le_bytes().to_vec();
    f.extend(json);
    Ok(f)
}

/// The files of a folder, read as one stream (`Read`). Its exact length is known up front.
pub struct Sender {
    root: PathBuf,
    items: Vec<Item>,
    next: usize,
    buf: Vec<u8>,
    pos: usize,
    file: Option<(fs::File, u64)>,
    ended: bool,
}

impl Sender {
    pub fn new(root: &Path) -> Result<Sender> {
        Sender::part(root, "", &|_| false)
    }

    /// A part of a folder: without what `skip` says (a folder with all that's in it), and as if it
    /// were in the folder `under`.
    pub fn part(root: &Path, under: &str, skip: &dyn Fn(&Path) -> bool) -> Result<Sender> {
        let mut items = vec![];
        let stays = |e: &walkdir::DirEntry| e.path().strip_prefix(root).is_ok_and(|r| !r.as_os_str().is_empty() && skip(r));
        for e in walkdir::WalkDir::new(root).follow_links(false).sort_by_file_name().into_iter().filter_entry(|e| !stays(e)) {
            let e = e?;
            let rel = e.path().strip_prefix(root)?.to_string_lossy().replace('\\', "/");
            if rel.is_empty() {
                continue;
            }
            let ft = e.file_type();
            // a link to a file of the game goes as that file; other links and the like stay behind
            let md = if ft.is_symlink() { crate::transfer::linked_file(root, e.path()) } else { Some(e.metadata()?) };
            let Some(md) = md.filter(|m| m.is_file() || m.is_dir()) else { continue };
            let size = if md.is_file() { md.len() } else { 0 };
            let t = md.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            let p = if under.is_empty() { rel.clone() } else { format!("{under}/{rel}") };
            let frame = frame(&Header { p, s: size, t, x: is_program(&md), d: ft.is_dir() })?;
            items.push(Item { frame, rel, size, dir: ft.is_dir() });
        }
        Ok(Sender { root: root.to_path_buf(), items, next: 0, buf: MAGIC.to_vec(), pos: 0, file: None, ended: false })
    }

    /// One file, or one folder with all that's in it, called `name` where it arrives.
    pub fn one(from: &Path, name: &str) -> Result<Sender> {
        if from.is_dir() {
            return Sender::part(from, name, &|_| false);
        }
        let md = fs::metadata(from).with_context(|| format!("cannot read {}", from.display()))?;
        let mut s = Sender { root: from.parent().unwrap_or(Path::new("")).to_path_buf(), items: vec![], next: 0, buf: MAGIC.to_vec(), pos: 0, file: None, ended: false };
        let rel = from.file_name().context("no file name")?.to_string_lossy().into_owned();
        s.items.push(Item { frame: frame(&Header { p: name.to_string(), s: md.len(), t: crate::transfer::secs(&md), x: is_program(&md), d: false })?, rel, size: md.len(), dir: false });
        Ok(s)
    }

    /// The same files in parts of up to `most` bytes (a bigger file is a part of its own), each a
    /// stream by itself. The files `last` names come at the very end.
    pub fn split(self, most: u64, last: &dyn Fn(&str) -> bool) -> Vec<Sender> {
        let mut items: Vec<Item> = self.items.into_iter().filter(|i| !i.dir).collect();
        items.sort_by_key(|i| last(&i.rel));
        let mut parts: Vec<Sender> = vec![];
        let mut size = 0;
        for i in items {
            if parts.is_empty() || size + i.size > most {
                parts.push(Sender { root: self.root.clone(), items: vec![], next: 0, buf: MAGIC.to_vec(), pos: 0, file: None, ended: false });
                size = 0;
            }
            size += i.size;
            parts.last_mut().unwrap().items.push(i);
        }
        parts
    }

    /// How many bytes the whole stream is.
    pub fn len(&self) -> u64 {
        MAGIC.len() as u64 + self.items.iter().map(|i| i.frame.len() as u64 + i.size).sum::<u64>() + 4
    }

    /// How many files it holds.
    pub fn files(&self) -> usize {
        self.items.iter().filter(|i| !i.dir).count()
    }

    /// How many bytes of files it holds.
    pub fn file_bytes(&self) -> u64 {
        self.items.iter().map(|i| i.size).sum()
    }
}

#[cfg(unix)]
fn is_program(md: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    md.is_file() && md.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_program(_: &fs::Metadata) -> bool {
    false
}

impl Read for Sender {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            if self.pos < self.buf.len() {
                let n = (self.buf.len() - self.pos).min(out.len());
                out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            if let Some((f, left)) = &mut self.file {
                if *left > 0 {
                    let want = (*left).min(out.len() as u64) as usize;
                    let n = f.read(&mut out[..want])?;
                    if n == 0 {
                        return Err(io::Error::other("a file got shorter while it was being sent"));
                    }
                    *left -= n as u64;
                    return Ok(n);
                }
                self.file = None;
            }
            if self.ended {
                return Ok(0);
            }
            match self.items.get(self.next) {
                Some(it) => {
                    self.next += 1;
                    self.buf = it.frame.clone();
                    self.pos = 0;
                    if !it.dir {
                        let f = fs::File::open(self.root.join(&it.rel)).map_err(|e| io::Error::other(format!("cannot read {}: {e}", it.rel)))?;
                        self.file = Some((f, it.size));
                    }
                }
                None => {
                    self.buf = 0u32.to_le_bytes().to_vec();
                    self.pos = 0;
                    self.ended = true;
                }
            }
        }
    }
}

/// A path from the stream, only ever inside the folder it goes to.
fn safe_rel(p: &str) -> Result<PathBuf> {
    let path = Path::new(p);
    if p.is_empty() || p.contains('\\') || p.contains('\0') || path.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("a file has a name that isn't allowed: {p:?}");
    }
    Ok(path.to_path_buf())
}

/// Write the files of a stream into `dir` as they come, with the checksum of each.
pub fn receive(r: &mut dyn Read, dir: &Path, cancel: &Cancel, cb: &mut dyn FnMut(&Progress)) -> Result<Manifest> {
    let mut magic = vec![0u8; MAGIC.len()];
    r.read_exact(&mut magic).context("the files were cut off")?;
    if magic != MAGIC {
        bail!("that isn't a game sent by Steam-Fan");
    }
    fs::create_dir_all(dir)?;
    let mut m = Manifest::new();
    let mut p = Progress { current: "receiving".into(), ..Default::default() };
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.is_cancelled() {
            bail!("stopped");
        }
        let mut len = [0u8; 4];
        r.read_exact(&mut len).context("the files were cut off")?;
        let len = u32::from_le_bytes(len);
        if len == 0 {
            break;
        }
        if len > MAX_HEADER {
            bail!("the files were sent garbled");
        }
        let mut h = vec![0u8; len as usize];
        r.read_exact(&mut h).context("the files were cut off")?;
        let h: Header = serde_json::from_slice(&h).context("the files were sent garbled")?;
        let rel = safe_rel(&h.p)?;
        let path = dir.join(&rel);
        if h.d {
            fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut f = fs::File::create(&path).with_context(|| format!("cannot write {}", path.display()))?;
        let mut sha = Sha256::new();
        let mut left = h.s;
        while left > 0 {
            let want = left.min(buf.len() as u64) as usize;
            let n = r.read(&mut buf[..want])?;
            if n == 0 {
                bail!("the files were cut off in {}", h.p);
            }
            sha.update(&buf[..n]);
            f.write_all(&buf[..n]).with_context(|| format!("cannot write {} (disk full?)", path.display()))?;
            left -= n as u64;
            p.done_bytes += n as u64;
        }
        if h.t > 0 {
            let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(h.t as u64));
        }
        drop(f);
        #[cfg(unix)]
        if h.x {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o755));
        }
        p.done_files += 1;
        cb(&p);
        if !crate::integrity::ours(&h.p) {
            m.insert(h.p, (h.s, sha.finalize().iter().map(|b| format!("{b:02x}")).collect()));
        }
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(p: &Path, data: &[u8]) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }

    #[test]
    fn a_big_folder_goes_in_parts() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("data");
        for (f, n) in [("a.bin", 40), ("built.so", 10), ("c/big.bin", 250), ("d.bin", 60), ("e.bin", 5)] {
            put(&src.join(f), &vec![1u8; n]);
        }
        let parts = Sender::part(&src, "data", &|_| false).unwrap().split(100, &|r| r == "built.so");
        let mut got = vec![];
        for mut p in parts {
            let dst = t.path().join("arrived");
            let (len, mut bytes) = (p.len(), vec![]);
            p.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes.len() as u64, len);
            got.push(receive(&mut &bytes[..], &dst, &Cancel::default(), &mut |_| {}).unwrap().into_keys().collect::<Vec<_>>());
        }
        assert_eq!(got, [vec!["data/a.bin"], vec!["data/c/big.bin"], vec!["data/built.so", "data/d.bin", "data/e.bin"]]);
        assert_eq!(fs::metadata(t.path().join("arrived/data/c/big.bin")).unwrap().len(), 250);
    }

    #[test]
    fn a_folder_arrives_as_it_was() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("game");
        put(&src.join("Game.exe"), b"MZ program");
        put(&src.join("data/levels/1.lvl"), &vec![7u8; 3 * 1024 * 1024 + 5]);
        put(&src.join("data/empty.txt"), b"");
        fs::create_dir_all(src.join("saves")).unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        fs::File::options().write(true).open(src.join("Game.exe")).unwrap().set_modified(old).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(src.join("Game.exe"), fs::Permissions::from_mode(0o755)).unwrap();
        }

        let mut s = Sender::new(&src).unwrap();
        let len = s.len();
        let mut bytes = vec![];
        s.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes.len() as u64, len, "the length said up front is the length sent");

        let dst = t.path().join("arrived");
        let m = receive(&mut bytes.as_slice(), &dst, &Cancel::default(), &mut |_| {}).unwrap();
        assert_eq!(m, crate::integrity::hash_tree(&src, &Cancel::default(), &mut |_| {}).unwrap(), "the same checksums as the folder's own");
        assert_eq!(fs::read(dst.join("data/levels/1.lvl")).unwrap().len(), 3 * 1024 * 1024 + 5);
        assert!(dst.join("saves").is_dir(), "empty folders come along");
        assert_eq!(fs::metadata(dst.join("Game.exe")).unwrap().modified().unwrap(), old, "files keep their dates");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(fs::metadata(dst.join("Game.exe")).unwrap().permissions().mode() & 0o100 != 0, "programs stay programs");
        }
    }

    #[test]
    fn nothing_is_written_outside_its_folder() {
        for bad in ["../evil.exe", "/etc/evil", "a/../../evil", "a\\..\\evil", ""] {
            let h = serde_json::to_vec(&Header { p: bad.into(), s: 1, t: 0, x: false, d: false }).unwrap();
            let mut s = MAGIC.to_vec();
            s.extend((h.len() as u32).to_le_bytes());
            s.extend(h);
            s.push(b'x');
            s.extend(0u32.to_le_bytes());
            let t = tempfile::tempdir().unwrap();
            let e = receive(&mut s.as_slice(), &t.path().join("in"), &Cancel::default(), &mut |_| {}).unwrap_err().to_string();
            assert!(e.contains("isn't allowed"), "{bad}: {e}");
            assert!(!t.path().join("evil.exe").exists());
        }
    }

    #[test]
    fn a_cut_off_stream_fails() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("game");
        put(&src.join("Game.exe"), &vec![1u8; 10_000]);
        let mut bytes = vec![];
        Sender::new(&src).unwrap().read_to_end(&mut bytes).unwrap();
        bytes.truncate(bytes.len() - 5_000);
        assert!(receive(&mut bytes.as_slice(), &t.path().join("in"), &Cancel::default(), &mut |_| {}).unwrap_err().to_string().contains("cut off"));
    }
}
