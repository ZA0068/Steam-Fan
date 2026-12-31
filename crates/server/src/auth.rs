//! Device pairing: each PC is paired once with a code and gets its own token. The server keeps
//! only a hash of each token in `devices.json`, so a device can be revoked without touching the
//! others.
//!
//! * A PC paired with the 6-digit code can do everything. Get one with
//!   `docker exec steam-fan-server steam-fan-server pair` (one is also printed in the log when the
//!   server starts and nothing is paired yet); it works once, for 10 minutes.
//! * A PC paired with the guest code only gets games: `guests.rs` says what it may ask for. This
//!   code stays the same until it's changed or turned off. It has a letter in it, so it's never
//!   taken for the other kind.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const CODE_MINUTES: u64 = 10;
/// Without the ones that look alike (0 O, 1 I L).
const LETTERS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const GUEST_LETTERS: usize = 6;
/// The guest code doesn't change by itself, so it can't be tried again and again: after this many
/// wrong ones in this many seconds, nobody gets in with it for a while.
const GUEST_TRIES: usize = 10;
const GUEST_WAIT: u64 = 600;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub hash: String,
    pub paired: u64,
    #[serde(default)]
    pub last_seen: u64,
    /// Paired with the guest code: it only gets games.
    #[serde(default)]
    pub guest: bool,
}

/// Whose token it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Who {
    pub name: String,
    pub guest: bool,
}

/// What guests need, and what they see.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Guests {
    /// "": nobody can pair as a guest.
    pub code: String,
    /// They see the Steam games too. (Steam has its own way to share those with a family.)
    pub steam: bool,
}

#[derive(Serialize, Deserialize)]
struct Code {
    code: String,
    expires: u64,
    #[serde(default)]
    tries: u32,
}

pub struct Auth {
    dir: PathBuf,
    /// A fixed token from the SF_TOKEN variable, for scripts. Empty: none.
    fixed: String,
    /// When wrong guest codes came lately.
    wrong: Mutex<Vec<u64>>,
    /// One change to the files at a time.
    lock: Mutex<()>,
}

fn random_bytes(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    if fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        // never expected on Linux; still not predictable across runs
        let seed = format!("{:?}{}", std::time::SystemTime::now(), std::process::id());
        b = Sha256::digest(seed.as_bytes())[..n.min(32)].to_vec();
    }
    b
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

/// What someone typed, as the guest code is written: `kx7m-2q` → `KX7M2Q`.
fn plain(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase()
}

fn guest_code() -> String {
    loop {
        // (bytes that would make some letters come up more often are left out)
        let most = 256 - 256 % LETTERS.len();
        let code: String = random_bytes(64).into_iter().filter(|b| (*b as usize) < most).take(GUEST_LETTERS).map(|b| LETTERS[b as usize % LETTERS.len()] as char).collect();
        if code.len() == GUEST_LETTERS && code.chars().any(|c| c.is_ascii_alphabetic()) {
            return code;
        }
    }
}

fn write_private(p: &Path, text: &str) -> Result<()> {
    let tmp = p.with_extension("tmp");
    fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(tmp, p)?;
    Ok(())
}

impl Auth {
    pub fn new(dir: &Path) -> Auth {
        let _ = fs::create_dir_all(dir);
        Auth { dir: dir.to_path_buf(), fixed: std::env::var("SF_TOKEN").unwrap_or_default().trim().to_string(), wrong: Default::default(), lock: Default::default() }
    }

    fn devices_path(&self) -> PathBuf {
        self.dir.join("devices.json")
    }
    fn code_path(&self) -> PathBuf {
        self.dir.join("pair-code.json")
    }
    fn guests_path(&self) -> PathBuf {
        self.dir.join("guests.json")
    }
    fn locked(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn devices(&self) -> Vec<Device> {
        fs::read_to_string(self.devices_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    fn save(&self, d: &[Device]) -> Result<()> {
        write_private(&self.devices_path(), &serde_json::to_string_pretty(d)?)
    }

    /// A fresh 6-digit pairing code, valid for 10 minutes.
    pub fn new_code(&self) -> Result<String> {
        let b = random_bytes(4);
        let n = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) % 1_000_000;
        let code = format!("{n:06}");
        let c = Code { code: code.clone(), expires: crate::jobs::now() + CODE_MINUTES * 60, tries: 0 };
        write_private(&self.code_path(), &serde_json::to_string(&c)?)?;
        Ok(code)
    }

    pub fn guests(&self) -> Guests {
        fs::read_to_string(self.guests_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    fn change_guests(&self, change: impl FnOnce(&mut Guests)) -> Result<Guests> {
        let _l = self.locked();
        let mut g = self.guests();
        change(&mut g);
        write_private(&self.guests_path(), &serde_json::to_string_pretty(&g)?)?;
        Ok(g)
    }

    /// Another guest code, or none (`on` false). PCs that are paired already stay paired.
    pub fn new_guest_code(&self, on: bool) -> Result<Guests> {
        self.change_guests(|g| g.code = if on { guest_code() } else { String::new() })
    }

    pub fn set_guests_steam(&self, steam: bool) -> Result<Guests> {
        self.change_guests(|g| g.steam = steam)
    }

    /// Trade a code for a token: the 6-digit pairing code (it works once), or the guest code.
    pub fn pair(&self, code: &str, name: &str) -> Result<String> {
        let _l = self.locked();
        let guests = self.guests().code;
        // never the 6 digits of the other kind: a wrong one of these isn't a try at that one
        if plain(code).chars().any(|c| c.is_ascii_alphabetic()) {
            let now = crate::jobs::now();
            let mut wrong = self.wrong.lock().unwrap_or_else(|e| e.into_inner());
            wrong.retain(|t| now.saturating_sub(*t) < GUEST_WAIT);
            if wrong.len() >= GUEST_TRIES {
                bail!("too many wrong codes: try again in {} minutes", GUEST_WAIT / 60);
            }
            if guests.is_empty() || plain(code) != guests {
                wrong.push(now);
                bail!("wrong code. The guest code is in Settings on a PC that's fully paired");
            }
            return self.add(name, true);
        }
        let mut c: Code = fs::read_to_string(self.code_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .context("no pairing code is waiting: run `steam-fan-server pair` on the NAS")?;
        if c.expires < crate::jobs::now() {
            let _ = fs::remove_file(self.code_path());
            bail!("the pairing code expired: run `steam-fan-server pair` again");
        }
        if c.code != code.trim() {
            // a few tries only, so the code can't be guessed
            c.tries += 1;
            if c.tries >= 5 {
                let _ = fs::remove_file(self.code_path());
                bail!("wrong pairing code, 5 times: run `steam-fan-server pair` for a new one");
            }
            write_private(&self.code_path(), &serde_json::to_string(&c)?)?;
            bail!("wrong pairing code");
        }
        let _ = fs::remove_file(self.code_path());
        self.add(name, false)
    }

    /// A PC that's paired now, and its token. Pairing again replaces its old token; but a guest
    /// never takes the place of a PC that can do everything and has the same name.
    fn add(&self, name: &str, guest: bool) -> Result<String> {
        let mut d = self.devices();
        let wanted = if name.trim().is_empty() { "PC".to_string() } else { name.trim().to_string() };
        let taken = |n: &str| guest && d.iter().any(|x| x.name == n && !x.guest);
        let name = std::iter::once(wanted.clone()).chain((2..).map(|i| format!("{wanted} ({i})"))).find(|n| !taken(n)).unwrap();
        // the PC tells by its token which kind it is
        let token = format!("{}{}", if guest { steam_fan_core::remote::GUEST } else { "" }, hex(&random_bytes(32)));
        d.retain(|x| x.name != name);
        d.push(Device { name, hash: hash(&token), paired: crate::jobs::now(), last_seen: crate::jobs::now(), guest });
        self.save(&d)?;
        Ok(token)
    }

    /// Which device a token belongs to.
    pub fn check(&self, token: &str) -> Option<Who> {
        let token = token.trim();
        if token.is_empty() {
            return None;
        }
        if !self.fixed.is_empty() && token == self.fixed {
            return Some(Who { name: "SF_TOKEN".into(), guest: false });
        }
        let h = hash(token);
        let find = |d: &[Device]| d.iter().position(|x| x.hash == h);
        let mut d = self.devices();
        let i = find(&d)?;
        let who = Who { name: d[i].name.clone(), guest: d[i].guest };
        let now = crate::jobs::now();
        if now.saturating_sub(d[i].last_seen) > 3600 {
            // (read again: another PC may have been paired or removed meanwhile)
            let _l = self.locked();
            d = self.devices();
            let i = find(&d)?;
            d[i].last_seen = now;
            let _ = self.save(&d);
        }
        Some(who)
    }

    pub fn revoke(&self, name: &str) -> Result<bool> {
        let _l = self.locked();
        let mut d = self.devices();
        let before = d.len();
        d.retain(|x| x.name != name);
        self.save(&d)?;
        Ok(d.len() != before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pair_check_revoke() {
        let t = tempfile::tempdir().unwrap();
        let a = Auth::new(t.path());
        assert!(a.pair("123456", "pc").is_err());
        let code = a.new_code().unwrap();
        assert_eq!(code.len(), 6);
        let wrong = if code == "000000" { "000001" } else { "000000" };
        for _ in 0..4 {
            assert!(a.pair(wrong, "pc").is_err());
        }
        let tok = a.pair(&code, "zain-pc").unwrap();
        assert!(a.pair(&code, "again").is_err(), "a code works once");
        assert_eq!(a.check(&tok), Some(Who { name: "zain-pc".into(), guest: false }));
        assert!(a.check("nope").is_none());
        assert!(!fs::read_to_string(t.path().join("devices.json")).unwrap().contains(&tok), "only the hash is stored");
        assert!(a.revoke("zain-pc").unwrap());
        assert!(a.check(&tok).is_none());
    }
    #[test]
    fn guests_pair_with_a_code_that_stays() {
        let t = tempfile::tempdir().unwrap();
        let a = Auth::new(t.path());
        assert!(a.pair("ABCDEF", "pc").is_err(), "there's no guest code until it's asked for");
        let mine = a.pair(&a.new_code().unwrap(), "zain-pc").unwrap();
        let code = a.new_guest_code(true).unwrap().code;
        assert!(code.len() == GUEST_LETTERS && code.chars().any(|c| c.is_ascii_alphabetic()), "{code}");
        // it works again and again, however it's typed
        let one = a.pair(&format!(" {}-{} ", code[..3].to_lowercase(), &code[3..]), "sister").unwrap();
        let two = a.pair(&code, "other").unwrap();
        for (tok, name) in [(&one, "sister"), (&two, "other")] {
            assert!(tok.starts_with(steam_fan_core::remote::GUEST));
            assert_eq!(a.check(tok), Some(Who { name: name.into(), guest: true }));
        }
        // a guest with the name of a PC that can do everything doesn't push it out
        let same = a.pair(&code, "zain-pc").unwrap();
        assert_eq!(a.check(&same), Some(Who { name: "zain-pc (2)".into(), guest: true }));
        assert_eq!(a.check(&mine), Some(Who { name: "zain-pc".into(), guest: false }));
        // the 6 digits turn a guest into a PC that can do everything
        let full = a.pair(&a.new_code().unwrap(), "other").unwrap();
        assert_eq!(a.check(&full), Some(Who { name: "other".into(), guest: false }));
        assert!(a.check(&two).is_none());
        // another code, or none: who's in stays in
        let next = a.new_guest_code(true).unwrap().code;
        assert!(a.pair(&code, "x").is_err() || next == code);
        assert_eq!(a.new_guest_code(false).unwrap().code, "");
        assert!(a.pair(&next, "x").is_err());
        assert!(a.check(&one).is_some());
        assert!(a.revoke("sister").unwrap() && a.check(&one).is_none());
    }

    #[test]
    fn a_guest_code_cant_be_guessed() {
        let t = tempfile::tempdir().unwrap();
        let a = Auth::new(t.path());
        let digits = a.new_code().unwrap();
        let code = a.new_guest_code(true).unwrap().code;
        for _ in 0..GUEST_TRIES {
            assert!(a.pair("WRONG1", "x").is_err());
        }
        assert!(a.pair(&code, "x").unwrap_err().to_string().contains("too many"));
        // the other code isn't touched by that
        a.pair(&digits, "zain-pc").unwrap();
    }

    #[test]
    fn devices_from_before_guests_can_do_everything() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("devices.json"), format!(r#"[{{"name":"zain-pc","hash":"{}","paired":1}}]"#, hash("abc"))).unwrap();
        assert_eq!(Auth::new(t.path()).check("abc"), Some(Who { name: "zain-pc".into(), guest: false }));
    }
}
