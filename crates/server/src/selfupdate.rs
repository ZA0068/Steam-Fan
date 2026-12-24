//! The server replaces its own program when a PC sends a newer one (Steam-Fan: Settings >
//! Steam-Fan-Server > Update server). No SSH, no passwords, no image to rebuild:
//!
//! 1. A paired PC sends the program (`POST /api/server-update`). It's refused while the server is
//!    busy (a job running, a PC copying files) and when it doesn't run here (`build-info`).
//! 2. It's kept in the data folder as `bin/steam-fan-server`; the one it replaces stays as `.prev`.
//! 3. The server starts it in its own place (exec: same process, same container).
//! 4. A program sent that hasn't been up for half a minute when the server starts again (it
//!    crashed, the container restarted) is put aside as `.bad`, and the one before it runs again.
//!
//! When the container starts, the newer of the image's own program and the one sent runs: an image
//! rebuilt with newer code (docker/deploy-nas.sh) wins over an older program sent before.

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

/// A checksum of the code this program is built from (see build.rs).
pub const STAMP: &str = env!("SF_STAMP");

/// When that code was built, seconds since 1970.
pub fn built() -> u64 {
    env!("SF_BUILT").parse().unwrap_or(0)
}

/// What `steam-fan-server build-info` prints, and the health answer carries.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct BuildInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub stamp: String,
    #[serde(default)]
    pub built: u64,
    #[serde(default)]
    pub arch: String,
    #[serde(default)]
    pub libc: String,
}

pub fn info() -> BuildInfo {
    BuildInfo {
        name: "steam-fan-server".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        stamp: STAMP.into(),
        built: built(),
        arch: std::env::consts::ARCH.into(),
        libc: if cfg!(target_env = "musl") { "musl" } else { "gnu" }.into(),
    }
}

fn bin(data: &Path) -> PathBuf {
    data.join("bin")
}

/// The program a PC sent: `<data>/bin/steam-fan-server`.
fn sent(data: &Path) -> PathBuf {
    bin(data).join("steam-fan-server")
}

/// What a program kept in bin/ is (written when it came): `<program>.json`.
fn info_file(p: &Path) -> PathBuf {
    PathBuf::from(format!("{}.json", p.display()))
}

fn read_info(p: &Path) -> Option<BuildInfo> {
    serde_json::from_slice(&std::fs::read(info_file(p)).ok()?).ok()
}

fn move_with_info(from: &Path, to: &Path) {
    let _ = std::fs::rename(from, to);
    let _ = std::fs::rename(info_file(from), info_file(to));
}

fn remove_with_info(p: &Path) {
    let _ = std::fs::remove_file(p);
    let _ = std::fs::remove_file(info_file(p));
}

/// Marks a program sent that hasn't proved itself yet; holds its stamp.
fn trial(data: &Path) -> PathBuf {
    bin(data).join("trial")
}

/// At start (`serve`): run the program a PC sent instead of this one when it's newer, and put
/// aside one that didn't stay up. Returns when this program is the one to run.
pub fn pick(data: &Path) {
    // started by an update or by this: it is the one
    if std::env::var_os("SF_PICKED").is_some() {
        return;
    }
    let d = bin(data);
    let program = sent(data);
    if trial(data).exists() {
        eprintln!("The server program sent last didn't stay up: it's put aside as bin/steam-fan-server.bad, and the one before it runs again.");
        let _ = std::fs::remove_file(trial(data));
        move_with_info(&program, &d.join("steam-fan-server.bad"));
        let prev = d.join("steam-fan-server.prev");
        if prev.exists() {
            move_with_info(&prev, &program);
        }
    }
    let Some(theirs) = read_info(&program).filter(|_| program.is_file()) else { return };
    if theirs.stamp == STAMP || theirs.built <= built() {
        // the image's own program is the same or newer (the image was rebuilt): the ones sent are done with
        remove_with_info(&program);
        remove_with_info(&d.join("steam-fan-server.prev"));
        return;
    }
    let e = run(&program);
    eprintln!("The server program sent ({}) can't be started: {e}. Running the image's own.", program.display());
}

#[cfg(unix)]
fn run(p: &Path) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    // the same process: Docker (and whatever else started it) doesn't notice
    std::process::Command::new(p).args(std::env::args_os().skip(1)).env("SF_PICKED", "1").exec()
}

#[cfg(not(unix))]
fn run(_: &Path) -> std::io::Error {
    std::io::Error::other("only on Linux")
}

/// Once the server listens: a program sent that has been up for half a minute is kept.
pub fn confirm_soon(data: &Path) {
    let t = trial(data);
    if !t.exists() {
        return;
    }
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        if std::fs::read_to_string(&t).map_or(false, |s| s.trim() == STAMP) {
            let _ = std::fs::remove_file(&t);
            eprintln!("  the server program sent has stayed up: kept");
        }
    });
}

// ---------------------------------------------------------------- busy

static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// A request being answered, until its answer (a game file, say) has been sent in full.
struct Busy;

impl Busy {
    fn enter() -> Busy {
        ACTIVE.fetch_add(1, Ordering::SeqCst);
        Busy
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Counts the requests in progress, so an update doesn't cut a PC off mid-copy.
pub async fn count(req: Request, next: Next) -> Response {
    let busy = Busy::enter();
    next.run(req).await.map(|inner| Body::new(Counted { inner, _busy: busy }))
}

struct Counted {
    inner: Body,
    _busy: Busy,
}

impl HttpBody for Counted {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<http_body::Frame<Bytes>, axum::Error>>> {
        Pin::new(&mut self.get_mut().inner).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}

/// Requests in progress, after waiting a few seconds for quick ones to finish.
async fn requests_in_progress() -> usize {
    for _ in 0..50 {
        if ACTIVE.load(Ordering::SeqCst) == 0 {
            return 0;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    ACTIVE.load(Ordering::SeqCst)
}

// ---------------------------------------------------------------- receiving

/// Why a program sent isn't taken: (refused because busy?, reason).
pub type Refusal = (bool, String);

/// Take the program a PC sent: check it, keep it, and start it in this one's place (shortly after
/// answering). `jobs`: the titles of the jobs running now.
pub async fn receive(data: &Path, jobs: &[String], program: Bytes) -> Result<BuildInfo, Refusal> {
    if !jobs.is_empty() {
        return Err((true, format!("the server is busy ({}): update it when that's done", jobs.join(", "))));
    }
    let n = requests_in_progress().await;
    if n > 0 {
        return Err((true, format!("a PC is copying files from the server ({n} at the moment): update it when that's done")));
    }
    if program.len() < 1024 {
        return Err((false, "that isn't a server program (too small)".into()));
    }
    let data = data.to_path_buf();
    tokio::task::spawn_blocking(move || keep(&data, &program)).await.map_err(|e| (false, e.to_string()))?
}

fn keep(data: &Path, program: &[u8]) -> Result<BuildInfo, Refusal> {
    let refuse = |m: String| (false, m);
    let d = bin(data);
    std::fs::create_dir_all(&d).map_err(|e| refuse(format!("can't make {}: {e}", d.display())))?;
    let new = d.join("steam-fan-server.new");
    std::fs::write(&new, program).map_err(|e| refuse(format!("can't store it in {} (disk full?): {e}", d.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755));
    }
    let theirs = match ask(&new) {
        Ok(i) => i,
        Err(e) => {
            let _ = std::fs::remove_file(&new);
            return Err(refuse(e));
        }
    };
    if theirs.name != "steam-fan-server" || theirs.stamp.is_empty() {
        let _ = std::fs::remove_file(&new);
        return Err(refuse("that isn't a Steam-Fan-Server program".into()));
    }
    if theirs.arch != std::env::consts::ARCH {
        let _ = std::fs::remove_file(&new);
        return Err(refuse(format!("that program is for {}, this server runs on {}", theirs.arch, std::env::consts::ARCH)));
    }
    if theirs.stamp == STAMP {
        let _ = std::fs::remove_file(&new);
        return Ok(theirs);
    }
    let _ = std::fs::write(info_file(&new), serde_json::to_vec(&theirs).unwrap_or_default());
    let program = sent(data);
    let prev = d.join("steam-fan-server.prev");
    if program.exists() {
        move_with_info(&program, &prev);
    }
    move_with_info(&new, &program);
    let _ = std::fs::write(trial(data), &theirs.stamp);
    eprintln!("A PC sent a new server program ({}, built {}): starting it", theirs.stamp, theirs.built);
    let data = data.to_path_buf();
    // after the answer has gone out
    tokio::runtime::Handle::current().spawn(async move {
        tokio::time::sleep(Duration::from_millis(800)).await;
        let e = run(&program);
        // couldn't start it: undo, this one keeps running
        eprintln!("The new server program can't be started: {e}. Keeping this one.");
        let _ = std::fs::remove_file(trial(&data));
        remove_with_info(&program);
        if prev.exists() {
            move_with_info(&prev, &program);
        }
    });
    Ok(theirs)
}

/// Run `<program> build-info`: does it start here at all, and what is it?
fn ask(p: &Path) -> Result<BuildInfo, String> {
    let mut child = std::process::Command::new(p)
        .arg("build-info")
        .env_remove("SF_PICKED")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("the program doesn't start on the server: {e}"))?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(15) => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                return Err("the program didn't answer on the server (15 s)".into());
            }
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("the program doesn't run on the server: {}", if why.is_empty() { "it stopped at once".into() } else { why }));
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "that isn't a Steam-Fan-Server program that can update itself".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info_at(built: u64, stamp: &str) -> BuildInfo {
        BuildInfo { name: "steam-fan-server".into(), stamp: stamp.into(), built, arch: std::env::consts::ARCH.into(), ..Default::default() }
    }

    #[test]
    fn older_programs_sent_are_dropped_and_failed_ones_put_aside() {
        std::env::remove_var("SF_PICKED");
        let t = tempfile::tempdir().unwrap();
        let d = bin(t.path());
        std::fs::create_dir_all(&d).unwrap();
        // the image is newer than what was sent: the sent one goes
        std::fs::write(sent(t.path()), b"old").unwrap();
        std::fs::write(info_file(&sent(t.path())), serde_json::to_vec(&info_at(built() - 100, "aaaa")).unwrap()).unwrap();
        pick(t.path());
        assert!(!sent(t.path()).exists(), "an older program sent isn't kept");

        // sent, started, never confirmed: put aside, the one before comes back
        std::fs::write(sent(t.path()), b"new").unwrap();
        std::fs::write(info_file(&sent(t.path())), serde_json::to_vec(&info_at(1, "bbbb")).unwrap()).unwrap();
        std::fs::write(d.join("steam-fan-server.prev"), b"before").unwrap();
        std::fs::write(info_file(&d.join("steam-fan-server.prev")), serde_json::to_vec(&info_at(2, "cccc")).unwrap()).unwrap();
        std::fs::write(trial(t.path()), "bbbb").unwrap();
        pick(t.path());
        assert_eq!(std::fs::read(d.join("steam-fan-server.bad")).unwrap(), b"new");
        assert!(!trial(t.path()).exists());
        // the one before is older than the image here, so it's dropped too and the image's own runs
        assert!(!sent(t.path()).exists());
    }

    #[test]
    fn stamps_name_the_code() {
        assert_eq!(STAMP.len(), 16);
        assert!(built() > 1_700_000_000);
        assert_eq!(info().name, "steam-fan-server");
    }
}
