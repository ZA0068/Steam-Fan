//! What Steam itself has for its games: their covers, banners and logos, and the text of their
//! store page. Shown for a Steam game wherever nothing was chosen by hand.
//!
//! The pictures are the ones Steam keeps on this PC (`appcache/librarycache`), so they're there
//! at once, also without internet. The text comes from the game's public store page, asked once
//! and kept (`~/.local/share/steam-fan/steam-store/<app id>/`), together with a sharper cover and
//! whatever Steam has no picture of here. Nothing of this goes to the shelf or into Steam: every
//! PC with Steam has it already.

use crate::artwork::{self, Art, Info};
use crate::config::Config;
use anyhow::{bail, Context, Result};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const STORE: &str = "https://store.steampowered.com";
const PICTURES: &str = "https://shared.steamstatic.com/store_item_assets/steam/apps";
const INFO: &str = "info.toml";
/// Asked again after this long: a store page seldom changes.
const KEEP: Duration = Duration::from_secs(60 * 24 * 3600);
/// The pictures shown of a Steam game.
const ARTS: [Art; 3] = [Art::Cover, Art::Hero, Art::Logo];

/// Tests ask a server of their own for both.
fn base(real: &str) -> String {
    #[cfg(test)]
    if let Ok(u) = std::env::var("SF_TEST_STEAM") {
        return u;
    }
    real.into()
}

/// The app id in a Steam game's id (`steam:620`); None: another kind of game.
pub fn appid(id: &str) -> Option<u32> {
    id.strip_prefix("steam:")?.parse().ok()
}

fn dir(appid: u32) -> PathBuf {
    crate::config::data_dir().join("steam-store").join(appid.to_string())
}

/// Where Steam keeps the pictures of its library. Only ever read.
pub fn steams_own(cfg: &Config) -> PathBuf {
    cfg.steam_root().join("appcache/librarycache")
}

/// The names Steam gives them.
fn names(art: Art) -> &'static [&'static str] {
    match art {
        Art::Cover => &["library_600x900.jpg", "library_capsule.jpg"],
        Art::Hero => &["library_hero.jpg"],
        Art::Logo => &["logo.png"],
        Art::Icon | Art::Wide => &[],
    }
}

/// Every file Steam has for a game, newest first. Newer ones lie in a folder named by their
/// checksum, and one that was replaced can still be there beside the new one.
fn in_steam(cfg: &Config, appid: u32) -> Vec<PathBuf> {
    let files = |d: &Path| -> Vec<fs::DirEntry> { fs::read_dir(d).map(|r| r.flatten().collect()).unwrap_or_default() };
    let mut found = vec![];
    for e in files(&steams_own(cfg).join(appid.to_string())) {
        if e.path().is_dir() {
            found.extend(files(&e.path()));
        } else {
            found.push(e);
        }
    }
    let mut found: Vec<_> = found.into_iter().map(|e| (e.metadata().and_then(|m| m.modified()).ok(), e.path())).collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, p)| p).collect()
}

fn named(files: &[PathBuf], art: Art) -> Option<&PathBuf> {
    files.iter().find(|p| p.file_name().is_some_and(|n| names(art).iter().any(|w| n == *w)))
}

/// The pictures there are of a Steam game on this PC: fetched ones first, then Steam's. No network.
pub fn pictures(cfg: &Config, appid: u32) -> Vec<(Art, PathBuf)> {
    let (own, steam) = (artwork::pictures_in(&dir(appid)), in_steam(cfg, appid));
    ARTS.into_iter().filter_map(|a| Some((a, artwork::pick(&own, &[a.name()]).or_else(|| named(&steam, a).cloned())?))).collect()
}

pub fn picture(cfg: &Config, appid: u32, art: Art) -> Option<PathBuf> {
    pictures(cfg, appid).into_iter().find(|(a, _)| *a == art).map(|(_, p)| p)
}

/// The text of the game's store page, as kept on this PC (empty: none, or not asked yet).
pub fn info(appid: u32) -> Info {
    fs::read_to_string(dir(appid).join(INFO)).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
}

/// Should the store be asked about this game: never asked, or long ago?
pub fn due(appid: u32) -> bool {
    match fs::metadata(dir(appid).join(INFO)).and_then(|m| m.modified()) {
        Ok(t) => t.elapsed().is_ok_and(|e| e > KEEP),
        Err(_) => true,
    }
}

/// What's shown: a game's own text, and the store's where it has none.
pub fn filled(own: &Info, store: &Info) -> Info {
    let or = |a: &String, b: &String| if a.trim().is_empty() { b.clone() } else { a.clone() };
    Info {
        description: or(&own.description, &store.description),
        developer: or(&own.developer, &store.developer),
        released: or(&own.released, &store.released),
        page: or(&own.page, &store.page),
        ..own.clone()
    }
}

/// The other way round: of the text that was shown and maybe edited, only what differs from the
/// store's is the game's own. The rest keeps following the store.
pub fn only_own(shown: &Info, store: &Info) -> Info {
    let own = |a: &String, b: &String| if a.trim() == b.trim() { String::new() } else { a.trim().to_string() };
    Info {
        description: own(&shown.description, &store.description),
        developer: own(&shown.developer, &store.developer),
        released: own(&shown.released, &store.released),
        page: own(&shown.page, &store.page),
        ..shown.clone()
    }
}

/// None: it isn't there (404).
fn get(url: &str) -> Result<Option<Vec<u8>>> {
    let r = match ureq::get(url).timeout(Duration::from_secs(30)).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(ureq::Error::Status(403 | 429, _)) => bail!("Steam's store was asked too often: it goes on later"),
        Err(ureq::Error::Status(code, _)) => bail!("Steam's store has a problem ({code})"),
        Err(e) => return Err(crate::source::net_error(url, e)),
    };
    let mut buf = Vec::new();
    r.into_reader().take(40 << 20).read_to_end(&mut buf)?;
    Ok(Some(buf))
}

/// Ask the store about a game: its text, a sharp cover, and the pictures Steam doesn't have here.
/// Kept on this PC. A game without a store page (any more) counts as asked too. When the store
/// can't be reached: an error, and it's still `due`. Returns whether anything shown changed.
pub fn fetch(cfg: &Config, appid: u32) -> Result<bool> {
    let page = get(&format!("{}/api/appdetails?appids={appid}&l=english", base(STORE)))?.context("Steam's store didn't answer")?;
    let text = read_page(&page, appid)?;

    let d = dir(appid);
    fs::create_dir_all(&d)?;
    let steam = in_steam(cfg, appid);
    let mut changed = false;
    for art in ARTS {
        let here = named(&steam, art).and_then(|p| p.strip_prefix(steams_own(cfg)).ok()).map(|p| p.to_string_lossy().replace('\\', "/"));
        let mut from = vec![];
        if art == Art::Cover {
            // Steam's own copy is 300 pixels wide; there's one of 600 beside it
            from.extend(here.iter().map(|p| p.replace(".jpg", "_2x.jpg")));
            from.push(format!("{appid}/library_600x900_2x.jpg"));
        }
        if here.is_none() {
            from.push(format!("{appid}/{}", names(art)[0]));
        }
        let mut got = None;
        for f in from {
            // (an answer that isn't a picture: the next)
            got = get(&format!("{}/{f}", base(PICTURES)))?.and_then(|b| artwork::steam_picture(&b).ok());
            if got.is_some() {
                break;
            }
        }
        let old = artwork::pick_in(&d, art);
        match got {
            Some((bytes, _)) if old.as_ref().and_then(|p| fs::read(p).ok()).as_ref() == Some(&bytes) => {}
            Some((bytes, ext)) => {
                let p = d.join(format!("{}.{ext}", art.name()));
                if let Some(o) = old.filter(|o| *o != p) {
                    let _ = fs::remove_file(o);
                }
                put(&p, &bytes)?;
                artwork::forget_views(&d, art.name());
                changed = true;
            }
            // not there any more: Steam's own is shown
            None => {
                if let Some(o) = old {
                    let _ = fs::remove_file(o);
                    changed = true;
                }
            }
        }
    }
    changed |= text != info(appid);
    // last: with this there, the game counts as asked
    put(&d.join(INFO), toml::to_string_pretty(&text)?.as_bytes())?;
    Ok(changed)
}

/// Written beside it, then renamed: it's never read half written.
fn put(p: &Path, bytes: &[u8]) -> Result<()> {
    let part = p.with_extension(format!("part{}", std::process::id()));
    fs::write(&part, bytes)?;
    fs::rename(&part, p).with_context(|| format!("cannot write {}", p.display()))
}

/// The store's answer about a game. Empty: it has no page (any more).
fn read_page(answer: &[u8], appid: u32) -> Result<Info> {
    let v: serde_json::Value = serde_json::from_slice(answer).context("Steam's store sent something else than expected")?;
    // (asked too often, it answers just `null`)
    let game = v.get(appid.to_string()).context("Steam's store sent nothing about this game")?;
    if game["success"] != true {
        return Ok(Info::default());
    }
    let d = &game["data"];
    let list = |k: &str| d[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(plain).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    Ok(Info {
        description: plain(d["short_description"].as_str().unwrap_or("")),
        developer: list("developers"),
        released: plain(d["release_date"]["date"].as_str().unwrap_or("")),
        page: format!("{STORE}/app/{appid}/"),
        ..Default::default()
    })
}

/// Text of a web page as plain text: no tags, and `&amp;` and the like as the letters they stand for.
fn plain(s: &str) -> String {
    use std::sync::LazyLock;
    static BREAK: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)<br\s*/?>|</p>").unwrap());
    static TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"</?[A-Za-z][^>]*>").unwrap());
    static CODE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"&(#[0-9]+|#[xX][0-9a-fA-F]+|[a-z]+);").unwrap());
    let s = BREAK.replace_all(s, "\n");
    let s = TAG.replace_all(&s, "");
    let s = CODE.replace_all(&s, |c: &regex::Captures| {
        let num = |n: &str, base| u32::from_str_radix(n, base).ok().and_then(char::from_u32).map(String::from);
        match &c[1] {
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" => Some("'".into()),
            "nbsp" => Some(" ".into()),
            n => match n.strip_prefix(['#']) {
                Some(h) if h.starts_with(['x', 'X']) => num(&h[1..], 16),
                Some(d) => num(d, 10),
                None => None,
            },
        }
        .unwrap_or_else(|| c[0].to_string())
    });
    s.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    fn jpg(color: u8, w: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(w, w * 3 / 2, image::Rgb([color, 20, 30])).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_store_page_as_text() {
        assert_eq!(plain("Runners &amp; \"couriers\"&quot; &#39;x&#x27; &unknown; a &lt; b"), "Runners & \"couriers\"\" 'x' &unknown; a < b");
        assert_eq!(plain(" One<br />Two <strong>three</strong> 1 < 2 "), "One\nTwo three 1 < 2");
        assert_eq!(plain("&amp;lt;"), "&lt;", "only once");
        assert_eq!(appid("steam:620"), Some(620));
        assert_eq!(appid("fan:Sonic/World"), None);
        assert!(read_page(b"null", 1).is_err(), "asked too often: not the same as no page");
        assert!(read_page(b"<html>", 1).is_err());
        assert_eq!(read_page(br#"{"1":{"success":false}}"#, 1).unwrap(), Info::default());
    }

    #[test]
    fn own_text_wins_and_the_rest_follows_the_store() {
        let store = Info { description: "Steam's".into(), developer: "Valve".into(), page: "https://x/".into(), ..Default::default() };
        let own = Info { description: "Mine".into(), tags: vec!["Favourites".into()], ..Default::default() };
        let shown = filled(&own, &store);
        assert_eq!((&shown.description[..], &shown.developer[..], &shown.tags[..]), ("Mine", "Valve", &["Favourites".to_string()][..]));
        // saved as it's shown: only what's different is its own
        assert_eq!(only_own(&shown, &store), own);
        // emptied, or the store's text typed in again: the store's again
        assert_eq!(only_own(&Info { description: " Steam's ".into(), ..Default::default() }, &store), Info::default());
        assert_eq!(filled(&Info::default(), &store), store);
    }

    #[test]
    fn steams_pictures_and_text() {
        let _env = crate::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
        let cfg = Config { steam_root: t.path().join("steam").to_string_lossy().into(), ..Default::default() };

        // a store of its own: path -> answer
        let site: Arc<Mutex<std::collections::HashMap<String, (u16, Vec<u8>)>>> = Default::default();
        let asked: Arc<Mutex<Vec<String>>> = Default::default();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        std::env::set_var("SF_TEST_STEAM", format!("http://{}", l.local_addr().unwrap()));
        let (s, a) = (site.clone(), asked.clone());
        std::thread::spawn(move || {
            use std::io::BufRead;
            for c in l.incoming().flatten() {
                let mut r = std::io::BufReader::new(&c);
                let mut first = String::new();
                r.read_line(&mut first).unwrap();
                let mut line = String::new();
                while r.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let path = first.split(' ').nth(1).unwrap_or("").to_string();
                let (code, body) = s.lock().unwrap().get(&path).cloned().unwrap_or((404, vec![]));
                a.lock().unwrap().push(path);
                let _ = write!(&c, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = (&c).write_all(&body);
            }
        });
        let serve = |p: &str, code: u16, b: &[u8]| {
            site.lock().unwrap().insert(p.to_string(), (code, b.to_vec()));
        };
        let asks = || std::mem::take(&mut *asked.lock().unwrap());
        let api = |id: u32| format!("/api/appdetails?appids={id}&l=english");

        // Steam's own pictures: at once, without asking anybody; of two covers the newer one
        let lib = steams_own(&cfg).join("10");
        for (f, color, age) in [("aa/library_600x900.jpg", 1, 100), ("bb/library_capsule.jpg", 2, 50), ("library_hero.jpg", 3, 100)] {
            let p = lib.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, jpg(color, 20)).unwrap();
            fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(age)).unwrap();
        }
        assert_eq!(picture(&cfg, 10, Art::Cover).unwrap(), lib.join("bb/library_capsule.jpg"));
        assert_eq!(picture(&cfg, 10, Art::Hero).unwrap(), lib.join("library_hero.jpg"));
        assert!(picture(&cfg, 10, Art::Logo).is_none() && pictures(&cfg, 11).is_empty());
        assert!(due(10) && asks().is_empty());

        // the store is broken or doesn't let itself be asked: nothing is kept, asked again later
        serve(&api(10), 500, b"");
        assert!(fetch(&cfg, 10).is_err() && due(10));
        serve(&api(10), 200, b"null");
        assert!(fetch(&cfg, 10).is_err() && due(10));

        // its text, a sharper cover of the very picture Steam shows, and the logo that was missing
        let page = |text: &str| format!(r#"{{"10":{{"success":true,"data":{{"short_description":"{text}","developers":["A","B &amp; C"],"release_date":{{"date":"14 Jan, 2009"}}}}}}}}"#);
        serve(&api(10), 200, page("Run &amp; jump").as_bytes());
        serve("/10/bb/library_capsule_2x.jpg", 200, &jpg(4, 40));
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 4, image::Rgba([1, 2, 3, 0])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        serve("/10/logo.png", 200, &png.into_inner());
        asks();
        assert!(fetch(&cfg, 10).unwrap());
        assert_eq!(asks(), [api(10), "/10/bb/library_capsule_2x.jpg".into(), "/10/logo.png".into()], "the banner is Steam's");
        let i = info(10);
        assert_eq!((&i.description[..], &i.developer[..], &i.released[..]), ("Run & jump", "A, B & C", "14 Jan, 2009"));
        assert_eq!(i.page, "https://store.steampowered.com/app/10/");
        assert_eq!(fs::read(picture(&cfg, 10, Art::Cover).unwrap()).unwrap(), jpg(4, 40));
        assert!(picture(&cfg, 10, Art::Logo).unwrap().ends_with("steam-store/10/logo.png"));
        assert!(!due(10));
        // the same again: nothing changed; Steam's folder is as it was
        assert!(!fetch(&cfg, 10).unwrap());
        assert_eq!(walkdir::WalkDir::new(&lib).into_iter().flatten().filter(|e| e.file_type().is_file()).count(), 3);
        // another text, and the sharp cover is gone: Steam's own again
        serve(&api(10), 200, page("Newer").as_bytes());
        serve("/10/bb/library_capsule_2x.jpg", 404, b"");
        assert!(fetch(&cfg, 10).unwrap());
        assert_eq!((&info(10).description[..], picture(&cfg, 10, Art::Cover).unwrap()), ("Newer", lib.join("bb/library_capsule.jpg")));

        // a game without a store page, and no pictures anywhere: asked, and not again soon
        serve(&api(11), 200, br#"{"11":{"success":false}}"#);
        assert!(!fetch(&cfg, 11).unwrap());
        assert!(!due(11) && info(11) == Info::default() && pictures(&cfg, 11).is_empty());
        // long ago: asked again
        let f = fs::File::options().write(true).open(dir(11).join(INFO)).unwrap();
        f.set_modified(std::time::SystemTime::now() - KEEP - Duration::from_secs(60)).unwrap();
        assert!(due(11));

        // Steam isn't on this PC: the plain cover will do when there's no sharp one
        serve(&api(12), 200, br#"{"12":{"success":true,"data":{}}}"#);
        serve("/12/library_600x900.jpg", 200, &jpg(5, 20));
        serve("/12/library_hero.jpg", 200, b"<html>not a picture</html>");
        assert!(fetch(&cfg, 12).unwrap());
        assert_eq!(pictures(&cfg, 12).iter().map(|(a, _)| *a).collect::<Vec<_>>(), [Art::Cover]);

        for v in ["XDG_DATA_HOME", "SF_TEST_STEAM"] {
            std::env::remove_var(v);
        }
    }
}
