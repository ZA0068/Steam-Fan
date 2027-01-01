//! Saves that a recomp broke by itself, put right before the game starts.
//!
//! Reluxe (New Super Mario Bros. U Deluxe, 0.0.5 and before): its title screen plays a course by
//! itself after half a minute. With "Save after every course" on, which it is, that course ending
//! writes a new game into File 1 when that's empty: one that stands nowhere on the world map.
//! Choosing it ends the program ("no function at 0"), every time. A file with a game in it isn't
//! harmed. So a File in that state is made empty again, and can be started; nothing was in it.

use crate::shelf::{Game, Kind};
use anyhow::{Context, Result};
use std::fs;
use std::path::Path;

const RELUXE: &str = "user/reluxe/save/save_0/rp_savedata.dat";
/// Where the files start in there, how long each is, and how much of that its checksum is about.
const START: usize = 0x10;
const LONG: usize = 0x208;
const SUMMED: usize = 0x204;
/// Mario's three files, then Luigi's.
const FILES: usize = 6;

/// How many files of its save were put right.
pub fn before_start(g: &Game, dir: &Path) -> Result<usize> {
    let p = dir.join(RELUXE);
    if g.kind != Kind::Recomp || !p.is_file() {
        return Ok(0);
    }
    let mut b = fs::read(&p).with_context(|| format!("reading {}", p.display()))?;
    let n = empty_the_broken(&mut b);
    if n > 0 {
        let part = p.with_extension("dat.steam-fan-part");
        fs::write(&part, &b).and_then(|_| fs::rename(&part, &p)).with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(n)
}

fn empty_the_broken(b: &mut [u8]) -> usize {
    if !b.starts_with(b"RPSD") || b.len() < START + LONG * FILES {
        return 0;
    }
    let sum = |d: &[u8]| crc32fast::hash(d).to_be_bytes();
    let mut n = 0;
    for f in b[START..START + LONG * FILES].chunks_exact_mut(LONG) {
        // nowhere on the map, and everybody still has the five lives of a new game
        let nowhere = f[6..10] == [0xff; 4] && f[12..17] == [5; 5];
        if nowhere && sum(&f[..SUMMED]) == f[SUMMED..] {
            f[..SUMMED].fill(0);
            let empty = sum(&f[..SUMMED]);
            f[SUMMED..].copy_from_slice(&empty);
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A save with these files: where on the map, and the lives.
    fn save(files: &[Option<([u8; 4], u8)>]) -> Vec<u8> {
        let mut b = b"RPSD".to_vec();
        b.resize(START + LONG * 12 + 100, 0);
        for i in 0..12 {
            let f = &mut b[START + LONG * i..START + LONG * (i + 1)];
            if let Some(Some((at, lives))) = files.get(i) {
                f[0] = 1;
                f[6..10].copy_from_slice(at);
                f[12..17].fill(5);
                f[12] = *lives;
            }
            let sum = crc32fast::hash(&f[..SUMMED]).to_be_bytes();
            f[SUMMED..].copy_from_slice(&sum);
        }
        b
    }

    #[test]
    fn only_a_blank_game_is_emptied() {
        const NOWHERE: [u8; 4] = [0xff; 4];
        const MAP: [u8; 4] = [1, 0, 0, 10];
        let was = save(&[Some((NOWHERE, 5)), Some((MAP, 8)), None, Some((MAP, 5)), Some((NOWHERE, 9))]);
        let mut b = was.clone();
        assert_eq!(empty_the_broken(&mut b), 1);
        assert_eq!(b, save(&[None, Some((MAP, 8)), None, Some((MAP, 5)), Some((NOWHERE, 9))]), "the others stay as they were");
        assert_eq!(empty_the_broken(&mut b), 0);
        // damaged, or something else: not touched
        let mut odd = was.clone();
        odd[START + 0x100] ^= 1;
        assert_eq!(empty_the_broken(&mut odd), 0);
        assert_eq!(empty_the_broken(&mut was[..600].to_vec()), 0);
        assert_eq!(empty_the_broken(&mut b"something else".to_vec()), 0);
    }

    #[test]
    fn the_games_own_save_is_put_right() {
        let t = tempfile::tempdir().unwrap();
        let mut g = Game {
            id: "recomp:Mario/U".into(), kind: Kind::Recomp, rel: "Mario/U".into(), system: String::new(), name: "U".into(), version: String::new(), group: "Mario".into(),
            program: "reluxe.exe".into(), platform: crate::shelf::Platform::Windows, appid: 0, buildid: String::new(), installdir: String::new(), size: 0, built: 0, packed: false,
        };
        assert_eq!(before_start(&g, t.path()).unwrap(), 0, "no save yet");
        let p = t.path().join(RELUXE);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, save(&[Some(([0xff; 4], 5))])).unwrap();
        g.kind = Kind::Fan;
        assert_eq!(before_start(&g, t.path()).unwrap(), 0);
        g.kind = Kind::Recomp;
        assert_eq!(before_start(&g, t.path()).unwrap(), 1);
        assert!(fs::read(&p).unwrap() == save(&[]));
        assert_eq!(fs::read_dir(p.parent().unwrap()).unwrap().count(), 1, "nothing left beside it");
        // the real ones, where they are (not in the repository)
        let Some(dir) = std::env::var_os("STEAM_FAN_RELUXE_SAVES") else { return };
        for (name, broken) in [("broken.dat", 1), ("broken2.dat", 1), ("played.dat", 0), ("empty.dat", 0)] {
            let was = fs::read(Path::new(&dir).join(name)).unwrap();
            let mut b = was.clone();
            assert_eq!(empty_the_broken(&mut b), broken, "{name}");
            assert_eq!(b == was, broken == 0, "{name}");
        }
    }
}
