//! GameBanana: mod, WIP and tool pages like `https://gamebanana.com/mods/548177`.
//!
//! GameBanana's pages are built in the browser, so their HTML only holds a small preview and
//! the site's own icons. Its API has everything:
//!
//! `GET apiv11/<Model>/<id>/ProfilePage` gives
//! * `_aPreviewMedia._aImages`: the screenshots, full size at `_sBaseUrl/_sFile`;
//! * `_aFiles`: the downloadable files (`_sDownloadUrl` is `gamebanana.com/dl/<file id>`,
//!   which leads to the file itself). The newest one is downloaded; its id is the update
//!   stamp, so a new upload is noticed.
//!
//! Older uploads (`_aArchivedFiles`) are left alone.

use anyhow::{bail, Context, Result};
use serde_json::Value;

const API: &str = "https://gamebanana.com/apiv11";
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) Steam-Fan/0.1";

/// The kind of page and its number: `gamebanana.com/mods/548177` → ("Mod", 548177).
/// `gamebanana.com/mods/download/548177` works too.
pub fn item_of(url: &str) -> Option<(&'static str, u64)> {
    let low = url.to_lowercase();
    let after = low.split("//").nth(1).unwrap_or(&low);
    let mut parts = after.split(['/', '?', '#']).filter(|p| !p.is_empty());
    let host = parts.next()?;
    if !(host == "gamebanana.com" || host.ends_with(".gamebanana.com")) {
        return None;
    }
    let section = parts.next()?;
    let model = match section {
        "mods" => "Mod",
        "wips" => "Wip",
        "tools" => "Tool",
        "sounds" => "Sound",
        "sprays" => "Spray",
        "maps" => "Map",
        "skins" => "Skin",
        "gamefiles" => "Gamefile",
        _ => return None,
    };
    let id = parts.find_map(|p| p.parse::<u64>().ok())?;
    Some((model, id))
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub id: u64,
    pub name: String,
    pub size: u64,
    pub url: String,
    /// When it was uploaded (Unix seconds).
    pub added: i64,
}

impl File {
    /// What changes when the author uploads a new file.
    pub fn stamp(&self) -> String {
        format!("gamebanana file {} | {} | {}", self.id, self.name, self.size)
    }
}

fn num(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(|x| x.as_i64().or_else(|| x.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0)
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

/// A page's details from GameBanana's API.
pub fn profile(model: &str, id: u64) -> Result<Value> {
    let url = format!("{API}/{model}/{id}/ProfilePage");
    let r = ureq::get(&url).set("User-Agent", UA).set("Accept", "application/json").timeout(std::time::Duration::from_secs(20)).call();
    let r = match r {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => bail!("GameBanana doesn't know this page (removed, private, or the link is wrong)"),
        Err(e) => return Err(crate::source::net_error(&url, e)),
    };
    let v: Value = serde_json::from_reader(r.into_reader()).context("GameBanana answered with something that isn't JSON")?;
    if let Some(e) = v.get("_sErrorMessage").and_then(|e| e.as_str()) {
        bail!("GameBanana: {e}");
    }
    Ok(v)
}

/// The file to download: the newest upload. Of files uploaded together, one with a
/// Windows program in it (GameBanana's own check lists it) comes first.
pub fn newest_file(page: &Value) -> Result<File> {
    let files = page.get("_aFiles").and_then(|f| f.as_array()).cloned().unwrap_or_default();
    let has_exe = |f: &Value| f.pointer("/_aAnalysisWarnings/contains_exe").and_then(|x| x.as_array()).map_or(false, |a| !a.is_empty());
    let best = files.iter().filter(|f| !text(f, "_sDownloadUrl").is_empty()).max_by_key(|f| (num(f, "_tsDateAdded"), has_exe(f), num(f, "_idRow")));
    let Some(f) = best else {
        bail!("this GameBanana page has no files to download");
    };
    Ok(File {
        id: num(f, "_idRow") as u64,
        name: text(f, "_sFile").replace('/', "-"),
        size: num(f, "_nFilesize") as u64,
        url: text(f, "_sDownloadUrl").to_string(),
        added: num(f, "_tsDateAdded"),
    })
}

/// Full-size screenshots of a page, in GameBanana's order.
pub fn images_of(page: &Value) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for i in page.pointer("/_aPreviewMedia/_aImages").and_then(|a| a.as_array()).into_iter().flatten() {
        let (base, file) = (text(i, "_sBaseUrl").trim_end_matches('/'), text(i, "_sFile"));
        if base.starts_with("http") && !file.is_empty() {
            let u = format!("{base}/{file}");
            if !out.contains(&u) {
                out.push(u);
            }
        }
    }
    out
}

/// Screenshots of a GameBanana page.
pub fn images(model: &str, id: u64) -> Result<Vec<String>> {
    let v = profile(model, id)?;
    let out = images_of(&v);
    if out.is_empty() {
        bail!("this GameBanana page has no screenshots");
    }
    Ok(out)
}

/// Resolve a page to its newest file.
pub fn resolve(model: &str, id: u64) -> Result<File> {
    newest_file(&profile(model, id)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_from_links() {
        assert_eq!(item_of("https://gamebanana.com/mods/548177"), Some(("Mod", 548177)));
        assert_eq!(item_of("https://gamebanana.com/mods/download/548177#FileInfo_1699200"), Some(("Mod", 548177)));
        assert_eq!(item_of("https://www.gamebanana.com/wips/12?x=1"), Some(("Wip", 12)));
        assert_eq!(item_of("https://gamebanana.com/games/6027"), None, "a game's page lists mods, it isn't one");
        assert_eq!(item_of("https://gamebanana.com/dl/1699200"), None, "a file link is a plain download");
        assert_eq!(item_of("https://example.com/mods/5"), None);
    }

    /// Cut down from the live reply for Poker Boll (2026-11-29).
    fn poker_boll() -> Value {
        serde_json::json!({
            "_idRow": 548177, "_sName": "Poker Boll (Source Mod) [Cancelled]",
            "_aPreviewMedia": { "_aImages": [
                { "_sType": "screenshot", "_sBaseUrl": "https://images.gamebanana.com/img/ss/mods", "_sFile": "670acc899ae02.jpg", "_sFile100": "100-90_670acc899ae02.jpg" },
                { "_sType": "screenshot", "_sBaseUrl": "https://images.gamebanana.com/img/ss/mods", "_sFile": "670acccdc8d27.jpg" }
            ]},
            "_aFiles": [{ "_idRow": 1699200, "_sFile": "poker_boll_final_ver.zip", "_nFilesize": 183630562, "_tsDateAdded": 1778518449,
                "_sDownloadUrl": "https://gamebanana.com/dl/1699200", "_aAnalysisWarnings": { "contains_exe": ["Poker Boll/Poker Boll.exe"] } }],
            "_aArchivedFiles": [{ "_idRow": 1298112, "_sFile": "poker_boll_1_0.rar", "_tsDateAdded": 1728761200, "_sDownloadUrl": "https://gamebanana.com/dl/1298112" }]
        })
    }

    #[test]
    fn newest_file_and_full_size_pictures() {
        let p = poker_boll();
        let f = newest_file(&p).unwrap();
        assert_eq!((f.id, f.name.as_str(), f.size, f.url.as_str()), (1699200, "poker_boll_final_ver.zip", 183630562, "https://gamebanana.com/dl/1699200"));
        assert_eq!(f.stamp(), "gamebanana file 1699200 | poker_boll_final_ver.zip | 183630562");
        assert_eq!(images_of(&p), ["https://images.gamebanana.com/img/ss/mods/670acc899ae02.jpg", "https://images.gamebanana.com/img/ss/mods/670acccdc8d27.jpg"]);
        // two files at once: the one with the program
        let two = serde_json::json!({ "_aFiles": [
            { "_idRow": 2, "_sFile": "game.exe.zip", "_tsDateAdded": 10, "_sDownloadUrl": "https://gamebanana.com/dl/2", "_aAnalysisWarnings": { "contains_exe": ["x.exe"] } },
            { "_idRow": 3, "_sFile": "source.zip", "_tsDateAdded": 10, "_sDownloadUrl": "https://gamebanana.com/dl/3" },
            { "_idRow": 1, "_sFile": "old.zip", "_tsDateAdded": 5, "_sDownloadUrl": "https://gamebanana.com/dl/1" }
        ]});
        assert_eq!(newest_file(&two).unwrap().id, 2);
        assert!(newest_file(&serde_json::json!({})).unwrap_err().to_string().contains("no files"));
    }
}
