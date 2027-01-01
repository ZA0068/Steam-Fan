//! A game's programs: its own, and the ones for other systems beside it.
//!
//! A game on the shelf has one program of its own (most recomps' are for Linux, most fan games'
//! for Windows). For another system only what's different is kept: that program, its own files, and
//! what was built for it. That's on the shelf in `windows/<kind>/<the game's folder>/` (or `linux/`,
//! `mac/`), beside the games and not in them, so no PC gets what it can't use and an update of the
//! one never touches the other. The game's files (gigabytes) are there once, and all of them use
//! them.
//!
//! A PC gets both together from Steam-Fan-Server: the game's folder (`shared`), and its own system's
//! files over it. To it that's one game with a program it can start. They go along when the game is
//! moved, renamed or thrown away.

use crate::config::Config;
use crate::db::Db;
use crate::integrity::Manifest;
use crate::shelf::{self, Game, Platform};
use crate::transfer::{self, human, Cancel, Progress};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What a server that keeps them says it knows. (Before, they were for Windows only.)
pub const FEATURE: &str = "programs";

/// A system a program is for.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
#[serde(rename_all = "lowercase")]
pub enum System {
    Linux,
    Windows,
    Mac,
}

impl System {
    pub const ALL: [System; 3] = [System::Linux, System::Windows, System::Mac];

    /// Their folder on the shelf, and what a PC adds when it asks the server for a game's files
    /// (`&system=windows`).
    pub fn key(self) -> &'static str {
        match self {
            System::Linux => "linux",
            System::Windows => "windows",
            System::Mac => "mac",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            System::Linux => "Linux",
            System::Windows => "Windows",
            System::Mac => "Mac",
        }
    }

    pub fn from_key(s: &str) -> Option<System> {
        let s = s.to_lowercase();
        System::ALL.into_iter().find(|x| x.key() == s).or((s == "macos").then_some(System::Mac))
    }

    pub fn platform(self) -> Platform {
        match self {
            System::Linux => Platform::Linux,
            System::Windows => Platform::Windows,
            System::Mac => Platform::Mac,
        }
    }

    /// This PC's. (`STEAM_FAN_SYSTEM=windows`: a Linux PC that gets what a Windows PC would, to try
    /// a Windows program through Proton.)
    pub fn here() -> System {
        let asked = std::env::var("STEAM_FAN_SYSTEM").ok().and_then(|v| System::from_key(&v));
        asked.unwrap_or(if crate::platform::WINDOWS { System::Windows } else if crate::platform::MACOS { System::Mac } else { System::Linux })
    }

    /// Whose programs it starts, the best first: Linux has Proton, a Mac has Wine.
    fn runs(self) -> &'static [System] {
        match self {
            System::Linux => &[System::Linux, System::Windows],
            System::Windows => &[System::Windows],
            System::Mac => &[System::Mac, System::Windows],
        }
    }
}

/// The system a game's own program is for. None: it has none (or is no game with one).
pub fn own(g: &Game) -> Option<System> {
    if !g.kind.is_program() {
        return None;
    }
    match g.platform {
        Platform::Linux => Some(System::Linux),
        Platform::Mac => Some(System::Mac),
        Platform::Windows if !g.program.is_empty() => Some(System::Windows),
        _ => None,
    }
}

/// Of the programs beside a game's own (`have`), the one a PC with `system` takes. None: the game's
/// own is best there, or none fits.
pub fn best(system: System, own: Option<System>, have: impl Fn(System) -> bool) -> Option<System> {
    system.runs().iter().copied().take_while(|s| own != Some(*s)).find(|s| have(*s))
}

/// What Steam-Fan knows about one, in its folder.
const NOTES: &str = ".steam-fan-windows.json";

static CHANGING: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Notes {
    program: String,
    sums: Manifest,
}

fn notes(dir: &Path) -> Option<Notes> {
    serde_json::from_slice(&fs::read(dir.join(NOTES)).ok()?).ok()
}

fn write_notes(dir: &Path, n: &Notes) -> Result<()> {
    let part = dir.join(format!("{NOTES}.steam-fan-part"));
    fs::write(&part, serde_json::to_vec(n)?)?;
    fs::rename(&part, dir.join(NOTES))?;
    Ok(())
}

// ---------------------------------------------------------------- this PC

/// Does this PC take another system's program than the game's own? Only from a server: that puts
/// the two together.
pub fn here(cfg: &Config) -> bool {
    System::here() != System::Linux && cfg.server_mode()
}

/// Can this PC play it, as far as its program goes?
pub fn plays(g: &Game) -> bool {
    let runs = |s| System::here().runs().contains(&s);
    !g.program.is_empty()
        && match g.platform {
            Platform::Linux => runs(System::Linux),
            Platform::Mac => runs(System::Mac),
            _ => true,
        }
}

/// Why it can't.
pub const NONE_YET: &str = "the shelf has no program of it for this system: one has to be added first (on its page under Programs, on the PC that keeps the shelf)";

// ---------------------------------------------------------------- on the shelf

/// Where a game's program for `sys` is, beside the game.
pub fn dir(cfg: &Config, g: &Game, sys: System) -> PathBuf {
    cfg.shelf().join(sys.key()).join(g.kind.folder()).join(&g.rel)
}

/// Their folders on the shelf, whether there or not.
pub fn dirs(cfg: &Config, g: &Game) -> Vec<(System, PathBuf)> {
    System::ALL.into_iter().map(|s| (s, dir(cfg, g, s))).collect()
}

/// The program for `sys`, when the shelf has one beside the game's own. (Put there by hand: found by
/// looking.)
pub fn program(cfg: &Config, g: &Game, sys: System) -> Option<String> {
    if !g.kind.is_program() || own(g) == Some(sys) {
        return None;
    }
    let d = dir(cfg, g, sys);
    if !d.is_dir() {
        return None;
    }
    notes(&d).map(|n| n.program).filter(|p| !p.is_empty() && d.join(p).is_file()).or_else(|| pick(&d, &g.shelf_path(cfg), g, sys))
}

/// Every one beside its own.
pub fn all(cfg: &Config, g: &Game) -> BTreeMap<System, String> {
    System::ALL.into_iter().filter_map(|s| Some((s, program(cfg, g, s)?))).collect()
}

/// Its folder, when the shelf has one.
pub fn there(cfg: &Config, g: &Game, sys: System) -> Option<PathBuf> {
    program(cfg, g, sys).map(|_| dir(cfg, g, sys))
}

/// What a PC that asks (`system`, as it says it) gets with the game's own files.
pub fn for_pc(cfg: &Config, g: &Game, system: &str) -> Option<(System, PathBuf)> {
    let sys = best(System::from_key(system)?, own(g), |s| program(cfg, g, s).is_some())?;
    Some((sys, dir(cfg, g, sys)))
}

/// The checksums of its files.
pub fn sums(dir: &Path) -> Option<Manifest> {
    notes(dir).map(|n| n.sums).filter(|m| !m.is_empty())
}

/// The program for `sys` in `d`. The game's own description may name it, too: some are for several.
fn pick(d: &Path, game: &Path, g: &Game, sys: System) -> Option<String> {
    let fits = |p: &String| shelf::made_for(&d.join(p)) == Some(sys.platform());
    crate::recomps::card(game).and_then(|c| c.program_if(d, fits)).or_else(|| shelf::pick_program_for(d, &g.name, sys.platform()))
}

/// Folders where a game for Linux has its programs and tools. Another system's come with its own.
const TOOLS: [&str; 12] = ["usr", "lib", "deps", "tools", "python", "zig", "game-build", "toolchain", "runtime", "prebuilt", "build-linux", "hactool"];

fn top(rel: &str) -> &str {
    rel.split_once('/').map_or("", |(t, _)| t)
}

/// Could this be a program or a library, going by its name? (What's in a console game's files isn't
/// looked at: there are tens of thousands.)
fn maybe_program(rel: &str) -> bool {
    let low = rel.to_lowercase();
    if low.split('/').any(|p| p == "romfs") {
        return false;
    }
    let name = low.rsplit('/').next().unwrap_or(&low);
    name.contains(".so.") || [".so", ".appimage", ".x86_64", ".x86", ".elf", ".bin"].iter().any(|e| name.ends_with(e)) || shelf::no_ending(name)
}

/// A program or library for Linux on a PC? (A console's own programs can have the same format, for
/// another processor. Both versions need those.)
fn for_linux(p: &Path) -> bool {
    use std::io::Read;
    let mut b = [0u8; 20];
    let read = fs::File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok();
    read && &b[..4] == b"\x7fELF" && matches!(u16::from_le_bytes([b[18], b[19]]), 3 | 62)
}

/// Of the files of the game's own folder (`root`), the ones a PC gets that takes another program.
/// `over`: the files that come with that one, which take their place. (Only what's for Linux stays
/// out: a game made with .NET has its `.exe` and `.dll` on every system.)
pub fn shared<'a>(root: &Path, files: &[&'a str], over: &[&str], sys: System) -> HashSet<&'a str> {
    let base = if root.is_file() { root.parent().unwrap_or(root) } else { root };
    let linux: HashSet<&str> = if sys == System::Linux { HashSet::new() } else { files.iter().filter(|f| maybe_program(f) && for_linux(&base.join(f))).copied().collect() };
    let tools: HashSet<&str> = linux.iter().map(|f| top(f)).filter(|t| TOOLS.contains(t)).collect();
    // (on Windows, `Data` and `data` are one folder)
    let over: HashSet<String> = over.iter().map(|f| f.to_lowercase()).collect();
    files.iter().filter(|f| !linux.contains(**f) && !tools.contains(top(f)) && !over.contains(&f.to_lowercase())).copied().collect()
}

/// Is `rel` in the game's own folder, and no program or library?
pub(crate) fn is_shared(root: &Path, rel: &str) -> bool {
    let p = root.join(rel);
    p.is_file() && !for_linux(&p) && !ends(&p, &["exe", "dll", "dylib"])
}

/// The files in there, without a console game's own and the tools.
fn walk(d: &Path) -> impl Iterator<Item = walkdir::DirEntry> {
    walkdir::WalkDir::new(d)
        .max_depth(6)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !(e.file_type().is_dir() && (e.file_name() == "romfs" || (e.depth() == 1 && TOOLS.iter().any(|t| e.file_name() == *t)))))
        .flatten()
        .filter(|e| e.file_type().is_file())
}

fn ends(p: &Path, all: &[&str]) -> bool {
    p.extension().is_some_and(|x| all.iter().any(|a| x.eq_ignore_ascii_case(a)))
}

/// The big pieces the Linux version has built (`data/game/libsuper3d_game.so`), the biggest first.
pub(crate) fn pieces(root: &Path) -> Vec<PathBuf> {
    const BIG: u64 = 20 << 20;
    let size = |e: &walkdir::DirEntry| e.metadata().map_or(0, |m| m.len());
    let mut all: Vec<(u64, PathBuf)> = walk(root)
        .filter(|e| ends(e.path(), &["so"]) && size(e) >= BIG && for_linux(e.path()))
        .filter_map(|e| Some((size(&e), e.path().strip_prefix(root).ok()?.to_path_buf())))
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().map(|(_, p)| p).collect()
}

/// Has the Linux program built a piece that the other one (`over`) has nothing like? Its own setup
/// builds that on a PC with that system, once.
fn missing(root: &Path, over: &Path) -> bool {
    let stem = |p: &Path| {
        let s = p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        s.strip_prefix("lib").map(str::to_string).unwrap_or(s)
    };
    let have: HashSet<String> = walk(over).filter(|e| ends(e.path(), &["dll", "so", "exe", "dylib"])).map(|e| stem(e.path())).collect();
    pieces(root).iter().any(|p| !have.contains(&stem(p)))
}

/// Is what it needs built there? `piece`: the file that says so (inside the game), when known.
pub(crate) fn finished(cfg: &Config, g: &Game, sys: System, piece: Option<&Path>) -> bool {
    let (root, over) = (g.shelf_path(cfg), dir(cfg, g, sys));
    if let Some(p) = piece {
        if crate::recomps::made_there(&over, p) {
            return true;
        }
        if !is_shared(&root, &p.to_string_lossy()) {
            return false;
        }
    }
    !missing(&root, &over)
}

/// One of a game's programs on the shelf.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Program {
    pub system: System,
    /// The game's own: it's replaced by updating the game, and never removed by itself.
    pub own: bool,
    pub program: String,
    /// What's kept for it beside the game (0: the game's own).
    pub size: u64,
    pub files: usize,
    /// Its date (Unix seconds, 0: not known).
    pub built: i64,
    /// It plays right after it's copied to a PC. Otherwise its own setup comes first.
    pub ready: bool,
}

/// For a game's page.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct State {
    pub programs: Vec<Program>,
    /// The system of the PC that asks.
    pub here: System,
    pub free: Option<u64>,
    /// Why the shelf can't be asked now ("": it was).
    pub why: String,
}

impl Default for State {
    fn default() -> State {
        State { programs: vec![], here: System::here(), free: None, why: String::new() }
    }
}

impl State {
    pub fn get(&self, sys: System) -> Option<&Program> {
        self.programs.iter().find(|p| p.system == sys)
    }
    pub fn own(&self) -> Option<System> {
        self.programs.iter().find(|p| p.own).map(|p| p.system)
    }
}

pub fn on_shelf(cfg: &Config, g: &Game) -> Result<State> {
    if !cfg.shelf_online() {
        bail!("the shelf isn't reachable");
    }
    let mut st = State { free: transfer::free_space(&cfg.shelf()), ..Default::default() };
    if let Some(system) = own(g) {
        let recomp = crate::recomps::on_shelf(cfg, g)?;
        let built = transfer::date(&g.shelf_path(cfg).join(&g.program)).unwrap_or(0);
        st.programs.push(Program { system, own: true, program: g.program.clone(), size: 0, files: 0, built, ready: !recomp.builds || recomp.finished });
    }
    for (system, program) in all(cfg, g) {
        let d = dir(cfg, g, system);
        let files: Vec<_> = walkdir::WalkDir::new(&d).into_iter().flatten().filter(|e| e.file_type().is_file() && !ours(e.path())).collect();
        st.programs.push(Program {
            system,
            own: false,
            size: files.iter().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum(),
            files: files.len(),
            built: transfer::date(&d.join(&program)).unwrap_or(0),
            ready: crate::recomps::on_shelf_for(cfg, g, system).map_or_else(|| finished(cfg, g, system, None), |s| s.finished),
            program,
        });
    }
    Ok(st)
}

fn ours(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(".steam-fan"))
}

/// Put what arrived in `from` with the game, as its program for `sys`. One that's there already is
/// replaced, but what was built for it stays.
pub fn put(cfg: &Config, g: &Game, sys: System, from: &Path, mut sums: Manifest) -> Result<String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    needed(g, sys)?;
    let game = g.shelf_path(cfg);
    let program = pick(from, &game, g, sys).with_context(|| format!("there's no {} program in there", sys.name()))?;
    if crate::recomps::knows_more(&game, from, &program) {
        fs::remove_file(from.join(crate::recomps::CARD))?;
        sums.remove(crate::recomps::CARD);
    }
    let to = dir(cfg, g, sys);
    let aside = to.with_file_name(format!("{}.steam-fan-old", to.file_name().context("no name")?.to_string_lossy()));
    if aside.is_dir() {
        // one that was stopped half way: the old one is whole
        if to.exists() {
            fs::remove_dir_all(&to)?;
        }
        fs::rename(&aside, &to)?;
    }
    let old = notes(&to).unwrap_or_default();
    let old_program = self::program(cfg, g, sys).unwrap_or_default();
    let replaced = to.exists();
    if replaced {
        fs::rename(&to, &aside).context("cannot move the old one aside")?;
    }
    let done = crate::library::move_path(from, &to).and_then(|_| {
        if replaced {
            let built = crate::recomps::other_folder(&aside, &game);
            crate::recomp_update::keep_in(&aside, &to, &old_program, &mut sums, Some(&old.sums), built).context("what was built couldn't be put into the new one")?;
        }
        write_notes(&to, &Notes { program: program.clone(), sums })
    });
    if let Err(e) = done {
        let _ = fs::remove_dir_all(&to);
        if replaced {
            let _ = fs::rename(&aside, &to);
        }
        return Err(e);
    }
    let _ = fs::remove_dir_all(&aside);
    let ready = on_shelf(cfg, g).ok().is_some_and(|s| s.get(sys).is_some_and(|p| p.ready));
    let name = sys.name();
    Ok(format!("{} has a {name} program on the shelf ({program}){}", g.full_name(), if ready { String::new() } else { format!(". It isn't set up yet: each {name} PC does that at its first start, until one puts the finished game on the shelf") }))
}

/// What a PC built for it is in its folder now.
pub(crate) fn built(dir: &Path, new: &Manifest) -> Result<()> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut n = notes(dir).unwrap_or_default();
    n.sums.extend(new.iter().map(|(k, v)| (k.clone(), v.clone())));
    write_notes(dir, &n)
}

fn needed(g: &Game, sys: System) -> Result<()> {
    if !g.kind.is_program() {
        bail!("only for games with a program of their own");
    }
    if own(g) == Some(sys) {
        bail!("{}'s own program is for {} already: a newer one goes in with {} under Files", g.full_name(), sys.name(), if g.kind == shelf::Kind::Recomp { "Update…" } else { "Re-download…" });
    }
    Ok(())
}

/// Take it away, into the shelf's trash. The game itself stays.
pub fn take(cfg: &Config, g: &Game, sys: System) -> Result<String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let name = sys.name();
    if own(g) == Some(sys) {
        bail!("{}'s {name} program is the game's own: remove the game instead", g.full_name());
    }
    let d = there(cfg, g, sys).with_context(|| format!("{} has no {name} program on the shelf", g.full_name()))?;
    crate::trash::put_program(cfg, g, sys, &d)?;
    crate::kept::tidy(&cfg.shelf().join(sys.key()), &d);
    Ok(format!("{}'s {name} program is in the shelf's trash for {} days (Settings > Trash puts it back)", g.full_name(), crate::trash::KEEP_DAYS))
}

/// Out of the trash again, to the game (which may have been moved since) or where it was.
pub(crate) fn give_back(cfg: &Config, g: Option<&Game>, was: &str, item: &Path) -> Result<System> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let sys = System::from_key(was.split('/').next().unwrap_or_default()).with_context(|| format!("{was} isn't where programs are kept"))?;
    let to = g.map_or_else(|| cfg.shelf().join(was), |g| dir(cfg, g, sys));
    if to.exists() {
        bail!("it has a {} program again: remove that one first", sys.name());
    }
    crate::library::move_path(item, &to)?;
    Ok(sys)
}

/// The game was moved or renamed.
pub(crate) fn carry(cfg: &Config, old: &Game, new: &Game) -> Result<()> {
    if old.kind.is_program() && new.kind.is_program() {
        for s in System::ALL {
            crate::kept::along(&cfg.shelf().join(s.key()), &dir(cfg, old, s), &dir(cfg, new, s))?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- a PC's part

/// For a game's page. None: it's no game with programs.
pub fn look(cfg: &Config, g: &Game) -> Option<State> {
    if !g.kind.is_program() {
        return None;
    }
    let st = if cfg.server_mode() { crate::remote::programs(cfg, g) } else { on_shelf(cfg, g) };
    Some(st.map(|s| State { here: System::here(), ..s }).unwrap_or_else(|e| State {
        // what this PC knows by itself
        programs: own(g).map(|system| Program { system, own: true, program: g.program.clone(), size: 0, files: 0, built: 0, ready: true }).into_iter().collect(),
        why: format!("{e:#}"),
        ..Default::default()
    }))
}

/// Which systems the programs in there are for. `root`: a folder, or a program alone.
fn made_for(root: &Path, game: &Path, g: &Game) -> Vec<System> {
    if root.is_file() {
        return System::ALL.into_iter().filter(|s| shelf::made_for(root) == Some(s.platform())).collect();
    }
    let found: Vec<(System, usize)> = System::ALL.into_iter().filter_map(|s| Some((s, pick(root, game, g, s)?.matches('/').count()))).collect();
    // (a download for Linux can bring Python, which has a few small programs for Windows deep inside)
    let top = found.iter().map(|(_, n)| *n).min().unwrap_or(0);
    found.into_iter().filter(|(s, n)| *n <= top + 1 || *s == System::Mac).map(|(s, _)| s).collect()
}

/// Which one it's added as.
fn choose(g: &Game, own: Option<System>, found: &[System], asked: Option<System>) -> Result<System> {
    let names = |v: &[System]| v.iter().map(|s| s.name()).collect::<Vec<_>>().join(" and ");
    if let Some(s) = asked {
        if !found.contains(&s) {
            bail!("there's no {} program in there{}", s.name(), if found.is_empty() { String::new() } else { format!(" (it's for {})", names(found)) });
        }
        return Ok(s);
    }
    let others: Vec<System> = found.iter().copied().filter(|s| own != Some(*s)).collect();
    match (&others[..], own) {
        ([one], _) => Ok(*one),
        ([], Some(s)) if found.contains(&s) => {
            needed(&Game { platform: s.platform(), ..g.clone() }, s)?;
            Ok(s)
        }
        ([], _) => bail!("there's no program in there that a PC can start (.exe, .AppImage, .dmg…)"),
        (many, _) => bail!("it has programs for {}: add each one's own download", names(many)),
    }
}

/// Add a game's program for another system, or replace it: the project's download (an archive, a
/// folder, or the program alone), or a whole folder where it was set up. What it's for is worked out
/// (`asked`: said). Files the game has already aren't sent, nor saves and settings.
#[allow(clippy::too_many_arguments)]
pub fn add(cfg: &Config, db: &mut Db, g: &Game, source: &Path, asked: Option<System>, cancel: &Cancel, status: &mut dyn FnMut(&str), cb: &mut dyn FnMut(&Progress)) -> Result<String> {
    if !g.kind.is_program() {
        bail!("only for games with a program of their own");
    }
    if g.packed {
        bail!("{} is still packed: its own program isn't known yet", g.full_name());
    }
    let st = if cfg.server_mode() { crate::remote::programs(cfg, g)? } else { on_shelf(cfg, g)? };
    // (on this PC the game may be known by another system's program)
    let own = st.own();
    let g = &Game { platform: own.map_or(g.platform, System::platform), ..g.clone() };
    if !source.exists() {
        bail!("{} isn't there", source.display());
    }
    let unpacked = if crate::import::is_archive(source) {
        status("unpacking on this PC");
        Some(crate::import::unpack_with(source, cancel, cb)?)
    } else {
        None
    };
    let root = unpacked.as_ref().map_or_else(|| source.to_path_buf(), |u| u.root.clone());
    let sys = choose(g, own, &made_for(&root, &g.shelf_path(cfg), g), asked)?;
    let files = if root.is_file() {
        let name = root.file_name().context("no name")?.to_string_lossy().into_owned();
        crate::folder_stream::Sender::one(&root, &name)?
    } else {
        status("looking what the game has already");
        let has: HashMap<String, (u64, i64, Option<String>)> = if cfg.server_mode() {
            crate::remote::own_files(cfg, g)?.into_iter().map(|f| (f.path, (f.size, f.mtime, f.sha256))).collect()
        } else {
            let sums = crate::integrity::read(&crate::integrity::manifest_path(cfg, g)).unwrap_or_default();
            crate::recomp_update::list(&g.shelf_path(cfg))?.into_iter().map(|f| (f.path.clone(), (f.size, f.mtime, sums.get(&f.path).map(|s| s.1.clone())))).collect()
        };
        let same = |rel: &Path| {
            let Some((size, at, sum)) = has.get(&rel.to_string_lossy().replace('\\', "/")) else { return false };
            let p = root.join(rel);
            fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() == *size)
                && (transfer::date(&p) == Some(*at) || sum.as_ref().is_some_and(|s| crate::integrity::hash_file(&p, cancel, &mut |_| {}).is_ok_and(|h| h.eq_ignore_ascii_case(s))))
        };
        let (stays, player) = (crate::recomps::stays_here(&root), crate::recomps::players(&root));
        let skip = |rel: &Path| stays(rel) || player(rel) || crate::integrity::ours(&rel.to_string_lossy().replace('\\', "/")) || same(rel);
        crate::folder_stream::Sender::part(&root, "", &skip)?
    };
    if cancel.is_cancelled() {
        bail!("stopped");
    }
    let size = files.file_bytes();
    if let Some(free) = st.free.filter(|f| *f < size) {
        bail!("not enough space on the shelf: it needs {}, {} free", human(size), human(free));
    }
    let msg = if cfg.server_mode() {
        status("sending it to the server");
        crate::remote::program_send(cfg, g, sys, files, cancel, cb)?
    } else {
        status("putting it on the shelf");
        let there = crate::mods::Arriving::new(cfg)?;
        let mut files = files;
        let sums = crate::folder_stream::receive(&mut files, there.dir(), cancel, cb)?;
        put(cfg, g, sys, there.dir(), sums)?
    };
    db.log(&g.id, &msg);
    changed(cfg, db);
    // a copy on this PC has the other program: it gets this one too
    let there = crate::library::is_installed(cfg, g) && cfg.server_mode() && best(System::here(), own, |s| s == sys).is_some();
    Ok(if there { format!("{msg}. Press Verify under Files to get it on this PC too") } else { msg })
}

pub fn remove(cfg: &Config, db: &mut Db, g: &Game, sys: System) -> Result<String> {
    let msg = if cfg.server_mode() { crate::remote::program_remove(cfg, g, sys)? } else { take(cfg, g, sys)? };
    db.log(&g.id, &msg);
    changed(cfg, db);
    Ok(msg)
}

/// A PC with that system can play it now, or can't any more.
fn changed(cfg: &Config, db: &mut Db) {
    if cfg.server_mode() {
        let _ = crate::remote::refresh(cfg, db);
    }
}

/// The program this PC starts, going by what the shelf has (`beside`: the ones beside the game's own)
/// and by the copy on this PC. `known`: the one it started until now. None: the game's own.
pub(crate) fn here_it_is(cfg: &Config, g: &Game, beside: &BTreeMap<System, String>, known: Option<&(String, Platform)>) -> Option<(String, Platform)> {
    if !g.kind.is_program() {
        return None;
    }
    let (me, own, copy) = (System::here(), own(g), g.local_path(cfg));
    let own_runs = own.is_some_and(|o| me.runs().contains(&o));
    if let Some(s) = best(me, own, |s| beside.contains_key(&s)) {
        let p = &beside[&s];
        // a copy that was here before it: it plays as it is, until this one is there too (Verify)
        if !own_runs || !crate::library::is_installed(cfg, g) || copy.join(p).is_file() {
            return Some((p.clone(), s.platform()));
        }
    }
    // the shelf has none any more: a copy on this PC still plays
    known.filter(|(p, on)| !own_runs && !p.is_empty() && me.runs().iter().any(|s| s.platform() == *on) && copy.join(p).is_file()).cloned()
}

#[cfg(test)]
mod tests;
