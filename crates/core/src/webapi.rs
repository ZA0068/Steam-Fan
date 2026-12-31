//! Steam Web API: the list of games you own (needs a free API key, see
//! <https://steamcommunity.com/dev/apikey>, and your 64-bit Steam id).

use anyhow::{bail, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Owned {
    pub appid: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub playtime_forever: u64,
}

pub fn owned_games(key: &str, steam_id: &str) -> Result<Vec<Owned>> {
    if key.is_empty() || steam_id.is_empty() {
        bail!("set your Steam API key and Steam id in the settings");
    }
    #[derive(Deserialize)]
    struct Resp {
        response: Inner,
    }
    #[derive(Deserialize)]
    struct Inner {
        #[serde(default)]
        games: Vec<Owned>,
    }
    let base = std::env::var("STEAM_FAN_STEAM_API").unwrap_or_else(|_| "https://api.steampowered.com".into());
    let r: Resp = ureq::get(&format!("{base}/IPlayerService/GetOwnedGames/v1/"))
        .query("key", key)
        .query("steamid", steam_id)
        .query("include_appinfo", "1")
        .query("include_played_free_games", "1")
        .timeout(std::time::Duration::from_secs(20))
        .call()
        .map_err(|e| match e {
            // (never the error itself: its text has the address, and the key is in it)
            ureq::Error::Status(401 | 403, _) => anyhow::anyhow!("Steam doesn't accept this key"),
            ureq::Error::Status(400, _) => anyhow::anyhow!("Steam doesn't know this Steam id"),
            ureq::Error::Status(n, _) => anyhow::anyhow!("Steam answered with error {n}: try again later"),
            _ => anyhow::anyhow!("Steam's server can't be reached"),
        })?
        .into_json()?;
    let mut g = r.response.games;
    g.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    /// The key is tried with what Steam answers; what goes wrong is said without the key in it.
    #[test]
    fn a_key_is_tried() {
        let _env = crate::env_lock();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        std::env::set_var("STEAM_FAN_STEAM_API", format!("http://{}", l.local_addr().unwrap()));
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut ask = String::new();
                r.read_line(&mut ask).unwrap();
                let mut line = String::new();
                while r.read_line(&mut line).unwrap_or(0) > 2 {
                    line.clear();
                }
                let (code, body) = if ask.contains("key=mine") {
                    ("200 OK", r#"{"response":{"game_count":2,"games":[{"appid":620,"name":"Portal 2"},{"appid":400,"name":"Portal"}]}}"#)
                } else if ask.contains("key=empty") {
                    ("200 OK", r#"{"response":{}}"#)
                } else {
                    ("401 Unauthorized", "")
                };
                let mut c = c;
                let _ = write!(c, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let names: Vec<String> = owned_games("mine", "7").unwrap().into_iter().map(|g| g.name).collect();
        assert_eq!(names, ["Portal", "Portal 2"]);
        assert!(owned_games("empty", "7").unwrap().is_empty());
        let e = format!("{:#}", owned_games("SECRET", "7").unwrap_err());
        assert!(e.contains("doesn't accept") && !e.contains("SECRET"), "{e}");
        assert!(owned_games("", "7").is_err());
        std::env::remove_var("STEAM_FAN_STEAM_API");
    }
}
