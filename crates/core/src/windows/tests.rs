use super::*;
use crate::{library, trash, Kind};

fn setup() -> (tempfile::TempDir, Config, Db) {
    let t = tempfile::tempdir().unwrap();
    std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
    std::env::set_var("XDG_CACHE_HOME", t.path().join("cache"));
    let at = |p: &str| t.path().join(p).to_string_lossy().into_owned();
    let cfg = Config { shelf: at("shelf"), fan_local: at("fan"), nonsteam_local: at("nonsteam"), recomp_local: at("recomps"), rom_local: at("roms"), ..Default::default() };
    fs::create_dir_all(cfg.shelf().join("recomps")).unwrap();
    let db = Db::open_default().unwrap();
    (t, cfg, db)
}

fn file(p: &Path, data: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap();
}

/// A program or library for a processor: 62 is a PC's, 183 a Switch's.
fn elf(p: &Path, machine: u8, size: usize) {
    let mut b = vec![0u8; size.max(64)];
    b[..5].copy_from_slice(b"\x7fELF\x02");
    b[18] = machine;
    file(p, &b);
}

fn game(cfg: &Config, db: &mut Db, id: &str) -> Game {
    library::refresh(cfg, db, false, |_| {}).unwrap();
    let mut v = vec![db.games().unwrap().into_iter().find(|g| g.id == id).unwrap_or_else(|| panic!("{id} isn't there"))];
    library::find_programs(cfg, db, &mut v, &[], true, |_| {}).unwrap();
    v.remove(0)
}

/// 3D World, finished for Linux.
fn super3d(cfg: &Config) -> PathBuf {
    let d = cfg.shelf().join("recomps/Mario/3D World");
    elf(&d.join("Super3D"), 62, 64);
    elf(&d.join("lib/libSDL3.so.0"), 62, 64);
    file(&d.join("lib/readme.txt"), b"for the Linux libraries");
    elf(&d.join("data/game/libsuper3d_game.so"), 62, 21 << 20);
    elf(&d.join("data/exefs/main"), 183, 64);
    file(&d.join("data/romfs/a.bin"), b"the game");
    file(&d.join("data/romfs/plain"), b"no ending");
    file(&d.join("Notes.txt"), b"linux notes");
    file(
        &d.join("recomplauncher.json"),
        br#"{"prepare": {"done": "{install}/data/game/libsuper3d_game.so"}, "start": {"program": ["Super3D.exe", "Super3D"]}, "saves": ["{install}/data/user/save"]}"#,
    );
    d
}

fn give(cfg: &Config, db: &mut Db, g: &Game, from: &Path) -> Result<String> {
    add(cfg, db, g, from, &Cancel::default(), &mut |_| {}, &mut |_| {})
}

/// What a Windows PC would get.
fn both(cfg: &Config, g: &Game) -> Vec<String> {
    let list = |d: &Path| -> Vec<String> { crate::recomp_update::list(d).unwrap().into_iter().map(|f| f.path).filter(|p| !crate::integrity::ours(p)).collect() };
    let (root, over) = (list(&g.shelf_path(cfg)), list(&dir(cfg, g)));
    let refs = |v: &'_ Vec<String>| -> Vec<String> { v.clone() };
    let (a, b) = (refs(&root), refs(&over));
    let keep = shared(&g.shelf_path(cfg), &a.iter().map(String::as_str).collect::<Vec<_>>(), &b.iter().map(String::as_str).collect::<Vec<_>>());
    let mut all: Vec<String> = keep.into_iter().map(str::to_string).chain(over).collect();
    all.sort();
    all
}

#[test]
fn a_windows_version_uses_the_games_files() {
    let _env = crate::env_lock();
    let (t, cfg, mut db) = setup();
    super3d(&cfg);
    let g = game(&cfg, &mut db, "recomp:Mario/3D World");
    assert_eq!((g.program.as_str(), g.platform), ("Super3D", Platform::Linux));
    assert_eq!(program(&cfg, &g), None);
    assert!(look(&cfg, &g).unwrap().version.is_none());

    // a download for Linux isn't one
    let linux = t.path().join("dl/linux");
    elf(&linux.join("Super3D"), 62, 64);
    let e = give(&cfg, &mut db, &g, &linux).unwrap_err().to_string();
    assert!(e.contains("no Windows program"), "{e}");

    // the project's download: the program alone, not set up
    let dl = t.path().join("dl/windows");
    file(&dl.join("Super3D.exe"), b"MZ 0.8");
    file(&dl.join("Super3D-launcher.exe"), b"MZ launcher");
    file(&dl.join("SDL3.dll"), b"MZ sdl");
    file(&dl.join("notes.txt"), b"windows notes");
    let said = give(&cfg, &mut db, &g, &dl).unwrap();
    assert!(said.contains("Super3D.exe") && said.contains("isn't set up yet"), "{said}");
    let v = look(&cfg, &g).unwrap().version.unwrap();
    assert_eq!((v.program.as_str(), v.files, v.ready), ("Super3D.exe", 4, false));
    assert!(dl.join("Super3D.exe").is_file(), "the one given stays");
    // nothing for Linux only, and one `notes.txt` (Windows doesn't tell it from `Notes.txt`)
    assert_eq!(both(&cfg, &g), ["SDL3.dll", "Super3D-launcher.exe", "Super3D.exe", "data/exefs/main", "data/romfs/a.bin", "data/romfs/plain", "notes.txt", "recomplauncher.json"]);
    // the Linux version is as it was
    assert_eq!(game(&cfg, &mut db, &g.id).program, "Super3D");

    // a Windows PC built it
    let there = t.path().join("arrived");
    file(&there.join("data/game/libsuper3d_game.dll"), b"MZ built");
    let sums = crate::integrity::hash_tree(&there, &Cancel::default(), &mut |_| {}).unwrap();
    crate::recomps::put(&cfg, &g, &there, &sums, true).unwrap();
    assert!(look(&cfg, &g).unwrap().version.unwrap().ready);
    assert!(self::sums(&dir(&cfg, &g)).unwrap().contains_key("data/game/libsuper3d_game.dll"));
    assert!(!g.shelf_path(&cfg).join("data/game/libsuper3d_game.dll").exists());

    // a newer one: what was built stays, the old program goes
    let new = t.path().join("dl/newer");
    file(&new.join("Super3D-v0.9.exe"), b"MZ 0.9");
    give(&cfg, &mut db, &g, &new).unwrap();
    let v = look(&cfg, &g).unwrap().version.unwrap();
    assert_eq!((v.program.as_str(), v.ready), ("Super3D-v0.9.exe", true));
    assert!(!dir(&cfg, &g).join("Super3D.exe").exists());
    assert!(self::sums(&dir(&cfg, &g)).unwrap().contains_key("data/game/libsuper3d_game.dll"));
}

/// A whole folder where it was set up and played: the game's own files aren't kept twice, and the
/// player's saves stay out.
#[test]
fn a_whole_folder_brings_only_whats_new() {
    let _env = crate::env_lock();
    let (t, cfg, mut db) = setup();
    let there = super3d(&cfg);
    let g = game(&cfg, &mut db, "recomp:Mario/3D World");
    let whole = t.path().join("whole");
    transfer::copy_tree(&there, &whole, &|r| r.starts_with("lib") || r == Path::new("Super3D") || r.starts_with("data/game"), &Cancel::default(), &mut |_| {}).unwrap();
    file(&whole.join("Super3D.exe"), b"MZ");
    file(&whole.join("data/game/libsuper3d_game.dll"), b"MZ built");
    file(&whole.join("data/user/save/slot1.sav"), b"mine");
    give(&cfg, &mut db, &g, &whole).unwrap();
    let mut has: Vec<String> = sums(&dir(&cfg, &g)).unwrap().into_keys().collect();
    has.sort();
    assert_eq!(has, ["Super3D.exe", "data/game/libsuper3d_game.dll"]);
    assert!(look(&cfg, &g).unwrap().version.unwrap().ready);
}

#[test]
fn it_goes_where_the_game_goes() {
    let _env = crate::env_lock();
    let (t, cfg, mut db) = setup();
    super3d(&cfg);
    let mut g = game(&cfg, &mut db, "recomp:Mario/3D World");
    let exe = t.path().join("Super3D.exe");
    file(&exe, b"MZ");
    give(&cfg, &mut db, &g, &exe).unwrap();
    let there = |rel: &str| cfg.shelf().join("windows").join(rel).join("Super3D.exe").is_file();
    assert!(there("recomps/Mario/3D World"));

    // renamed, moved to another kind, its folder renamed
    let id = library::relocate(&cfg, &mut db, &g, Kind::Recomp, "Super Mario", "Bowser's Fury", "").unwrap();
    assert!(there("recomps/Super Mario/Bowser's Fury") && !cfg.shelf().join("windows/recomps/Mario").exists());
    crate::folders::rename(&cfg, &mut db, Kind::Recomp, "Super Mario", "Mario games").unwrap();
    assert!(there("recomps/Mario games/Bowser's Fury"), "{id}");
    g = game(&cfg, &mut db, "recomp:Mario games/Bowser's Fury");

    // thrown away and put back, with the game
    let title = |db: &Db, id: &str| library::titles(db.games().unwrap()).into_iter().find(|t| t.id() == id).unwrap();
    let t1 = title(&db, &g.id);
    trash::remove(&cfg, &mut db, &t1, None).unwrap();
    assert!(!cfg.shelf().join("windows/recomps").exists());
    let key = trash::list(&cfg).unwrap()[0].key.clone();
    trash::restore(&cfg, &mut db, &key).unwrap();
    assert!(there("recomps/Mario games/Bowser's Fury"));

    // and by itself
    g = game(&cfg, &mut db, &g.id);
    remove(&cfg, &mut db, &g).unwrap();
    assert!(look(&cfg, &g).unwrap().version.is_none() && g.shelf_path(&cfg).join("Super3D").is_file());
    let e = trash::list(&cfg).unwrap().remove(0);
    assert_eq!(e.windows_of, "Bowser's Fury");
    trash::restore(&cfg, &mut db, &e.key).unwrap();
    assert_eq!(program(&cfg, &g).as_deref(), Some("Super3D.exe"));
    // not over one that came since
    remove(&cfg, &mut db, &g).unwrap();
    give(&cfg, &mut db, &g, &exe).unwrap();
    let key = trash::list(&cfg).unwrap()[0].key.clone();
    assert!(trash::restore(&cfg, &mut db, &key).unwrap_err().to_string().contains("again"));
}

#[test]
fn only_for_games_made_for_linux() {
    let _env = crate::env_lock();
    let (t, cfg, mut db) = setup();
    file(&cfg.shelf().join("recomps/Sonic/Unleashed/Unleashed.exe"), b"MZ");
    let g = game(&cfg, &mut db, "recomp:Sonic/Unleashed");
    assert!(look(&cfg, &g).is_none());
    let exe = t.path().join("x.exe");
    file(&exe, b"MZ");
    assert!(give(&cfg, &mut db, &g, &exe).unwrap_err().to_string().contains("Windows game already"));

    // one put on the shelf by hand is found
    super3d(&cfg);
    let g = game(&cfg, &mut db, "recomp:Mario/3D World");
    file(&dir(&cfg, &g).join("Super3D.exe"), b"MZ");
    assert_eq!(program(&cfg, &g).as_deref(), Some("Super3D.exe"));
}

/// Mario Galaxy: the card with its download leaves out what's built and where the saves are, the one
/// on the shelf was completed by hand.
#[test]
fn the_card_that_knows_more_stays() {
    let _env = crate::env_lock();
    let (t, cfg, mut db) = setup();
    let d = cfg.shelf().join("recomps/Mario/Galaxy");
    elf(&d.join("nova.appimage"), 62, 64);
    elf(&d.join("extracted/smg1/novagame.so"), 62, 21 << 20);
    let card = br#"{"prepare": {"done": ["{install}/extracted/smg1/novagame.so"]}, "start": {"program": ["nova.appimage", "nova.exe"], "args": ["--play"]}, "saves": ["{install}/user/save"]}"#;
    file(&d.join("recomplauncher.json"), card);
    let g = game(&cfg, &mut db, "recomp:Mario/Galaxy");
    let dl = t.path().join("dl/SuperNova");
    file(&dl.join("nova.exe"), b"MZ");
    file(&dl.join("recomplauncher.json"), br#"{"prepare": {"done": ["{data}/nova.prepared"]}, "start": {"program": ["nova.exe", "nova.appimage"]}}"#);
    give(&cfg, &mut db, &g, &dl).unwrap();
    assert!(!dir(&cfg, &g).join("recomplauncher.json").exists());
    assert_eq!(both(&cfg, &g), ["nova.exe", "recomplauncher.json"]);
    let s = crate::recomps::on_shelf_windows(&cfg, &g).unwrap();
    assert_eq!((s.builds, s.finished, s.piece.as_str()), (true, false, "extracted/smg1/novagame.so"));

    // one that knows as much is the newer one: it's used
    file(&dl.join("recomplauncher.json"), br#"{"prepare": {"done": ["{install}/built/nova.so"]}, "start": {"program": ["nova.exe"]}, "saves": ["{install}/save"]}"#);
    give(&cfg, &mut db, &g, &dl).unwrap();
    assert!(dir(&cfg, &g).join("recomplauncher.json").exists());
}

/// Wonder, Odyssey: no card. What the Linux version has built says what's missing.
#[test]
fn without_a_card_the_linux_piece_says_whats_built() {
    let _env = crate::env_lock();
    let (t, cfg, mut db) = setup();
    let d = cfg.shelf().join("recomps/Mario/Wonder");
    elf(&d.join("wonder"), 62, 64);
    elf(&d.join("lib/libbig.so"), 62, 21 << 20);
    elf(&d.join("game/libwonder_game.so"), 62, 21 << 20);
    file(&d.join("game/romfs/a.bin"), b"the game");
    let g = game(&cfg, &mut db, "recomp:Mario/Wonder");
    let dl = t.path().join("dl/Wonder");
    file(&dl.join("wonder.exe"), b"MZ");
    give(&cfg, &mut db, &g, &dl).unwrap();
    let s = crate::recomps::on_shelf_windows(&cfg, &g).unwrap();
    assert_eq!((s.finished, s.piece.as_str()), (false, "game/libwonder_game.so"));

    // a Windows PC sends it, whether it's called `libwonder_game.dll` or `wonder_game.dll`
    let made = t.path().join("made");
    file(&made.join("game/wonder_game.dll"), b"MZ built");
    let sums: Manifest = [("game/wonder_game.dll".to_string(), (8, "x".to_string()))].into();
    crate::recomps::put(&cfg, &g, &made, &sums, true).unwrap();
    assert!(crate::recomps::on_shelf_windows(&cfg, &g).unwrap().finished);
    assert!(on_shelf(&cfg, &g).unwrap().version.unwrap().ready);
    assert!(!d.join("game/wonder_game.dll").exists());

    // a newer one keeps it
    let newer = t.path().join("dl2/Wonder");
    file(&newer.join("wonder.exe"), b"MZ newer");
    give(&cfg, &mut db, &g, &newer).unwrap();
    assert!(on_shelf(&cfg, &g).unwrap().version.unwrap().ready);
}

/// Fire Emblem Warriors: the game's code is in the program itself (`program/few`).
#[test]
fn a_program_that_holds_the_game_is_an_exe_here() {
    let _env = crate::env_lock();
    let (t, cfg, mut db) = setup();
    let d = cfg.shelf().join("recomps/Fire/Warriors");
    elf(&d.join("program/few"), 62, 64);
    file(&d.join("recomplauncher.json"), br#"{"prepare": {"done": ["{install}/program/few"]}, "start": {"program": ["program/few"]}}"#);
    let g = game(&cfg, &mut db, "recomp:Fire/Warriors");
    let dl = t.path().join("dl/few");
    file(&dl.join("program/few.exe"), b"MZ");
    give(&cfg, &mut db, &g, &dl).unwrap();
    assert!(on_shelf(&cfg, &g).unwrap().version.unwrap().ready);
}
