//! Sonic World's mods. Its versions load them in two ways:
//!
//! * DX looks through its `Mods` folder itself: a folder in it with a `Character.xml`, a
//!   `stage.xml`, a `costumes.xml` or a theme's `settings.xml` is a mod.
//! * Release 7 to 10 and Ultimate load what their lists name: `Mods/Characters/Characters.xml`
//!   gives each character a slot, `Stages.xml` names the extra stages (in `Mods/Stages`, or in
//!   `Stages` beside `Mods` before Release 10). A mod that's only copied there never shows up, so
//!   a line for it is added to the list, and taken out again with the mod.
//!
//! The numbers of slots come from the programs themselves: Release 7 takes 6 characters, Release 8
//! 27, Release 9 and 10 26, Ultimate 165. The SAGE 2020 demo loads none (its own manual says so).

use super::*;
use std::ops::Range;

/// How a copy of Sonic World loads mods.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct World {
    /// It finds the folders in `Mods` itself (DX); the others load what their lists name.
    pub finds: bool,
    /// Where extra stages go, inside the game: "Mods/Stages", "Stages" ("": nowhere).
    pub stages: String,
    /// How many characters it takes (0: it can't load them).
    pub slots: u32,
    /// The next free folder for a menu theme: "CustomTheme2" ("": it takes none).
    pub theme: String,
}

const CHARACTERS: &str = "Characters";
/// The size of Release 7's program, for a copy whose folder has another name.
const RELEASE_7: u64 = 6_107_136;
/// What DX makes in its Mods folder that isn't a mod.
const DX_OWN: [&str; 2] = ["custom music", "debug"];

/// Is the game's folder `at` (in `root`) a Sonic World that loads mods?
pub(super) fn detect(root: &Path, at: &str, dirs: &[String], files: &[String]) -> Option<Place> {
    let has = |n: &str| dirs.iter().any(|d| d.eq_ignore_ascii_case(n));
    let here = |rel: &str| as_on_disk(root, &join(at, rel));
    if has("Data") && root.join(here("Data/Base Mods")).is_dir() {
        return Some(Place { folder: here("Mods"), world: Some(World { finds: true, slots: 64, ..Default::default() }), ..Default::default() });
    }
    if !has("Mods") {
        return None;
    }
    let (text, _) = decode(fs::read(root.join(here("Mods/Characters/Characters.xml"))).ok()?);
    text.rfind("</list>")?;
    let most = chars(&text).iter().map(|c| c.slot).max().unwrap_or(0);
    let demo = files.iter().any(|f| f.eq_ignore_ascii_case("Sonic World DX.exe"));
    let folder = here("Mods");
    let stages = ["Mods/Stages", "Stages"].iter().map(|s| here(s)).find(|s| root.join(as_on_disk(root, &join(s, "Stages.xml"))).is_file()).unwrap_or_default();
    let named = root.join(at).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let words: Vec<&str> = named.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let release = |n: &str| words.contains(&format!("r{n}").as_str()) || words.windows(2).any(|w| w == ["release", n]);
    let program = |size: u64| files.iter().any(|f| f.to_lowercase().ends_with(".exe") && fs::metadata(root.join(join(at, f))).is_ok_and(|m| m.len() == size));
    let slots = if demo {
        0
    } else if has("StagesOfficial") {
        165
    } else if release("7") || program(RELEASE_7) {
        6
    } else if release("8") {
        27
    } else {
        most.max(26)
    };
    let theme = if demo {
        String::new()
    } else {
        let taken = names_in(&root.join(here("Mods/MenuThemes"))).0;
        (1..).map(|n| format!("CustomTheme{n}")).find(|t| !taken.iter().any(|x| x.eq_ignore_ascii_case(t))).unwrap_or_default()
    };
    let kinds = names_in(&root.join(&folder)).0.into_iter().filter(|n| KINDS.contains(&n.to_lowercase().as_str())).collect();
    Some(Place { folder, kinds, world: Some(World { finds: false, stages, slots, theme }), ..Default::default() })
}

/// Files beside the mods that belong to the game: its lists, notes for modders, what it made.
/// `inside`: the place in the folder the mods are in; `sorted`: that starts with a sorting folder.
pub(super) fn is_games_own(world: &World, inside: &str, sorted: bool) -> bool {
    let parts = inside.split('/').count();
    parts == 1 || (sorted && parts == 2) || (world.finds && DX_OWN.contains(&inside.split('/').next().unwrap_or_default().to_lowercase().as_str()))
}

// ---------------------------------------------------------------- what's in a download

#[derive(Debug, Clone, Copy, PartialEq)]
enum What {
    Character,
    Stage,
    Costumes,
    Theme,
    /// A theme for Release 7 to 10, which only has pictures and music.
    OldTheme,
    Voice,
}

/// The mods in a download: their folder in it, and what each is. The outermost folder counts (a
/// character's own voice isn't a voice pack).
fn units(rels: &[String]) -> Vec<(String, What)> {
    let low: HashSet<String> = rels.iter().map(|r| r.to_lowercase()).collect();
    let mut found: Vec<(String, What)> = vec![];
    for r in rels {
        let (dir, name) = r.rsplit_once('/').unwrap_or(("", r));
        let beside = |n: &str| low.contains(&join(&dir.to_lowercase(), n));
        let within = |n: &str| low.iter().any(|x| x.starts_with(&format!("{}/", join(&dir.to_lowercase(), n))));
        let what = match name.to_lowercase().as_str() {
            "character.xml" => What::Character,
            "stage.xml" | "act1.xml" => What::Stage,
            "costumes.xml" => What::Costumes,
            "settings.xml" if within("interface") || within("sounds") => What::Theme,
            "background.png" if beside("logo.png") || beside("buttons.png") || beside("menu.ogg") => What::OldTheme,
            "jump1.ogg" => What::Voice,
            _ => continue,
        };
        found.push((dir.to_string(), what));
    }
    let dirs: Vec<String> = found.iter().map(|f| f.0.clone()).collect();
    found.retain(|(d, _)| !dirs.iter().any(|o| o != d && (o.is_empty() || d.starts_with(&format!("{o}/")))));
    // one folder, several signs (stage.xml and act1.xml): once
    let mut seen = HashSet::new();
    found.retain(|(d, _)| seen.insert(d.clone()));
    found
}

/// A folder name the game's lists can hold.
fn plain(name: &str) -> String {
    let s: String = clean(name).replace('&', "and").chars().filter(|c| !"\"'<>".contains(*c)).map(|c| if c.is_ascii() { c } else { '_' }).collect();
    let s = s.trim().to_string();
    if s.is_empty() { "Mod".into() } else { s }
}

/// Lay a download out as this Sonic World wants it: (each file and its place in the game, what to
/// say about it). None: there's nothing in it that says what it is.
#[allow(clippy::type_complexity)]
pub(super) fn lay_out(place: &Place, world: &World, files: &[(PathBuf, String)], shown: &str, name: &str) -> Result<Option<(Vec<(PathBuf, String)>, String)>> {
    let rels: Vec<String> = files.iter().map(|f| f.1.clone()).collect();
    let units = units(&rels);
    if units.is_empty() {
        return Ok(None);
    }
    let sorted = |k: &str| join(&place.folder, kind_of(place, k).unwrap_or(k));
    let (mut out, mut notes, mut used) = (vec![], vec![], HashSet::new());
    let mut theme: u32 = world.theme.trim_start_matches("CustomTheme").parse().unwrap_or(1);
    for (dir, what) in &units {
        let own = plain(if dir.is_empty() { name } else { dir.rsplit('/').next().unwrap_or(dir) });
        let to = match what {
            What::OldTheme if world.finds => bail!("{shown} is a menu theme for Release 7 to 10. DX can't load it as it is: it has to be converted (the SWDX modding guide tells how)"),
            _ if world.finds => join(&place.folder, &own),
            What::Character if world.slots == 0 => bail!("{shown} is a character, and this demo of Sonic World can't load those (its own manual says so). Add it to another version: DX 1.2.4 and Release 7 to 10 can"),
            What::Character => join(&sorted(CHARACTERS), &own),
            What::Stage if world.stages.is_empty() => bail!("{shown} is a stage, and this version has no list of extra stages to add it to"),
            What::Stage => join(&world.stages, &own),
            What::Voice => join(&sorted("Voices"), &own),
            What::OldTheme if !world.theme.is_empty() => {
                theme += 1;
                join(&sorted("MenuThemes"), &format!("CustomTheme{}", theme - 1))
            }
            What::Costumes | What::Theme | What::OldTheme => bail!("{shown} is {} for Sonic World DX: this version can't load it. Add it to DX", if *what == What::Costumes { "a costume" } else { "a menu theme" }),
        };
        if !used.insert(to.to_lowercase()) {
            bail!("{shown} holds two mods called {own}. Unpack it, and add the one you want");
        }
        if *what == What::Voice {
            notes.push(if world.finds {
                format!("To hear it, name it in the game's Mods/mods.xml under the character it's for, such as <son folder=\"{own}\"/> for Sonic")
            } else {
                format!("To hear it, name it in the game's Mods/Voices/Voices.xml with the number of the character it's for, such as <char no=\"1\" folder=\"{own}\"/> for Sonic")
            });
        }
        let at = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        out.extend(files.iter().filter_map(|(p, r)| Some((p.clone(), join(&to, r.strip_prefix(&at)?)))));
    }
    let extra = |r: &&String| !["png", "jpg", "xml"].contains(&ext(r).as_str()) && !DOCS.contains(&ext(r).as_str()) && !units.iter().any(|(d, _)| d.is_empty() || r.starts_with(&format!("{d}/")));
    let left: Vec<&String> = rels.iter().filter(extra).collect();
    if !left.is_empty() {
        notes.insert(0, if left.len() == 1 { "1 file that belongs to no mod in it was left out".to_string() } else { format!("{} files that belong to no mod in it were left out", left.len()) });
    }
    Ok(Some((out, notes.join(". "))))
}

// ---------------------------------------------------------------- the game's lists

/// The lists were written on Windows, some not in UTF-8. (the text, was it something else)
fn decode(b: Vec<u8>) -> (String, bool) {
    match String::from_utf8(b) {
        Ok(s) => (s, false),
        Err(e) => (e.into_bytes().iter().map(|&c| c as char).collect(), true),
    }
}

fn encode(s: &str, one_byte: bool) -> Vec<u8> {
    if one_byte { s.chars().map(|c| u8::try_from(c as u32).unwrap_or(b'_')).collect() } else { s.as_bytes().to_vec() }
}

/// `<char slot="1" folder="ori1"/>`: where it is in the text, and its values.
struct Tag {
    at: Range<usize>,
    values: Vec<(String, Range<usize>)>,
}

fn tags(text: &str, name: &str) -> Vec<Tag> {
    let mut out = vec![];
    let mut i = 0;
    while let Some(p) = text[i..].find('<') {
        let from = i + p;
        let rest = &text[from..];
        if rest.starts_with("<!--") {
            i = rest.find("-->").map_or(text.len(), |e| from + e + 3);
            continue;
        }
        let Some(e) = rest.find('>') else { break };
        i = from + e + 1;
        let Some(inner) = text[from + 1..i - 1].strip_prefix(name).filter(|r| r.starts_with(char::is_whitespace)) else { continue };
        let start = i - 1 - inner.len();
        let (mut values, mut at) = (vec![], 0);
        while let Some(eq) = inner[at..].find('=').map(|e| at + e) {
            let key = inner[at..eq].trim().to_lowercase();
            let Some(open) = inner[eq..].find(['"', '\'']).map(|q| eq + q) else { break };
            let quote = &inner[open..open + 1];
            let Some(close) = inner[open + 1..].find(quote).map(|c| open + 1 + c) else { break };
            values.push((key, start + open + 1..start + close));
            at = close + 1;
        }
        out.push(Tag { at: from..i, values });
    }
    out
}

impl Tag {
    fn place(&self, key: &str) -> Option<Range<usize>> {
        self.values.iter().find(|v| v.0 == key).map(|v| v.1.clone())
    }
}

/// A line of Characters.xml.
struct Char {
    slot: u32,
    folder: String,
    at: Range<usize>,
    folder_at: Range<usize>,
}

fn chars(text: &str) -> Vec<Char> {
    tags(text, "char")
        .into_iter()
        .filter_map(|t| {
            let (s, f) = (t.place("slot")?, t.place("folder")?);
            Some(Char { slot: text[s].trim().parse().ok()?, folder: text[f.clone()].to_string(), at: t.at, folder_at: f })
        })
        .collect()
}

/// `ori1` to `ori6`: the examples every release came with.
fn is_sample(folder: &str) -> bool {
    folder.to_lowercase().strip_prefix("ori").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The slots a new character can have, the best first: free ones (or whose folder isn't there),
/// then a second slot of an example, then the examples' own, the last one first.
fn open_slots(list: &[Char], slots: u32, there: &dyn Fn(&str) -> bool) -> Vec<u32> {
    let who = |s: u32| list.iter().filter(|c| c.slot == s).map(|c| c.folder.as_str()).rfind(|f| there(f));
    let (mut free, mut again, mut own, mut seen) = (vec![], vec![], vec![], HashSet::new());
    for s in 1..=slots {
        match who(s) {
            None => free.push(s),
            Some(f) if is_sample(f) && !seen.insert(f.to_lowercase()) => again.push(s),
            Some(f) if is_sample(f) => own.push(s),
            Some(_) => {}
        }
    }
    own.reverse();
    free.into_iter().chain(again).chain(own).collect()
}

/// Put a line in a list, before its end.
fn add_line(text: &mut String, end: &str, line: &str) -> Result<()> {
    let at = text.rfind(end).with_context(|| format!("it has no {end}"))?;
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    if start > 0 && text[start..at].trim().is_empty() {
        text.insert_str(start, &format!("\t{line}{nl}"));
    } else {
        text.insert_str(at, &format!("{nl}\t{line}{nl}"));
    }
    Ok(())
}

/// Take a tag out, its line too when nothing else is on it.
fn cut(text: &mut String, at: Range<usize>) {
    let start = text[..at.start].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at.end..].find('\n').map_or(text.len(), |i| at.end + i + 1);
    if text[start..at.start].trim().is_empty() && text[at.end..end].trim().is_empty() {
        text.replace_range(start..end, "");
    } else {
        text.replace_range(at, "");
    }
}

/// The part of `path` below `dir`, whatever the capitals.
fn below<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let (head, rest) = (path.get(..dir.len())?, path.get(dir.len()..)?);
    head.eq_ignore_ascii_case(dir).then(|| rest.strip_prefix('/')).flatten()
}

/// The character or stage a file marks: `Mods/Characters/Shadow/Character.xml` → Shadow.
fn marked(place: &Place, world: &World, path: &str) -> Option<(What, String)> {
    let one = |rest: &str, marks: &[&str]| rest.split_once('/').filter(|(_, f)| marks.iter().any(|m| f.eq_ignore_ascii_case(m))).map(|(d, _)| d.to_string());
    if world.finds {
        return None;
    }
    if let Some(n) = below(path, &join(&place.folder, CHARACTERS)).and_then(|r| one(r, &["Character.xml"])) {
        return Some((What::Character, n));
    }
    if world.stages.is_empty() {
        return None;
    }
    below(path, &world.stages).and_then(|r| one(r, &["Stage.xml", "Act1.xml"])).map(|n| (What::Stage, n))
}

fn characters_list(root: &Path, place: &Place) -> String {
    as_on_disk(root, &format!("{}/{CHARACTERS}/Characters.xml", place.folder))
}

/// The game's lists that `sync` may change.
pub(super) fn lists(root: &Path, place: &Place) -> Vec<String> {
    let Some(w) = place.world.as_ref().filter(|w| !w.finds) else { return vec![] };
    let mut v = vec![characters_list(root, place)];
    if !w.stages.is_empty() {
        v.push(as_on_disk(root, &join(&w.stages, "Stages.xml")));
    }
    v
}

fn is_there(root: &Path, place: &Place, folder: &str) -> bool {
    !folder.trim().is_empty() && root.join(as_on_disk(root, &format!("{}/{CHARACTERS}/{folder}/Character.xml", place.folder))).is_file()
}

/// Is there room for the characters among `paths`, files about to be added?
pub(super) fn check_room(root: &Path, place: &Place, paths: &[&str]) -> Result<()> {
    let Some(w) = place.world.as_ref().filter(|w| !w.finds && w.slots > 0) else { return Ok(()) };
    let mut new: Vec<String> = paths.iter().filter_map(|p| marked(place, w, p)).filter(|m| m.0 == What::Character).map(|m| m.1).collect();
    if new.is_empty() {
        return Ok(());
    }
    let p = characters_list(root, place);
    let (text, _) = decode(fs::read(root.join(&p)).with_context(|| format!("cannot read the game's list of characters ({p})"))?);
    if !text.contains("</list>") {
        bail!("the game's list of characters ({p}) can't be read, so nothing was added to it");
    }
    let list = chars(&text);
    new.retain(|n| !list.iter().any(|c| c.slot <= w.slots && c.folder.eq_ignore_ascii_case(n)));
    let open = open_slots(&list, w.slots, &|f| is_there(root, place, f)).len();
    if new.len() > open {
        bail!("this version takes {} characters, and {} in use: remove one of them first", w.slots, if open == 0 { "every slot is".to_string() } else { format!("only {open} aren't") });
    }
    Ok(())
}

/// What `sync` did.
#[derive(Default)]
pub(super) struct Synced {
    /// The lists that changed.
    pub lists: Vec<String>,
    /// Where the new ones are, to tell.
    pub said: Vec<String>,
}

/// Make the game's lists in `root` name the mods that were added (and are there), and no longer
/// those that were removed. Everything else in them stays as it is. `extra`: files of mods to name
/// too, that aren't in the notes.
pub(super) fn sync(root: &Path, place: &Place, notes: &Notes, extra: &[String]) -> Result<Synced> {
    let mut done = Synced::default();
    let Some(w) = place.world.as_ref().filter(|w| !w.finds) else { return Ok(done) };
    let mut want: Vec<(What, String)> = vec![];
    for p in notes.mods.iter().flat_map(|m| m.files.iter().map(|f| f.path.as_str())).chain(extra.iter().map(|s| s.as_str())) {
        if let Some(m) = marked(place, w, p).filter(|_| root.join(p).is_file()) {
            if !want.iter().any(|x| x.0 == m.0 && x.1.eq_ignore_ascii_case(&m.1)) {
                want.push(m);
            }
        }
    }
    let gone: Vec<(What, String)> = notes.gone.iter().filter(|x| !root.join(&x.path).is_file()).filter_map(|x| marked(place, w, &x.path)).filter(|m| !want.iter().any(|x| x.0 == m.0 && x.1.eq_ignore_ascii_case(&m.1))).collect();
    let of = |what: What, v: &[(What, String)]| -> Vec<String> { v.iter().filter(|m| m.0 == what).map(|m| m.1.clone()).collect() };

    if w.slots > 0 {
        let (new, old) = (of(What::Character, &want), of(What::Character, &gone));
        edit(root, &characters_list(root, place), !new.is_empty() || !old.is_empty(), &mut done.lists, |text| {
            for n in &old {
                while let Some(c) = chars(text).into_iter().find(|c| c.folder.eq_ignore_ascii_case(n)) {
                    // the example that was in that slot is back in it
                    let sample = format!("ori{}", c.slot);
                    if c.slot <= 6 && !c.folder.eq_ignore_ascii_case(&sample) && is_there(root, place, &sample) {
                        text.replace_range(c.folder_at, &sample);
                    } else {
                        cut(text, c.at);
                    }
                }
            }
            for n in &new {
                let list = chars(text);
                if list.iter().any(|c| c.slot <= w.slots && c.folder.eq_ignore_ascii_case(n)) {
                    continue;
                }
                let Some(slot) = open_slots(&list, w.slots, &|f| is_there(root, place, f)).first().copied() else { continue };
                let mut lines: Vec<Char> = list.into_iter().filter(|c| c.slot == slot).collect();
                let instead = lines.last().map(|c| c.folder.clone()).filter(|f| is_sample(f) && is_there(root, place, f));
                match lines.pop() {
                    Some(c) => text.replace_range(c.folder_at, n),
                    None => add_line(text, "</list>", &format!("<char slot=\"{slot}\" folder=\"{n}\"/>"))?,
                }
                done.said.push(match instead {
                    Some(s) => format!("{n} has character slot {slot} (the example {s} was in it)"),
                    None => format!("{n} has character slot {slot}"),
                });
            }
            Ok(())
        })?;
    }
    if !w.stages.is_empty() {
        let (new, old) = (of(What::Stage, &want), of(What::Stage, &gone));
        let named = |text: &str, n: &str| tags(text, "stage").into_iter().find(|t| t.place("name").is_some_and(|r| text[r].eq_ignore_ascii_case(n))).map(|t| t.at);
        edit(root, &as_on_disk(root, &join(&w.stages, "Stages.xml")), !new.is_empty() || !old.is_empty(), &mut done.lists, |text| {
            for n in &old {
                while let Some(at) = named(text, n) {
                    cut(text, at);
                }
            }
            for n in &new {
                if named(text, n).is_none() {
                    add_line(text, "</stagelist>", &format!("<stage name=\"{n}\"/>"))?;
                    done.said.push(format!("{n} is in its list of stages"));
                }
            }
            Ok(())
        })?;
    }
    Ok(done)
}

/// Change a list, all or nothing; `changed` gets its name when it's different now.
fn edit(root: &Path, rel: &str, needed: bool, changed: &mut Vec<String>, f: impl FnOnce(&mut String) -> Result<()>) -> Result<()> {
    if !needed {
        return Ok(());
    }
    let p = root.join(rel);
    let (before, one_byte) = decode(fs::read(&p).with_context(|| format!("cannot read the game's own list, {rel}"))?);
    let mut text = before.clone();
    f(&mut text).with_context(|| format!("the game's own list, {rel}, can't be changed"))?;
    if text != before {
        let part = p.with_file_name(format!(".{}.steam-fan-part", p.file_name().context("no name")?.to_string_lossy()));
        fs::write(&part, encode(&text, one_byte)).with_context(|| format!("cannot write {}", part.display()))?;
        fs::rename(&part, &p)?;
        changed.push(rel.to_string());
    }
    Ok(())
}

/// The characters and stages the lists in `old` name that `new` has the files of: their marks'
/// paths, for `sync`. (A fresh copy of the game comes with the lists it was made with.)
pub(super) fn still_named(old: &Path, old_place: &Place, new: &Path, new_place: &Place) -> Vec<String> {
    let (Some(a), Some(b)) = (&old_place.world, &new_place.world) else { return vec![] };
    if a.finds || b.finds {
        return vec![];
    }
    let read = |rel: String| fs::read(old.join(rel)).map(|b| decode(b).0).unwrap_or_default();
    let mut out = vec![];
    for c in chars(&read(characters_list(old, old_place))) {
        if !is_sample(&c.folder) && is_there(new, new_place, &c.folder) {
            out.push(as_on_disk(new, &format!("{}/{CHARACTERS}/{}/Character.xml", new_place.folder, c.folder)));
        }
    }
    if !a.stages.is_empty() && !b.stages.is_empty() {
        let text = read(as_on_disk(old, &join(&a.stages, "Stages.xml")));
        for n in tags(&text, "stage").iter().filter_map(|t| t.place("name")).map(|r| &text[r]).filter(|n| !n.trim().is_empty()) {
            out.extend(["Stage.xml", "Act1.xml"].iter().map(|m| as_on_disk(new, &format!("{}/{n}/{m}", b.stages))).find(|p| new.join(p).is_file()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIX: &str = "<?xml version=\"1.0\"?>\r\n<list>\r\n\t<char slot=\"1\" folder=\"ori1\"/>\r\n\t<char slot=\"2\" folder=\"ori2\"/>\r\n</list>";

    #[test]
    fn lists_are_read_and_changed_without_touching_the_rest() {
        let list = chars("<list><!-- <char slot=\"9\" folder=\"no\"/> --><char slot='3' folder='A b'/><character slot=\"4\" folder=\"x\"/>\n<char  folder=\"c\" slot=\" 5 \" /></list>");
        assert_eq!(list.iter().map(|c| (c.slot, c.folder.as_str())).collect::<Vec<_>>(), [(3, "A b"), (5, "c")]);
        let mut t = SIX.to_string();
        add_line(&mut t, "</list>", "<char slot=\"3\" folder=\"New\"/>").unwrap();
        assert_eq!(t, SIX.replace("</list>", "\t<char slot=\"3\" folder=\"New\"/>\r\n</list>"));
        let c = chars(&t).pop().unwrap();
        cut(&mut t, c.at);
        assert_eq!(t, SIX);
        // Ultimate's has a stray sign in it, and another could be on one line
        let mut u = "<?xml version=\"1.0\"?>\n<list>\\\n</list>".to_string();
        add_line(&mut u, "</list>", "<x/>").unwrap();
        assert_eq!(u, "<?xml version=\"1.0\"?>\n<list>\\\n\t<x/>\n</list>");
        let mut one = "<list></list>".to_string();
        add_line(&mut one, "</list>", "<x/>").unwrap();
        assert_eq!(one, "<list>\n\t<x/>\n</list>");
        assert!(add_line(&mut "<other/>".to_string(), "</list>", "<x/>").is_err());
        // not UTF-8: every byte stays
        let raw = b"<list>\xe9</list>".to_vec();
        let (s, one_byte) = decode(raw.clone());
        assert_eq!(encode(&s, one_byte), raw);
    }

    #[test]
    fn a_new_character_gets_a_free_slot_before_an_examples() {
        let list = |v: &[(u32, &str)]| -> Vec<Char> { v.iter().map(|(s, f)| Char { slot: *s, folder: f.to_string(), at: 0..0, folder_at: 0..0 }).collect() };
        let there = |f: &str| f != "lost";
        // Release 10: six examples, 26 slots
        let six: Vec<(u32, &str)> = vec![(1, "ori1"), (2, "ori2"), (3, "ori3"), (4, "ori4"), (5, "ori5"), (6, "ori6")];
        assert_eq!(open_slots(&list(&six), 26, &there)[..2], [7, 8]);
        // Release 7: only those six, the last one goes first
        assert_eq!(open_slots(&list(&six), 6, &there), [6, 5, 4, 3, 2, 1]);
        // Release 9: the examples again and again
        let mut nine = six.clone();
        nine.extend([(7, "ori1"), (8, "Mighty"), (9, "lost"), (10, "ori4")]);
        assert_eq!(open_slots(&list(&nine), 10, &there), [9, 7, 10, 6, 5, 4, 3, 2, 1]);
        assert_eq!(open_slots(&list(&[(1, "Ray"), (2, "Mighty")]), 2, &there), Vec::<u32>::new());
    }

    #[test]
    fn what_a_download_holds_is_told_by_its_files() {
        let u = |v: &[&str]| units(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(u(&["Pack/Shadow/Character.xml", "Pack/Shadow/voice/jump1.ogg", "Pack/Rouge/character.XML", "Pack/readme.txt"]), [("Pack/Shadow".into(), What::Character), ("Pack/Rouge".into(), What::Character)]);
        assert_eq!(u(&["Green Hill/Stage.xml", "Green Hill/act1.xml", "Green Hill/Media/x.png"]), [("Green Hill".into(), What::Stage)]);
        assert_eq!(u(&["settings.xml", "Interface/Logo.png"]), [(String::new(), What::Theme)]);
        assert_eq!(u(&["T/Background.png", "T/Logo.png", "T/Menu.ogg"]), [("T".into(), What::OldTheme)]);
        assert_eq!(u(&["son/jump1.ogg", "son/jump2.ogg"]), [("son".into(), What::Voice)]);
        assert!(u(&["a/settings.xml", "b.txt", "pics/background.png"]).is_empty());
        assert_eq!(plain("Tails & \"Cream\" é"), "Tails and Cream _");
    }
}
