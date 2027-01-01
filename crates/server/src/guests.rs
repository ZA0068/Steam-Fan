//! What a PC paired with the guest code may ask for: the games, to download and play them.
//!
//! It's a list of what's allowed, so whatever the server learns to do later is closed to guests
//! until it's added here. All of it only reads:
//! * the library with its pictures, a game's files, its mods, updates and DLC, its extras
//! * the emulators, with the files they need to start games (`system_files`)
//!
//! Nobody's saves go to a guest, also not those in a game's own folder (`owners`), and a guest's
//! saves don't come here: they stay on its own PC.
//! Steam games aren't there for guests, unless that's turned on (`auth::Guests::steam`).

use crate::auth::Guests;
use axum::http::Method;
use steam_fan_core::{emulators, kept, saves, programs, system_files, Config, Game, Kind};

/// A request came from a guest: some answers are shorter for it.
#[derive(Clone, Copy)]
pub struct Guest {
    pub steam: bool,
}

/// Only read, never changed.
const READ: &[&str] = &["/snapshot", "/manifest", "/file", "/art", "/mods", "/mods/notes", "/extras", "/recomp", "/programs", "/game-update", "/kept", "/kept/files", "/emulators", "/emulator-system", "/saves", "/save"];

pub const NO: &str = "this PC is a guest: it can download and play games, but not change anything on the shelf";
const NO_STEAM: &str = "Steam games aren't shared with guests: Steam does that itself (Steam Families)";

/// May a guest ask this? `path` as the routes have it, `id` from the query.
pub fn may(g: &Guests, method: &Method, path: &str, id: &str) -> Result<Guest, &'static str> {
    let path = path.strip_prefix("/api").unwrap_or(path);
    if method != Method::GET || !READ.contains(&path) || (id.starts_with(kept::REMOTE) && path != "/file") {
        return Err(NO);
    }
    if !g.steam && is_steam(id) {
        return Err(NO_STEAM);
    }
    Ok(Guest { steam: g.steam })
}

fn is_steam(id: &str) -> bool {
    let id = id.strip_prefix(kept::REMOTE).unwrap_or(id);
    id.strip_prefix(Kind::Steam.prefix()).is_some_and(|r| r.starts_with(':'))
}

impl Guest {
    /// The games it sees.
    pub fn games(&self, mut games: Vec<Game>) -> Vec<Game> {
        games.retain(|g| self.steam || g.kind != Kind::Steam);
        games
    }

    /// Of everything that travels with saves, only what an emulator needs before games start.
    pub fn may_have(&self, cfg: &Config, id: &str, rel: &str) -> bool {
        emulators::parse_remote_id(id).is_some_and(|(emu, os)| system_files::is_one(cfg, emu, os, rel))
    }
}

/// Which files of a game's folder a guest doesn't get: its owner's saves.
pub fn owners(cfg: &Config, g: &Game) -> impl Fn(&str) -> bool {
    let dirs: Vec<_> = std::iter::once(g.shelf_path(cfg)).chain(programs::dirs(cfg, g).into_iter().map(|(_, d)| d)).collect();
    saves::owners(g, &dirs.iter().map(|d| d.as_path()).collect::<Vec<_>>())
}

/// Every game, or the ones a guest sees.
pub fn seen(guest: Option<Guest>, games: Vec<Game>) -> Vec<Game> {
    match guest {
        Some(g) => g.games(games),
        None => games,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guest_only_reads_games() {
        let g = Guests::default();
        for (path, id) in [("/snapshot", ""), ("/manifest", "fan:Sonic/SRB2"), ("/file", "recomp:Peach"), ("/api/file", "rom:SWITCH/Mario"), ("/art", "nonsteam:a/b"), ("/manifest", "emu:ryujinx:windows"), ("/manifest", "extra:WIIU/x"), ("/kept", "recomp:Peach"), ("/kept/files", "recomp:Peach"), ("/file", "kept:recomp:Peach")] {
            assert!(may(&g, &Method::GET, path, id).is_ok(), "{path} {id}");
        }
        // everything that changes something, also where reading is fine
        for path in ["/file", "/art", "/save", "/mods", "/kept", "/kept/files", "/recomp", "/programs", "/programs/remove", "/game-update", "/emulator-system", "/folders/delete", "/trash/delete", "/server-update", "/info"] {
            for m in [Method::POST, Method::PUT, Method::DELETE, Method::PATCH] {
                assert_eq!(may(&g, &m, path, "fan:a").err(), Some(NO), "{m} {path}");
            }
        }
        // what's none of its business, and what doesn't exist yet
        for path in ["/guests", "/devices", "/trash", "/save-history", "/kept/remove", "/kept/sort", "/jobs", "/library", "/folders/left", "/page-images", "/something-new", "/file/../trash", ""] {
            assert_eq!(may(&g, &Method::GET, path, "").err(), Some(NO), "{path}");
        }
        assert_eq!(may(&g, &Method::GET, "/manifest", "kept:fan:a").err(), Some(NO));
        assert_eq!(may(&g, &Method::GET, "/file", "kept:steam:220").err(), Some(NO_STEAM));
    }

    #[test]
    fn steam_games_only_when_turned_on() {
        let steam = |steam| may(&Guests { steam, ..Default::default() }, &Method::GET, "/file", "steam:220");
        assert_eq!(steam(false).err(), Some(NO_STEAM));
        assert!(steam(true).is_ok());
    }
}
