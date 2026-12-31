use super::*;
use crate::library;

fn setup() -> (tempfile::TempDir, Config, Db) {
    let t = tempfile::tempdir().unwrap();
    std::env::set_var("XDG_DATA_HOME", t.path().join("data"));
    let at = |p: &str| t.path().join(p).to_string_lossy().into_owned();
    let cfg = Config { shelf: at("shelf"), fan_local: at("fan"), nonsteam_local: at("nonsteam"), recomp_local: at("recomps"), rom_local: at("roms"), ..Default::default() };
    fs::create_dir_all(cfg.shelf().join("fangames")).unwrap();
    let db = Db::open_default().unwrap();
    (t, cfg, db)
}

fn put_file(p: &Path, data: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap();
}

fn game(cfg: &Config, db: &mut Db, id: &str) -> Game {
    library::refresh(cfg, db, false, |_| {}).unwrap();
    db.games().unwrap().into_iter().find(|g| g.id == id).unwrap_or_else(|| panic!("{id} isn't there"))
}

fn keys(cfg: &Config, g: &Game) -> Vec<String> {
    on_shelf(cfg, g).unwrap().items.into_iter().map(|i| i.key).collect()
}

fn keep(cfg: &Config, db: &Db, g: &Game, p: &Path) -> Result<String> {
    add(cfg, db, g, p, None, &Cancel::default(), &mut |_| {}, &mut |_| {})
}

#[test]
fn files_are_sorted_by_what_they_are() {
    let t = tempfile::tempdir().unwrap();
    for (name, place) in [
        // by the id in the name, whatever else the name says
        ("Age of Calamity[01002B00111A2000][US][v0].nsp", Place::Game),
        ("Age of Calamity [01002B00111A2800][v327680][1.3.0].nsp", Place::Update),
        ("Pulse of the Ancients [01002B00111A3003][v0].nsp", Place::Dlc),
        // by words
        ("Hyrule Warriors Age of Calamity Switch NSP Update v458752.nsp", Place::Update),
        ("Jamboree TV [UPD].nup", Place::Update),
        ("Jamboree TV.nup", Place::Game),
        ("Expansion Pass.zip", Place::Dlc),
        ("English translation.xdelta", Place::Patch),
        ("60fps patch.zip", Place::Patch),
        ("Galaxy.wbfs", Place::Game),
        ("Manual.pdf", Place::Other),
        // "update" inside a longer word says nothing
        ("Outdated notes.txt", Place::Other),
    ] {
        put_file(&t.path().join(name), b"x");
        assert_eq!(guess(&t.path().join(name)), place, "{name}");
    }
    // the file's own list of contents
    let bare = t.path().join("a.nsp");
    fs::write(&bare, crate::switch_updates::tests::nsp(&[("01002b00111a28000000000000000004.tik", b"t"), ("x.cnmt.nca", b"n")])).unwrap();
    assert_eq!(guess(&bare), Place::Update);
    // a folder is what's in it; with several kinds in it, what it's called
    let one = t.path().join("Hyrule stuff");
    put_file(&one.join("x [01002B00111A2800].nsp"), b"1");
    put_file(&one.join("readme.txt"), b"longer than the update");
    assert_eq!(guess(&one), Place::Update);
    let all = t.path().join("Every DLC");
    put_file(&all.join("a [01002B00111A3001].nsp"), b"1");
    put_file(&all.join("b [01002B00111A2800].nsp"), b"1");
    assert_eq!(guess(&all), Place::Dlc);
    assert_eq!(Place::parse("updates").unwrap(), Some(Place::Update));
    assert_eq!(Place::parse("Game files").unwrap(), Some(Place::Game));
    assert_eq!(Place::parse(" ").unwrap(), None);
    assert!(Place::parse("junk").is_err());
}

/// Kept, shown, brought back, sorted anew, removed and restored; the game itself never sees them.
#[test]
fn they_stay_beside_the_game() {
    let _env = crate::env_lock();
    let (t, cfg, mut db) = setup();
    put_file(&cfg.shelf().join("recomps/Zelda/Calamity/game.sh"), b"#!/bin/sh\n");
    let g = game(&cfg, &mut db, "recomp:Zelda/Calamity");
    let update = t.path().join("in/Calamity: Update v458752.nsp");
    put_file(&update, b"the later update");
    assert!(keep(&cfg, &db, &g, &update).unwrap().contains("under Updates"));
    assert!(update.exists(), "the one given stays");
    let pack = t.path().join("in/Old manuals");
    put_file(&pack.join("eu/a.pdf"), b"aa");
    put_file(&pack.join("b.pdf"), b"bbb");
    keep(&cfg, &db, &g, &pack).unwrap();

    let st = on_shelf(&cfg, &g).unwrap();
    assert_eq!(st.items.iter().map(|i| (i.key.as_str(), i.size, i.files, i.folder)).collect::<Vec<_>>(), [("Updates/Calamity - Update v458752.nsp", 16, 1, false), ("Other/Old manuals", 5, 2, true)]);
    assert!(st.free.is_some());
    assert!(keep(&cfg, &db, &g, &update).unwrap_err().to_string().contains("already"), "never two of a name");
    assert!(fs::read_dir(cfg.shelf().join(crate::import::INCOMING)).map_or(true, |mut d| d.next().is_none()), "nothing left half-way");

    // the game on this PC comes without them
    library::install(&cfg, &db, &g, &Cancel::default(), &mut |_| {}).unwrap();
    let here = crate::recomps::card(&g.local_path(&cfg));
    assert!(here.is_none());
    assert_eq!(fs::read_dir(g.local_path(&cfg)).unwrap().flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).count(), 1);

    // one when it's asked for
    let to = t.path().join("downloads");
    let got = get(&cfg, &g, "Updates/Calamity - Update v458752.nsp", &to, &Cancel::default(), &mut |_| {}).unwrap();
    assert_eq!(fs::read(&got).unwrap(), b"the later update");
    let got = get(&cfg, &g, "Other/Old manuals", &to, &Cancel::default(), &mut |_| {}).unwrap();
    assert_eq!(fs::read(got.join("eu/a.pdf")).unwrap(), b"aa");
    assert!(get(&cfg, &g, "Other/Old manuals", &to, &Cancel::default(), &mut |_| {}).is_err(), "nothing here is written over");

    // no way out of its folder
    for bad in ["../../recomps/Zelda/Calamity", "Updates/..", "Updates/../Other", "Updates/a/b", "/etc/passwd", "Junk/x", "Updates/", "Updates/."] {
        assert!(take(&cfg, &g, bad).is_err() && parts(&cfg, &g, bad).is_err() && sort(&cfg, &g, bad, Place::Dlc).is_err(), "{bad}");
    }

    sort(&cfg, &g, "Other/Old manuals", Place::Patch).unwrap();
    assert_eq!(keys(&cfg, &g), ["Updates/Calamity - Update v458752.nsp", "Patches/Old manuals"]);

    // removed: in the trash, and back again, also when the game got another name since
    remove(&cfg, &db, &g, "Updates/Calamity - Update v458752.nsp").unwrap();
    assert_eq!(keys(&cfg, &g), ["Patches/Old manuals"]);
    let e = crate::trash::list(&cfg).unwrap().remove(0);
    assert_eq!((e.name.as_str(), e.extra_of.as_str(), e.size), ("Calamity - Update v458752.nsp", "Calamity", 16));
    assert!(crate::trash::restore(&cfg, &mut db, &e.key).unwrap().contains("back in Calamity's extras"));
    assert_eq!(keys(&cfg, &g).len(), 2);
    assert!(crate::trash::list(&cfg).unwrap().is_empty());
}

/// They go along with a game that's moved, renamed or made a version, and stay for one that's
/// taken off the shelf.
#[test]
fn they_follow_the_game() {
    let _env = crate::env_lock();
    let (t, cfg, mut db) = setup();
    for g in ["Jamboree", "Jamboree TV"] {
        put_file(&cfg.shelf().join(format!("recomps/Mario/{g}/game.sh")), b"#!/bin/sh\n");
        let g = game(&cfg, &mut db, &format!("recomp:Mario/{g}"));
        let f = t.path().join(format!("in/{} Update.nsp", g.name));
        put_file(&f, b"u");
        keep(&cfg, &db, &g, &f).unwrap();
    }
    let titles = |db: &Db, id: &str| library::titles(db.games().unwrap()).into_iter().find(|t| t.id() == id).unwrap();
    let (host, guest) = (titles(&db, "recomp:Mario/Jamboree"), titles(&db, "recomp:Mario/Jamboree TV"));
    let id = library::make_versions(&cfg, &mut db, &host, &guest, "Jamboree", "Switch", "Switch 2").unwrap();
    let v = |db: &Db, l: &str| titles(db, "recomp:Mario/Jamboree").versions.into_iter().find(|v| v.version == l).unwrap();
    assert_eq!(id, "recomp:Mario/Jamboree");
    assert_eq!(keys(&cfg, &v(&db, "Switch")), ["Updates/Jamboree Update.nsp"], "each version keeps its own");
    assert_eq!(keys(&cfg, &v(&db, "Switch 2")), ["Updates/Jamboree TV Update.nsp"]);
    assert!(!cfg.shelf().join("extras/recomps/Mario/Jamboree TV").exists());

    // the whole game, and the folder it's in
    let title = titles(&db, &id);
    library::relocate_title(&cfg, &mut db, &title, Kind::Recomp, "Party", "Jamboree!").unwrap();
    assert!(cfg.shelf().join("extras/recomps/Party/Jamboree!/Switch 2/Updates/Jamboree TV Update.nsp").exists());
    assert!(!cfg.shelf().join("extras/recomps/Mario").exists(), "no empty folders stay behind");
    crate::folders::rename(&cfg, &mut db, Kind::Recomp, "Party", "Mario Party").unwrap();
    let g = game(&cfg, &mut db, "recomp:Mario Party/Jamboree!/Switch");
    assert_eq!(keys(&cfg, &g), ["Updates/Jamboree Update.nsp"]);

    // off the shelf: the extras stay, and a game of that name finds them again
    let title = titles(&db, "recomp:Mario Party/Jamboree!");
    crate::trash::put_away(&cfg, &mut db, &title, None).unwrap();
    assert!(!cfg.shelf().join("recomps/Mario Party/Jamboree!").exists());
    assert!(cfg.shelf().join("extras/recomps/Mario Party/Jamboree!/Switch/Updates/Jamboree Update.nsp").exists());

    // another game takes that name, with extras of its own: both stay
    put_file(&cfg.shelf().join("recomps/Mario Party/Nine/game.sh"), b"#!/bin/sh\n");
    let nine = game(&cfg, &mut db, "recomp:Mario Party/Nine");
    let f = t.path().join("in/Nine DLC.nsp");
    put_file(&f, b"d");
    keep(&cfg, &db, &nine, &f).unwrap();
    let id = library::relocate(&cfg, &mut db, &nine, Kind::Recomp, "Mario Party", "Jamboree!", "Switch").unwrap();
    let g = db.games().unwrap().into_iter().find(|g| g.id == id).unwrap();
    assert_eq!(keys(&cfg, &g), ["Updates/Jamboree Update.nsp", "DLC/Nine DLC.nsp"]);
}
