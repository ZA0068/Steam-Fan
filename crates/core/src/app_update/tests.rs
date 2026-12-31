use super::*;
use serde_json::json;
use std::io::Write;

const HERE: &str = "https://github.com/ZA0068/Steam-Fan/releases/download/";

fn release(tag: &str, files: &[(&str, &str)]) -> Value {
    let a: Vec<Value> = files
        .iter()
        .map(|(name, state)| json!({ "name": name, "state": state, "size": 3, "digest": "sha256:ABC", "browser_download_url": format!("{HERE}{tag}/{name}") }))
        .collect();
    json!({ "tag_name": tag, "html_url": format!("https://github.com/ZA0068/Steam-Fan/releases/tag/{tag}"), "assets": a })
}

#[test]
fn only_a_newer_version_is_one() {
    assert!(newer("0.6.0", "0.5.9") && newer("v0.10.0", "0.9.1") && newer("1.0.0", "0.99.99"));
    assert!(!newer("0.5.0", "0.5.0") && !newer("0.4.9", "0.5.0"));
    assert!(!newer("nightly", "0.5.0") && !newer("0.6.0-test", "0.5.0") && !newer("", "0.5.0"), "not a version: never");
}

#[test]
#[cfg(target_arch = "x86_64")]
fn each_pc_takes_its_own_file() {
    let all = ["Steam-Fan-0.6.0-1.x86_64.rpm", "Steam-Fan_0.6.0_aarch64.dmg", "Steam-Fan_0.6.0_amd64.AppImage", "Steam-Fan_0.6.0_amd64.deb", "Steam-Fan_0.6.0_linux_x86_64.zip", "Steam-Fan_0.6.0_x64-setup.exe", "Steam-Fan_0.6.0_x64_en-US.msi"];
    let r = release("v0.6.0", &all.map(|n| (n, "uploaded")));
    let p = || PathBuf::from("/x");
    let get = |w: Way| newest(&r, &w, "0.5.0", HERE).unwrap().unwrap().file.map(|f| f.name);
    assert_eq!(get(Way::Programs(p())).unwrap(), "Steam-Fan_0.6.0_linux_x86_64.zip");
    assert_eq!(get(Way::AppImage(p())).unwrap(), "Steam-Fan_0.6.0_amd64.AppImage");
    assert_eq!(get(Way::Setup(p())).unwrap(), "Steam-Fan_0.6.0_x64-setup.exe");
    assert_eq!(get(Way::Msi(p())).unwrap(), "Steam-Fan_0.6.0_x64_en-US.msi");
    assert_eq!(get(Way::ByHand("a package")), None);
    let n = newest(&r, &Way::Setup(p()), "0.5.0", HERE).unwrap().unwrap();
    assert_eq!((n.version.as_str(), n.file.unwrap().sha256.as_deref()), ("0.6.0", Some("abc")));
    assert_eq!(newest(&r, &Way::Setup(p()), "0.6.0", HERE).unwrap(), None, "the newest already");
    assert_eq!(newest(&r, &Way::Setup(p()), "0.7.0", HERE).unwrap(), None, "newer than the release");
}

#[test]
#[cfg(target_arch = "x86_64")]
fn a_file_that_isnt_ready_or_isnt_ours_isnt_taken() {
    let w = Way::Setup("/x".into());
    let file = |r: &Value| newest(r, &w, "0.5.0", HERE).unwrap().unwrap().file;
    // GitHub makes the release with the first system's files; the others follow minutes later
    assert_eq!(file(&release("v0.6.0", &[("Steam-Fan_0.6.0_amd64.deb", "uploaded")])), None);
    assert_eq!(file(&release("v0.6.0", &[("Steam-Fan_0.6.0_x64-setup.exe", "starter")])), None, "still being uploaded");
    let mut r = release("v0.6.0", &[("Steam-Fan_0.6.0_x64-setup.exe", "uploaded")]);
    assert!(file(&r).is_some());
    r["assets"][0]["browser_download_url"] = json!("https://example.com/Steam-Fan_0.6.0_x64-setup.exe");
    assert_eq!(file(&r), None, "from somewhere else");
    r = release("v0.6.0", &[("Steam-Fan_0.6.0_x64-setup.exe", "uploaded")]);
    r["assets"][0].as_object_mut().unwrap().remove("digest");
    assert_eq!(file(&r), None, "no checksum");
}

#[test]
#[cfg(target_os = "linux")]
fn how_its_installed() {
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let programs = Way::Programs(bin.clone());
    assert_eq!(way_of(&bin.join("steam-fan-app"), None, None), programs);
    assert_eq!(way_of(&bin.join("steam-fan-app (deleted)"), None, None), programs, "swapped while it runs");
    // an AppImage: only when this program is inside it
    let (image, inside) = (t.path().join("Steam-Fan.AppImage"), t.path().join("mount"));
    assert_eq!(way_of(&inside.join("usr/bin/steam-fan-app"), Some(image.clone()), Some(inside.clone())), Way::AppImage(image.clone()));
    assert_eq!(way_of(&bin.join("steam-fan-app"), Some(image), Some(inside)), programs, "started from another program's AppImage");
    let build = t.path().join("target/release");
    fs::create_dir_all(&build).unwrap();
    assert!(matches!(way_of(&build.join("steam-fan-app"), None, None), Way::ByHand(_)));
    assert!(matches!(way_of(Path::new("/proc/steam-fan-app"), None, None), Way::ByHand(_)), "a folder that isn't this user's");
    assert_eq!(fs::read_dir(&bin).unwrap().count(), 0, "looking leaves nothing behind");
}

/// A server on this PC with one release: what `look` and `prepare` ask.
#[cfg(unix)]
fn serve(release: Value, files: Vec<(String, Vec<u8>)>) -> String {
    use std::io::Read;
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let text = release.to_string().replace("BASE", &base);
    std::thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let (mut got, mut buf) = (vec![], [0u8; 4096]);
            while !got.ends_with(b"\r\n\r\n") {
                let n = c.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            let asked = String::from_utf8_lossy(&got).split_whitespace().nth(1).unwrap().to_string();
            let body = if asked == "/latest" { text.clone().into_bytes() } else { files.iter().find(|f| asked.ends_with(&f.0)).unwrap().1.clone() };
            write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            c.write_all(&body).unwrap();
        }
    });
    base
}

#[cfg(unix)]
fn sum(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

/// `steam-fan` and `steam-fan-app` that say they're `version`, zipped.
#[cfg(unix)]
fn programs(app: &str) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let o = zip::write::SimpleFileOptions::default();
    for (n, text) in [("steam-fan", "#!/bin/sh\necho steam-fan 99.0.1\n"), ("steam-fan-app", app), ("steam-fan-server", "server 99"), ("../evil", "no")] {
        z.start_file(n, o).unwrap();
        z.write_all(text.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn a_whole_update_and_the_ones_that_dont_go_in() {
    let _env = crate::env_lock();
    let t = tempfile::tempdir().unwrap();
    for (k, d) in [("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache")] {
        std::env::set_var(k, t.path().join(d));
    }
    let bin = t.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    for n in ["steam-fan", "steam-fan-app"] {
        fs::write(bin.join(n), "old").unwrap();
    }
    let way = Way::Programs(bin.clone());
    let name = "Steam-Fan_99.0.1_linux_x86_64.zip";
    let offer = |zip: Vec<u8>, sha: Option<String>| {
        let r = json!({ "tag_name": "v99.0.1", "assets": [{ "name": name, "state": "uploaded", "size": zip.len(), "digest": format!("sha256:{}", sha.unwrap_or_else(|| sum(&zip))), "browser_download_url": format!("BASE/{name}") }] });
        std::env::set_var("STEAM_FAN_RELEASES", serve(r, vec![(name.into(), zip)]));
        let new = look(&way).unwrap().unwrap();
        prepare(&way, &new, &Cancel::default(), &mut |_| {})
    };
    let good = "#!/bin/sh\necho steam-fan-app 99.0.1\n";
    let old = || assert!(fs::read_to_string(bin.join("steam-fan-app")).unwrap() == "old" && ready(&way).is_none(), "nothing changed");

    let e = offer(programs(good), Some("00".into())).unwrap_err().to_string();
    assert!(e.contains("didn't arrive whole"), "{e}");
    old();
    let e = offer(programs("#!/bin/sh\necho 'libwebkit is missing' >&2\nexit 127\n"), None).unwrap_err().to_string();
    assert!(e.contains("doesn't run on this PC") && e.contains("libwebkit is missing"), "{e}");
    old();
    let e = offer(programs("#!/bin/sh\necho steam-fan-app 99.0.0\n"), None).unwrap_err().to_string();
    assert!(e.contains("99.0.1") && e.contains("99.0.0"), "not what it says it is: it'd update forever: {e}");
    old();

    let r = offer(programs(good), None).unwrap();
    assert_eq!(fs::read_to_string(bin.join("steam-fan")).unwrap(), "old", "ready, not in yet");
    assert_eq!(ready(&way), Some(r.clone()));
    assert_eq!(ready(&Way::AppImage(t.path().join("x"))), None, "ready for this folder only");
    // no internet needed any more, and asked twice it isn't downloaded twice
    std::env::set_var("STEAM_FAN_RELEASES", "http://127.0.0.1:9");
    let new = New { version: "99.0.1".into(), page: String::new(), file: None };
    assert_eq!(prepare(&way, &new, &Cancel::default(), &mut |_| {}).unwrap(), r);

    let c = put_in(&way, &r, &[HIDDEN.into()]).unwrap().expect("swapped here, no setup");
    assert_eq!(c.get_program(), bin.join("steam-fan-app"));
    assert_eq!(c.get_args().collect::<Vec<_>>(), [HIDDEN]);
    let mut there: Vec<_> = fs::read_dir(&bin).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    there.sort();
    assert_eq!(there, ["steam-fan", "steam-fan-app", "steam-fan-server"], "only the programs, nothing half-written");
    says_its(&bin.join("steam-fan-app"), "99.0.1").unwrap();
    assert!(!t.path().join("evil").exists() && !t.path().join("data/steam-fan/evil").exists());
    assert_eq!(ready(&way), None);
    // this program is still the old version: nothing to tell yet
    assert_eq!(just_updated(), None);
    fs::write(data_dir().join("updated-from"), "0.0.1").unwrap();
    assert_eq!((just_updated().as_deref(), just_updated()), (Some("0.0.1"), None), "told once");

    // changed after it was checked: not put in
    let r = offer(programs(good), None).unwrap();
    fs::write(dir().join(name), "something else").unwrap();
    assert!(put_in(&way, &r, &[]).unwrap_err().to_string().contains("changed on this PC"));
    assert_eq!(ready(&way), None);

    // a folder that's gone by then: counted, so it isn't tried forever
    let r = offer(programs(good), None).unwrap();
    fs::remove_dir_all(&bin).unwrap();
    assert!(put_in(&way, &r, &[]).is_err());
    assert_eq!(ready(&way).unwrap().tries, 1);
    for k in ["XDG_DATA_HOME", "XDG_CACHE_HOME", "STEAM_FAN_RELEASES"] {
        std::env::remove_var(k);
    }
}
