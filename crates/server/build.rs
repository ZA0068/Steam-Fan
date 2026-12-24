//! Stamps the server with the code it's built from, so Steam-Fan can tell whether the server on
//! the NAS runs the same code as the server program on the PC (Settings > Update server).
//!
//! SF_STAMP: a checksum of the server's and the core's code (uncommitted changes included); the
//! same code gives the same stamp, wherever and with whatever Rust it's built.
//! SF_BUILT: when that code was built (seconds since 1970), to tell older from newer.

use std::path::{Path, PathBuf};

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let crates = here.parent().unwrap().to_path_buf();
    let root = crates.parent().unwrap().to_path_buf();
    let inputs = [crates.join("server/src"), crates.join("core/src"), crates.join("server/Cargo.toml"), crates.join("core/Cargo.toml"), root.join("Cargo.toml")];
    let mut files = Vec::new();
    for p in &inputs {
        println!("cargo:rerun-if-changed={}", p.display());
        collect(p, &mut files);
    }
    files.sort();
    // FNV-1a, 64 bit: the same on every machine and Rust version
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for f in &files {
        let rel = f.strip_prefix(&root).unwrap_or(f).to_string_lossy().replace('\\', "/");
        eat(rel.as_bytes());
        eat(&[0]);
        // line endings as on Linux, so a Windows checkout of the same code stamps the same
        let text = std::fs::read(f).unwrap_or_default();
        let text: Vec<u8> = text.into_iter().filter(|b| *b != b'\r').collect();
        eat(&text);
        eat(&[0]);
    }
    let built = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    println!("cargo:rustc-env=SF_STAMP={h:016x}");
    println!("cargo:rustc-env=SF_BUILT={built}");
}

fn collect(p: &Path, out: &mut Vec<PathBuf>) {
    if p.is_file() {
        out.push(p.to_path_buf());
    } else if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            collect(&e.path(), out);
        }
    }
}
