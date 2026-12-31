//! A guest (soft pairing) can do everything on its own PC, and nothing to the shelf: a real
//! server with a small shelf, and a PC paired with the guest code that changes all it can.
//! At the end the shelf is what it was, file by file.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};
use steam_fan_core::artwork::{self, Art, Shots};
use steam_fan_core::library::{self, Title};
use steam_fan_core::transfer::Cancel;
use steam_fan_core::{emulators, integrity, kept, mine, mods, remote, save_history, saves, trash, Config, Db, Game};

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn put(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// A save written at another moment than the one before it.
fn save(p: &Path, text: &str, ago: u64) {
    put(p, text);
    fs::File::options().write(true).open(p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(ago)).unwrap();
}

fn text(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|_| "-".into())
}

fn png(p: &Path, shade: u8) -> Vec<u8> {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    let bytes = picture(shade);
    fs::write(p, &bytes).unwrap();
    bytes
}

/// A 2×2 PNG of one shade, written by hand (stored, not compressed).
fn picture(shade: u8) -> Vec<u8> {
    let crc = |b: &[u8]| {
        let mut c = !0u32;
        for x in b {
            c ^= *x as u32;
            for _ in 0..8 {
                c = if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
            }
        }
        !c
    };
    let raw = [0, shade, shade, shade, shade, shade, shade, 0, shade, shade, shade, shade, shade, shade];
    let (mut a, mut b) = (1u32, 0u32);
    for x in raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    let mut z = vec![0x78, 1, 1, raw.len() as u8, 0, !(raw.len() as u8), 0xff];
    z.extend(raw);
    z.extend(((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, data) in [(&b"IHDR"[..], &[0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 0][..]), (b"IDAT", &z), (b"IEND", &[])] {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = name.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    }
    out
}

/// Every file below, with what's in it and when it was written.
fn all(root: &Path) -> BTreeMap<PathBuf, (SystemTime, Vec<u8>)> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, (SystemTime, Vec<u8>)>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.insert(p.clone(), (e.metadata().unwrap().modified().unwrap(), fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, &mut out);
    out
}

/// What the server answers to a request sent past Steam-Fan's own checks.
fn status(port: u16, method: &str, path: &str, token: &str) -> u16 {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "{method} /api{path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").unwrap();
    let mut a = String::new();
    let _ = s.read_to_string(&mut a);
    a.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0)
}

fn the(db: &Db, name: &str) -> Title {
    library::titles(db.games().unwrap()).into_iter().find(|t| t.game.name == name).unwrap_or_else(|| panic!("no {name}"))
}

#[test]
fn a_guest_does_everything_on_its_own_pc_only() {
    let t = tempfile::tempdir().unwrap();
    let at = |s: &str| t.path().join(s);
    let own = |s: &str| at(s).to_string_lossy().into_owned();
    // this PC is an empty one (nothing runs beside this test)
    for (k, d) in [("HOME", "pc"), ("XDG_CONFIG_HOME", "pc/config"), ("XDG_DATA_HOME", "pc/data"), ("XDG_CACHE_HOME", "pc/cache")] {
        fs::create_dir_all(at(d)).unwrap();
        std::env::set_var(k, at(d));
    }
    let pc = Config {
        shelf: own("shelf"),
        fan_local: own("pc/Games/fan"),
        nonsteam_local: own("pc/Games/other"),
        recomp_local: own("pc/Games/recomps"),
        rom_local: own("pc/Games/roms"),
        steam_root: own("pc/steam"),
        ..Default::default()
    };
    let no = Cancel::default();

    // ---- the shelf: a game with a mod, pictures, a text, an extra; an emulator
    let shelf = at("shelf");
    let game = shelf.join("fangames/Sonic/Blue Test");
    put(&game.join("Blue Test.exe"), "MZ not a real one");
    put(&game.join("world.dat"), "as it came");
    put(&game.join("Mods/readme.txt"), "mods go here");
    let art = shelf.join("artwork/fangames/Sonic/Blue Test");
    let theirs = png(&art.join("cover.png"), 10);
    png(&art.join("screenshots/001-a.png"), 11);
    put(&art.join("info.toml"), "description = \"the shelf's text\"\ndeveloper = \"Someone\"\ntags = [\"2D\"]\n");
    put(&shelf.join("emulators/mgba/linux/mGBA-0.10.4-x64.AppImage"), "the shelf's");
    put(&shelf.join("emulators/mgba/linux/.steam-fan-emulator"), "0.10.4");
    // a recomp its owner played, in the folder that's on the shelf now
    let recomp = shelf.join("recomps/Mario/U Test");
    put(&recomp.join("U Test.x86_64"), "\x7fELF not a real one");
    put(&recomp.join("recomplauncher.json"), r#"{"start": {"program": ["U Test.x86_64"]}, "saves": ["{install}/party"]}"#);
    put(&recomp.join("user/u.ini"), "settings");
    put(&recomp.join("romfs/save/icon.bin"), "the game's own");
    const OWNERS: [&str; 4] = ["user/u/save/save_0/data.sav", "user/logs/u.log", "user/profiles.txt", "party/a.bin"];
    for f in OWNERS {
        save(&recomp.join(f), "the owner's", 5000);
    }
    let over = shelf.join("windows/recomps/Mario/U Test");
    put(&over.join("U Test.exe"), "MZ not a real one");
    put(&over.join("save/0.sav"), "the owner's");
    let mut there = Db::in_memory().unwrap();
    library::refresh(&pc, &mut there, true, |_| {}).unwrap();
    let g = the(&there, "Blue Test").game;
    let mod_of = |name: &str, text: &str| {
        let d = at("came").join(name);
        put(&d.join("Mods").join(name).join("mod.txt"), text);
        d
    };
    let m = mod_of("Shelf Mod", "from the shelf");
    mods::put(&pc, &g, &m, &integrity::hash_tree(&m, &no, &mut |_| {}).unwrap(), "Shelf Mod", "x.zip").unwrap();
    put(&at("came/extra/update-9.bin"), "a later update");
    kept::put(&pc, &g, &at("came/extra"), kept::Place::Update).unwrap();

    // ---- its server, and this PC as a guest of it
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let server = |args: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_steam-fan-server"));
        c.args(args).env("SF_DATA", at("nas")).env("SF_SHELF", &shelf).env("SF_PORT", port.to_string()).env_remove("SF_TOKEN");
        c
    };
    let code = String::from_utf8(server(&["guest", "new"]).output().unwrap().stdout).unwrap();
    let code = code.split_once("Guest code: ").unwrap().1.split_whitespace().next().unwrap().to_string();
    let _server = Server(server(&["serve"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let base = format!("http://127.0.0.1:{port}");
    let since = Instant::now();
    while let Err(e) = remote::pair(&base, &code, "guest PC") {
        assert!(since.elapsed() < Duration::from_secs(20), "{e:#}");
        std::thread::sleep(Duration::from_millis(100));
    }
    let cfg = Config { servers: vec![base], ..pc.clone() };
    assert!(cfg.guest());
    std::thread::sleep(Duration::from_millis(2100)); // (who it is, is remembered that long)
    let mut db = Db::open_default().unwrap();
    while the_games(&cfg, &mut db) == 0 {
        assert!(since.elapsed() < Duration::from_secs(12), "the server didn't read its shelf: {:?}", db.games());
        std::thread::sleep(Duration::from_millis(200));
    }
    let before = all(&shelf);
    let title = the(&db, "Blue Test");
    let g = title.game.clone();
    let local = g.local_path(&cfg);

    // ---- pictures
    remote::fetch_one(&cfg, &g, Art::Cover).unwrap();
    let cover = || fs::read(artwork::local(&g, Art::Cover).unwrap()).unwrap();
    assert_eq!(cover(), theirs);
    let ours = png(&at("came/cover.png"), 200);
    artwork::store_file(&cfg, &g, Art::Cover, &at("came/cover.png")).unwrap();
    png(&at("came/logo.png"), 201);
    artwork::store_file(&cfg, &g, Art::Logo, &at("came/logo.png")).unwrap();
    assert_eq!(cover(), ours);
    library::refresh(&cfg, &mut db, false, |_| {}).unwrap();
    remote::fetch_one(&cfg, &g, Art::Cover).unwrap();
    assert_eq!(cover(), ours, "reading the library again doesn't undo it");
    assert_eq!(mine::arts(&artwork::cache_dir(&g)), vec![Art::Cover, Art::Logo]);
    artwork::remove(&cfg, &g, Art::Cover).unwrap();
    assert_eq!(cover(), theirs, "the shelf's again");
    assert!(artwork::local(&g, Art::Logo).is_some(), "a kind the shelf has none of");

    // ---- screenshots
    let shots = || artwork::shot_names(Shots::Game(&g));
    assert_eq!(shots(), ["001-a.png"]);
    png(&at("came/shot.png"), 202);
    assert_eq!(artwork::add_screenshots(&cfg, &g, &[at("came/shot.png")]).unwrap(), 1);
    artwork::remove_screenshot(&cfg, &g, "001-a.png").unwrap();
    library::refresh(&cfg, &mut db, false, |_| {}).unwrap();
    let left = shots();
    assert!(left.len() == 1 && left[0] != "001-a.png", "{left:?}");
    assert!(remote::shot(&cfg, Shots::Game(&g), &left[0]).unwrap().is_file());
    mine::show_shots(&artwork::cache_dir(&g));
    assert_eq!(shots().len(), 2);

    // ---- text, collections, name and place
    let mut i = artwork::info(&g);
    assert_eq!((i.description.as_str(), i.tags.len()), ("the shelf's text", 1));
    i.description = "my text".into();
    i.tags = vec!["Mine".into(), "2D".into()];
    artwork::save_info(&cfg, &g, &i).unwrap();
    assert_eq!(library::rename(&cfg, &mut db, &title, "Blue", "Another Folder", &[]).unwrap(), g.id, "its folder is the shelf's");
    library::set_place(&cfg, &title, Some(artwork::Place { group: "My games".into(), ..Default::default() })).unwrap();
    library::refresh(&cfg, &mut db, false, |_| {}).unwrap();
    let i = artwork::info(&g);
    assert_eq!((i.description.as_str(), i.developer.as_str(), i.tags.len()), ("my text", "Someone", 2));
    assert_eq!((library::title_of(&g).as_str(), library::shown_group(&g).as_str()), ("Blue", "My games"));
    mine::forget_text(&artwork::cache_dir(&g)).unwrap();
    assert_eq!((artwork::info(&g).description.as_str(), library::title_of(&g).as_str()), ("the shelf's text", "Blue"));

    // ---- the game, and mods in this PC's copy
    let mut quiet = |_: &str| {};
    assert!(mods::add(&cfg, &db, &g, &own("came/x"), "", "", &no, &mut quiet, &mut |_| {}).is_err(), "not without the game");
    library::install(&cfg, &db, &g, &no, &mut |_| {}).unwrap();
    let theirs_in = local.join("Mods/Shelf Mod/mod.txt");
    let mine_in = local.join("Mods/My Mod/mod.txt");
    assert_eq!(text(&theirs_in), "from the shelf");
    put(&at("came/My Mod/mod.txt"), "my own");
    mods::add(&cfg, &db, &g, &own("came/My Mod"), "", "", &no, &mut quiet, &mut |_| {}).unwrap();
    assert_eq!(text(&mine_in), "my own");
    let list = || mods::state(&cfg, &g).unwrap().mods.into_iter().map(|m| (m.key, m.mine, m.off)).filter(|m| m.0.contains(':')).collect::<Vec<_>>();
    assert_eq!(list().iter().map(|m| (m.0.as_str(), m.1, m.2)).collect::<std::collections::BTreeSet<_>>(), [("mod:My Mod", true, false), ("mod:Shelf Mod", false, false)].into());
    mods::remove(&cfg, &db, &g, "mod:Shelf Mod", &mut quiet).unwrap();
    assert!(!theirs_in.exists() && mine_in.exists());
    mods::follow(&cfg, &g, true).unwrap();
    assert!(!theirs_in.exists() && mine_in.exists(), "it stays out, and the own one in, when the game starts");
    assert!(list().contains(&("off:Shelf Mod".into(), false, true)));
    mods::bring_back(&cfg, &db, &g, "off:Shelf Mod").unwrap();
    assert_eq!(text(&theirs_in), "from the shelf");
    mods::remove(&cfg, &db, &g, "mod:My Mod", &mut quiet).unwrap();
    assert!(!mine_in.exists());
    let bin = trash::list(&cfg).unwrap();
    assert_eq!(bin.len(), 1);
    trash::restore(&cfg, &mut db, &bin[0].key).unwrap();
    assert_eq!((text(&mine_in).as_str(), trash::list(&cfg).unwrap().len()), ("my own", 0));

    // ---- saves, and going back to an earlier one
    save(&local.join("save1.dat"), "level 1", 300);
    saves::backup(&cfg, &g).unwrap();
    save(&local.join("save1.dat"), "broken", 200);
    save(&local.join("world.dat"), "changed by the game", 200);
    saves::backup(&cfg, &g).unwrap();
    let h = save_history::look(&cfg, &g).unwrap();
    assert_eq!((h.why.as_str(), h.items.len()), ("", 1), "{h:?}");
    save_history::go_back(&cfg, &db, &g, &h.items[0].key).unwrap();
    assert_eq!((text(&local.join("save1.dat")), text(&local.join("world.dat"))), ("level 1".into(), "as it came".into()), "what came with the game is the server's");
    assert_eq!((text(&mine_in), text(&theirs_in)), ("my own".into(), "from the shelf".into()), "mods aren't saves");

    // ---- away with it, and here again: all of it is back
    library::remove(&cfg, &db, &g).unwrap();
    assert!(!local.exists());
    library::install(&cfg, &db, &g, &no, &mut |_| {}).unwrap();
    assert_eq!((text(&local.join("save1.dat")), text(&mine_in)), ("level 1".into(), "my own".into()));
    assert!(list().contains(&("mod:My Mod".into(), true, false)));

    // ---- the owner's saves in a game's own folder stay on the shelf
    let u = the(&db, "U Test").game;
    let here = u.local_path(&cfg);
    library::install(&cfg, &db, &u, &no, &mut |_| {}).unwrap();
    let got = || all(&here).into_keys().map(|p| p.strip_prefix(&here).unwrap().to_string_lossy().into_owned()).filter(|p| !p.starts_with(".steam-fan")).collect::<Vec<_>>();
    let clean = ["U Test.x86_64", "recomplauncher.json", "romfs/save/icon.bin", "user/u.ini"];
    assert_eq!(got(), clean);
    let m = remote::manifest(&cfg, &u).unwrap();
    assert_eq!((m.files.len(), m.left_out.len()), (4, 4));
    assert_eq!(m.total, m.files.iter().map(|f| f.size).sum::<u64>());
    // a copy from before that has them: they don't become this player's, and are gone with it
    for f in OWNERS {
        put(&here.join(f), "the owner's");
        let as_there = fs::metadata(recomp.join(f)).unwrap().modified().unwrap();
        fs::File::options().write(true).open(here.join(f)).unwrap().set_modified(as_there).unwrap();
    }
    save(&here.join("party/b.bin"), "my own", 50);
    saves::backup(&cfg, &u).unwrap();
    library::remove(&cfg, &db, &u).unwrap();
    library::install(&cfg, &db, &u, &no, &mut |_| {}).unwrap();
    assert_eq!(got(), ["U Test.x86_64", "party/b.bin", "recomplauncher.json", "romfs/save/icon.bin", "user/u.ini"]);
    assert_eq!(text(&here.join("party/b.bin")), "my own");

    // ---- extras
    let x = kept::look(&cfg, &g).unwrap();
    assert_eq!((x.why.as_str(), x.items.len()), ("", 1));
    let got = kept::get(&cfg, &g, &x.items[0].key, &at("pc/Downloads"), &no, &mut |_| {}).unwrap();
    assert_eq!(text(&got), "a later update");

    // ---- emulators: the shelf's, until this PC has its own
    let d = emulators::def("mgba").unwrap();
    let start = || {
        let r = emulators::prepare(&cfg, d, &no, &mut |_| {}, &mut |_| {}).unwrap();
        (text(Path::new(&r.command[0])), r)
    };
    assert_eq!(start().0, "the shelf's");
    put(&at("came/mGBA-0.10.5-x64.AppImage"), "my own");
    emulators::place(&cfg.writable(), d, "linux", &at("came/mGBA-0.10.5-x64.AppImage"), "by hand", &no, &mut |_| {}).unwrap();
    let (what, ready) = start();
    assert_eq!(what, "my own");
    assert_eq!(emulators::on_shelf(&cfg.writable()).iter().map(|e| (e.version.as_str(), e.mine)).collect::<Vec<_>>(), [("0.10.5", true)]);
    let home = ready.data[0].0.join(".config/mgba");
    save(&home.join("saves/a.sav"), "a save", 100);
    save(&home.join("config.ini"), "settings", 100);
    emulators::push_data(&cfg, d, &ready).unwrap();
    let second = emulators::shelf_data(&cfg.writable(), "mgba", "linux");
    assert_eq!(all(&second).len(), 1, "a second copy of the saves alone: the rest can be big");
    fs::remove_file(home.join("saves/a.sav")).unwrap();
    emulators::pull_data(&cfg, d, &ready).unwrap();
    assert_eq!(text(&home.join("saves/a.sav")), "a save");
    // the shelf's again, with this PC's settings and saves
    emulators::use_shelfs(&cfg, d).unwrap();
    let (what, ready) = start();
    assert_eq!(what, "the shelf's");
    let home = ready.data[0].0.join(".config/mgba");
    assert_eq!((text(&home.join("saves/a.sav")), text(&home.join("config.ini"))), ("a save".into(), "settings".into()));
    assert!(emulators::use_shelfs(&cfg, d).unwrap_err().to_string().contains("no mGBA of its own"));

    // ---- and the shelf knows nothing of it
    let token = steam_fan_core::config::secrets::get(remote::TOKEN);
    let id = remote::q(&g.id);
    for (method, path) in [("PUT", "/info"), ("PUT", "/art"), ("DELETE", "/art"), ("POST", "/mods"), ("POST", "/save"), ("POST", "/kept"), ("POST", "/trash/remove"), ("POST", "/screenshot"), ("POST", "/refresh")] {
        assert_eq!(status(port, method, &format!("{path}?id={id}&kind=cover&path=a"), &token), 403, "{method} {path}");
    }
    // the owner's saves aren't given to one that asks for them by name either
    let u = remote::q(&u.id);
    for f in OWNERS.into_iter().chain(["save/0.sav"]) {
        for system in ["", "&system=windows"] {
            assert_eq!(status(port, "GET", &format!("/file?id={u}&path={}{system}", remote::q(f)), &token), 403, "{f}{system}");
        }
    }
    for (f, system) in [("user/u.ini", ""), ("romfs/save/icon.bin", ""), ("U Test.exe", "&system=windows")] {
        assert_eq!(status(port, "GET", &format!("/file?id={u}&path={}{system}", remote::q(f)), &token), 200, "{f}{system}");
    }
    let after = all(&shelf);
    let differs: Vec<&PathBuf> = before.keys().chain(after.keys()).filter(|p| before.get(*p) != after.get(*p)).collect();
    assert!(differs.is_empty(), "the shelf changed: {differs:?}");
}

fn the_games(cfg: &Config, db: &mut Db) -> usize {
    library::refresh(cfg, db, false, |_| {}).unwrap();
    db.games().unwrap().iter().filter(|g: &&Game| !g.program.is_empty()).count()
}
