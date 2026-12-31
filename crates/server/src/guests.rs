//! What a PC paired with the guest code may ask for: the games, to download and play them.
//!
//! It's a list of what's allowed, so whatever the server learns to do later is closed to guests
//! until it's added here. All of it only reads:
//! * the library with its pictures, a game's files, its mods, updates and DLC
//! * the emulators, with the files they need to start games (`system_files`)
//!
//! Nobody's saves go to a guest, and a guest's saves don't come here: they stay on its own PC.
//! Steam games aren't there for guests, unless that's turned on (`auth::Guests::steam`).

use crate::auth::Guests;
use axum::http::Method;
use steam_fan_core::{emulators, kept, system_files, Config, Game, Kind};

/// A request came from a guest: some answers are shorter for it.
#[derive(Clone, Copy)]
pub struct Guest {
    pub steam: bool,
}

/// Only read, never changed.
const READ: &[&str] = &["/snapshot", "/manifest", "/file", "/art", "/mods", "/mods/notes", "/extras", "/recomp", "/game-update", "/emulators", "/emulator-system", "/saves", "/save"];

pub const NO: &str = "this PC is a guest: it can download and play games, but not change anything on the shelf";
const NO_STEAM: &str = "Steam games aren't shared with guests: Steam does that itself (Steam Families)";

/// May a guest ask this? `path` as the routes have it, `id` from the query.
pub fn may(g: &Guests, method: &Method, path: &str, id: &str) -> Result<Guest, &'static str> {
    let path = path.strip_prefix("/api").unwrap_or(path);
    if method != Method::GET || !READ.contains(&path) || id.starts_with(kept::REMOTE) {
        return Err(NO);
    }
    if !g.steam && is_steam(id) {
        return Err(NO_STEAM);
    }
    Ok(Guest { steam: g.steam })
}

fn is_steam(id: &str) -> bool {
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
        for (path, id) in [("/snapshot", ""), ("/manifest", "fan:Sonic/SRB2"), ("/file", "recomp:Peach"), ("/api/file", "rom:SWITCH/Mario"), ("/art", "nonsteam:a/b"), ("/manifest", "emu:ryujinx:windows"), ("/manifest", "extra:WIIU/x")] {
            assert!(may(&g, &Method::GET, path, id).is_ok(), "{path} {id}");
        }
        // everything that changes something, also where reading is fine
        for path in ["/file", "/art", "/save", "/mods", "/recomp", "/game-update", "/emulator-system", "/folders/delete", "/trash/delete", "/server-update", "/info"] {
            for m in [Method::POST, Method::PUT, Method::DELETE, Method::PATCH] {
                assert_eq!(may(&g, &m, path, "fan:a").err(), Some(NO), "{m} {path}");
            }
        }
        // what's none of its business, and what doesn't exist yet
        for path in ["/guests", "/devices", "/trash", "/save-history", "/kept", "/kept/files", "/jobs", "/library", "/folders/left", "/page-images", "/something-new", "/file/../trash", ""] {
            assert_eq!(may(&g, &Method::GET, path, "").err(), Some(NO), "{path}");
        }
        assert_eq!(may(&g, &Method::GET, "/file", "kept:fan:a").err(), Some(NO));
    }

    #[test]
    fn steam_games_only_when_turned_on() {
        let steam = |steam| may(&Guests { steam, ..Default::default() }, &Method::GET, "/file", "steam:220");
        assert_eq!(steam(false).err(), Some(NO_STEAM));
        assert!(steam(true).is_ok());
    }
}
