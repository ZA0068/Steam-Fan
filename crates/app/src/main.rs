//! Steam-Fan: the NAS is the shelf, this PC is the box, Steam is the launcher.
//!
//! `steam-fan` with no arguments opens the library window (`steam-fan-app`). Steam uses `steam-fan launch`
//! when you press Play; the menu entry for Steam uses `steam-fan steam` so new
//! games from the shelf appear every time Steam starts.

mod cli;
mod launch_window;
mod shelf_cmds;
mod util;
mod work;

use clap::{Parser, Subcommand};
use shelf_cmds as cmds;

#[derive(Parser)]
#[command(name = "steam-fan", version, about = "Your NAS is the shelf, your PC is the box, Steam is the launcher.")]
struct Args {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Used by Steam when you press Play (set up automatically in each game's launch options).
    Launch {
        id: String,
        /// What Steam passes as %command%.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// The window a game needs before it starts (`launch` opens it).
    #[command(hide = true)]
    Before { what: launch_window::Before, id: String },
    /// Read the shelf and update Steam's library (Steam must be closed).
    Sync {
        #[arg(long)]
        dry_run: bool,
        /// Only games whose name or path contains this text.
        #[arg(long)]
        only: Vec<String>,
        /// Read every folder again and pick each game's program again.
        #[arg(long)]
        rescan: bool,
    },
    /// Update Steam's library if Steam is closed and the shelf is reachable, then start Steam.
    Steam {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// What's there and what's running: the shelf, the library, the trash, copies and uploads. With a
    /// game: everything about it.
    Status {
        game: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Add games to the shelf from downloads (zip, 7z, rar), folders or ROM files. Each one is unpacked,
    /// what isn't part of the game is left out, and it goes into the folder where games like it are.
    /// An archive that can't be unpacked (a password, damaged) is kept packed: download only.
    Add {
        #[arg(required = true)]
        source: Vec<String>,
        /// fan, nonsteam, recomp or rom (default: worked out)
        #[arg(long, default_value = "")]
        kind: String,
        /// The folder it goes into (Sonic The Hedgehog, Kirby, ...) or, for emulator games, the system
        /// (Switch, Switch/Mario, ...). Default: worked out; when it isn't clear, it's asked
        #[arg(long)]
        group: Option<String>,
        /// Name on the shelf (default: the file or folder name)
        #[arg(long)]
        name: Option<String>,
        /// Keep it as one of several versions: <group>/<name>/<version>
        #[arg(long, default_value = "")]
        version: String,
        /// With --version, when the game on the shelf isn't kept in versions yet: what that one is called
        #[arg(long, default_value = "V1")]
        first: String,
        /// The archive's password, if it has one
        #[arg(long, default_value = "", hide_default_value = true)]
        password: String,
        /// Only say what it is and where it would go
        #[arg(long)]
        dry_run: bool,
        /// With --dry-run: the answer as JSON
        #[arg(long, requires = "dry_run")]
        json: bool,
    },
    /// Take a game (or one version) off the shelf, into the shelf's trash for 30 days.
    Delete {
        game: String,
        /// Only this version
        #[arg(long)]
        version: Option<String>,
    },
    /// The shelf's trash: list it, put something back, delete for good.
    Trash {
        #[command(subcommand)]
        cmd: Option<TrashCmd>,
        #[arg(long)]
        json: bool,
    },
    /// Move a game to another folder, or make it another kind; its saves, pictures and extras go along.
    Move {
        game: String,
        /// The folder (Sonic The Hedgehog, Sonic/Classic, Switch/Mario); a new one is made
        #[arg(long, value_name = "FOLDER")]
        to: Option<String>,
        /// Make it a fan, nonsteam, recomp or rom game
        #[arg(long)]
        kind: Option<String>,
        /// Its folder's new name
        #[arg(long)]
        name: Option<String>,
        /// Only show it there: nothing moves on the shelf
        #[arg(long, requires = "to", conflicts_with = "kind")]
        softly: bool,
        /// Show it where its folder is again
        #[arg(long, conflicts_with_all = ["to", "kind", "name", "softly"])]
        back: bool,
    },
    /// The folders on the shelf: list, make, rename, delete.
    Folder {
        #[command(subcommand)]
        cmd: FolderCmd,
    },
    /// The versions of a game: which one Play uses, which is the newest.
    Versions {
        game: String,
        /// Play uses this one (`newest`: always the newest)
        #[arg(long, value_name = "VERSION")]
        play: Option<String>,
        /// This one is the newest (`auto`: work it out again)
        #[arg(long, value_name = "VERSION")]
        newest: Option<String>,
    },
    /// What a game is about: its title, text, links and collections. Without options: show it.
    #[command(visible_alias = "info")]
    Edit {
        game: String,
        /// Of this version alone
        #[arg(long)]
        version: Option<String>,
        /// The name it's shown with in Steam-Fan and Steam
        #[arg(long)]
        title: Option<String>,
        /// Its description (`@file.txt`: from a file)
        #[arg(long)]
        about: Option<String>,
        #[arg(long)]
        developer: Option<String>,
        #[arg(long)]
        released: Option<String>,
        /// Its web page
        #[arg(long, value_name = "URL")]
        page: Option<String>,
        /// Where its file can be downloaded
        #[arg(long, value_name = "URL")]
        download: Option<String>,
        /// Add a link (again for more)
        #[arg(long, value_name = "URL")]
        link: Vec<String>,
        #[arg(long, value_name = "URL")]
        unlink: Vec<String>,
        /// Put it in a collection (again for more)
        #[arg(long, value_name = "COLLECTION")]
        tag: Vec<String>,
        #[arg(long, value_name = "COLLECTION")]
        untag: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// A game's pictures and screenshots. Without options: which ones it has.
    #[command(visible_alias = "pictures")]
    Picture {
        game: String,
        /// Of this version alone
        #[arg(long)]
        version: Option<String>,
        /// cover=, banner=, logo=, icon= or wide=, then a file or a web address (again for more)
        #[arg(long, value_name = "WHAT=FILE")]
        set: Vec<String>,
        /// Take this one away: cover, banner, logo, icon or wide
        #[arg(long, value_name = "WHAT")]
        remove: Vec<String>,
        /// Add a screenshot (again for more)
        #[arg(long, value_name = "FILE OR URL")]
        screenshot: Vec<String>,
        #[arg(long, value_name = "NAME")]
        remove_screenshot: Vec<String>,
    },
    /// Single files of a game on the shelf: list them, add or replace some, fetch, rename or remove them.
    /// What's replaced or removed goes into the shelf's trash.
    Files {
        game: String,
        /// Put this file or folder into the game (again for more)
        #[arg(long, value_name = "FILE OR FOLDER", conflicts_with_all = ["get", "rename", "remove"])]
        add: Vec<String>,
        /// Where: a folder in the game (`data/`), or the file's whole path there. With --get: the
        /// folder on this PC (default: Downloads)
        #[arg(long, value_name = "PATH")]
        to: Option<String>,
        /// Copy this one to this PC
        #[arg(long, value_name = "PATH", conflicts_with_all = ["rename", "remove"])]
        get: Vec<String>,
        /// Another name, or another folder in the game
        #[arg(long, value_names = ["PATH", "NEW"], num_args = 2, conflicts_with = "remove")]
        rename: Vec<String>,
        /// Take this file or folder out of the game
        #[arg(long, value_name = "PATH")]
        remove: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Read the shelf again, without touching Steam (`sync` does both).
    Read {
        /// Every folder, also those that didn't change
        #[arg(long)]
        all: bool,
    },
    /// What's being copied, uploaded and unpacked right now, started in the window, in a terminal or on
    /// the server.
    Jobs {
        /// Stop this one: its number in the list, or a part of its name
        #[arg(long, value_name = "WHICH")]
        stop: Option<String>,
        /// Stay, and show how far they are until they're done
        #[arg(long, conflicts_with_all = ["stop", "json"])]
        watch: bool,
        #[arg(long)]
        json: bool,
    },
    /// Copy artwork from the shelf, fetch missing covers from SteamGridDB, update Steam's artwork.
    Art {
        /// Look up games on SteamGridDB again, also those where nothing was found before.
        #[arg(long)]
        again: bool,
    },
    /// Check a game's files against its checksums (records them the first time) and repair the PC copy.
    Verify { game: String },
    /// Make two games versions of one: GUEST joins HOST's game. Its folders really move, except
    /// for recomps and with --softly: then GUEST is only shown in HOST's version list.
    Join {
        host: String,
        guest: String,
        /// Nothing moves: both keep their folder, saves, pictures and Steam entry
        #[arg(long)]
        softly: bool,
        /// The game's name (default: HOST's).
        #[arg(long)]
        name: Option<String>,
        /// The version name HOST gets, when it's a single game (default: V1).
        #[arg(long)]
        first: Option<String>,
        /// The version name GUEST gets, when it's a single game (default: what its name has more than HOST's).
        #[arg(long = "as")]
        label: Option<String>,
    },
    /// A game in versions whose versions are really different games: list each one on its own
    /// (a folder of games). With --versions, the other way round.
    Separate {
        game: String,
        #[arg(long)]
        versions: bool,
    },
    /// Rename a game where it is: its title (shown in Steam-Fan and Steam), its folder, its versions.
    Rename {
        game: String,
        /// The name shown in Steam-Fan and Steam (default: its own title if it has one, else the folder's name)
        #[arg(long)]
        title: Option<String>,
        /// Its folder's new name on the shelf (default: as it is)
        #[arg(long)]
        folder: Option<String>,
        /// A version's new name, OLD=NEW (again for more versions)
        #[arg(long = "version", value_name = "OLD=NEW")]
        versions: Vec<String>,
    },
    /// A game that updates itself (it has its own updater): put its newest version on the shelf,
    /// only the changed files, from its own update server.
    Update {
        game: String,
        /// Only say what's new and what would change
        #[arg(long)]
        check: bool,
        /// Put back the version from before the last update
        #[arg(long, conflicts_with = "check")]
        undo: bool,
    },
    /// A recomp (a console game made into a PC program): whether it's finished on this PC and on the
    /// shelf. The finished game on the shelf plays right after it's downloaded.
    Recomp {
        game: String,
        /// Put what this PC built on the shelf, with the game
        #[arg(long)]
        send: bool,
    },
    /// A game's programs, one for each system (Linux, Windows, Mac): every PC gets its own. The game's
    /// own files are on the shelf once, for all of them. Without a game: which ones have several.
    #[command(alias = "windows")]
    Programs {
        game: Option<String>,
        /// Add one, or replace it: the project's download for that system (an archive, a folder, or
        /// the .exe, .AppImage or .dmg itself), or a whole folder where it was set up. What it's for
        /// is worked out
        #[arg(long, value_name = "FILE OR FOLDER", requires = "game")]
        add: Option<String>,
        /// What the added one is for, when it holds several: linux, windows or mac
        #[arg(long, requires = "add")]
        system: Option<String>,
        /// Take the one for this system away, into the shelf's trash (30 days): linux, windows or mac
        #[arg(long, value_name = "SYSTEM", requires = "game", conflicts_with = "add")]
        remove: Option<String>,
    },
    /// A game's mods: list them, add one, or remove one. They're kept with the game on the shelf,
    /// in the folder the game or a mod manager loads them from.
    Mods {
        game: String,
        /// Add this: a file, a zip/7z/rar, a folder, or a link (GameBanana, GitHub, ...)
        #[arg(long, value_name = "FILE OR LINK")]
        add: Option<String>,
        /// Its name (default: the file's)
        #[arg(long, requires = "add")]
        name: Option<String>,
        /// Which of the game's folders for mods it goes in (character, level, ...)
        #[arg(long, value_name = "FOLDER", requires = "add")]
        to: Option<String>,
        /// Remove this one, into the shelf's trash (30 days)
        #[arg(long, value_name = "MOD", conflicts_with = "add")]
        remove: Option<String>,
    },
    /// Download a game again from its link (About > Download): replace the shelf copy, or add it as a version.
    Redownload {
        game: String,
        #[arg(long)]
        version: Option<String>,
        /// Use this downloaded file (zip, 7z, rar, folder) instead of the link
        #[arg(long)]
        file: Option<String>,
    },
    /// Show what a download link leads to (file, size, version) without downloading it.
    Link { url: String },
    /// List the games (from the last shelf read).
    List {
        /// Only those with this in their name or path
        text: Option<String>,
        /// Only games on this PC.
        #[arg(long)]
        installed: bool,
        /// fan, nonsteam, recomp, rom or steam
        #[arg(long)]
        kind: Option<String>,
        /// Only those in this folder
        #[arg(long, value_name = "FOLDER")]
        group: Option<String>,
        /// Only those that are still packed (download only)
        #[arg(long)]
        packed: bool,
        #[arg(long)]
        json: bool,
    },
    /// Copy a game from the shelf to this PC.
    Install { game: String },
    /// Back up a game's saves to the shelf, then delete it from this PC.
    Remove { game: String },
    /// A game's earlier saves (the last 10), to go back to when one is broken or was played over.
    Saves {
        game: String,
        /// Go back to this one: its number in the list
        #[arg(long, value_name = "NUMBER")]
        back: Option<usize>,
    },
    /// A game's extras: files kept with it on the shelf that it doesn't use (later updates, DLC,
    /// patches, the original game). For an emulator game also the updates and DLC its emulator uses.
    Extras {
        game: String,
        /// bring the updates and DLC this PC doesn't have yet from the shelf (the next Play would too)
        #[arg(long)]
        get: bool,
        /// Keep this file or folder with the game (again for more)
        #[arg(long, value_name = "FILE OR FOLDER", conflicts_with_all = ["get", "download", "remove", "rename", "sort"])]
        add: Vec<String>,
        /// What it is: game files, updates, dlc, patches or other (default: worked out)
        #[arg(long = "as", value_name = "WHAT", requires = "add")]
        place: Option<String>,
        /// Copy this one to the PC (into Downloads, or --to)
        #[arg(long, value_name = "NAME", conflicts_with = "remove")]
        download: Option<String>,
        #[arg(long, value_name = "FOLDER", requires = "download")]
        to: Option<String>,
        /// Remove this one, into the shelf's trash (30 days; again for more)
        #[arg(long, value_name = "NAME", conflicts_with_all = ["rename", "sort"])]
        remove: Vec<String>,
        /// Give this one another name
        #[arg(long, value_names = ["NAME", "NEW"], num_args = 2)]
        rename: Vec<String>,
        /// Put this one under something else: game files, updates, dlc, patches or other
        #[arg(long, value_names = ["NAME", "WHAT"], num_args = 2)]
        sort: Vec<String>,
    },
    /// Steam games archived on the shelf.
    Archive {
        #[command(subcommand)]
        cmd: ArchiveCmd,
    },
    /// The emulators on the shelf, which system each one plays, and whether there's a newer one.
    Emulators {
        /// look up newer releases now (otherwise at most once a day)
        #[arg(long)]
        check: bool,
        /// download the newest of this emulator (dolphin, cemu, ryujinx…) onto the shelf
        #[arg(long, value_name = "EMULATOR")]
        update: Option<String>,
    },
    /// Get the newest Steam-Fan and put it in place of this one (the window does it by itself).
    SelfUpdate {
        /// Only say whether there's a newer one.
        #[arg(long)]
        check: bool,
    },
    /// Use a Steam-Fan-Server instead of the shelf folder.
    Server {
        #[command(subcommand)]
        cmd: ServerCmd,
    },
}

#[derive(Subcommand)]
enum TrashCmd {
    /// What's in it
    List,
    /// Put one back where it was: its number in the list, or its name
    Restore { what: String },
    /// Delete these for good
    Delete {
        #[arg(required = true)]
        what: Vec<String>,
        /// Really: it can't be undone
        #[arg(long)]
        yes: bool,
    },
    /// Delete everything in it for good
    Empty {
        /// Really: it can't be undone
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum FolderCmd {
    /// Every folder, and how many games are in it
    List {
        /// fan, nonsteam, recomp or rom
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Make one (`Sonic`, `Sonic/Classic`, `Switch/Mario`)
    Make {
        path: String,
        #[arg(long)]
        kind: String,
    },
    /// Rename one; its games go along
    Rename {
        path: String,
        new: String,
        #[arg(long)]
        kind: Option<String>,
    },
    /// Delete one that holds no games
    Delete {
        path: String,
        #[arg(long)]
        kind: Option<String>,
        /// Also when other files are in it: they go into the shelf's trash
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
enum ServerCmd {
    /// Pair this PC with the code from `steam-fan-server pair` (or as a guest, with the guest code),
    /// and add the address.
    Pair { url: String, code: String },
    /// Add another address of the same server (tried in order).
    Add { url: String },
    /// Stop using a server address.
    Remove { url: String },
    /// The addresses and which one answers.
    Status,
    /// Look for Steam-Fan-Servers on the home network.
    Find,
    /// Put this PC's server program on the server (it starts it in place of its own).
    Update,
}

#[derive(Subcommand)]
enum ArchiveCmd {
    /// Archived games and whether the shelf or this PC has the newer version.
    List,
    /// Install or update a game from the shelf into Steam (for when Steam's servers are down).
    Restore { appid: u32 },
    /// Copy a game from this PC to the shelf (when this PC has the newer version).
    Upload { appid: u32 },
}

/// Steam entries made before ran `steam-fan "<steam-fan>" launch …` (Steam puts the launch
/// options after the program, and they named the program again): skip that repeat.
fn without_repeated_self(mut args: Vec<std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    let name = |a: &std::ffi::OsString| std::path::Path::new(a).file_name().map(|n| n.to_owned());
    if args.len() > 2 && name(&args[1]).is_some() && name(&args[1]) == name(&args[0]) && std::path::Path::new(&args[1]).is_absolute() {
        args.remove(1);
    }
    args
}

/// An option's two values.
fn two(v: &[String]) -> Option<(&str, &str)> {
    match v {
        [a, b] => Some((a, b)),
        _ => None,
    }
}

fn main() {
    let args = Args::parse_from(without_repeated_self(std::env::args_os().collect()));
    // changes made while the shelf is away are kept here and sent when it's back
    steam_fan_core::pending::enable();
    // whether the shelf is there: remembered, asked again now and then in the background
    steam_fan_core::reach::enable();
    let code = match args.cmd {
        None => cli::open_window(),
        Some(Cmd::Launch { id, command }) => launch_window::launch(&id, &command),
        Some(Cmd::Before { what, id }) => launch_window::before(what, &id),
        Some(Cmd::Sync { dry_run, only, rescan }) => cli::sync(dry_run, &only, rescan),
        Some(Cmd::Steam { args }) => cli::steam(&args),
        Some(Cmd::List { text, installed, kind, group, packed, json }) => cmds::list(cmds::Only { text: text.as_deref(), installed, kind: kind.as_deref(), group: group.as_deref(), packed }, json),
        Some(Cmd::Status { game, json }) => cmds::status(game.as_deref(), json),
        Some(Cmd::Read { all }) => cli::read(all),
        Some(Cmd::Jobs { stop, watch, json }) => cmds::jobs(stop.as_deref(), watch, json),
        Some(Cmd::Delete { game, version }) => cmds::delete(&game, version.as_deref()),
        Some(Cmd::Trash { cmd, json }) => match cmd {
            None | Some(TrashCmd::List) => cmds::trash_list(json),
            Some(TrashCmd::Restore { what }) => cmds::trash_restore(&what),
            Some(TrashCmd::Delete { what, yes }) => cmds::trash_delete(&what, yes),
            Some(TrashCmd::Empty { yes }) => cmds::trash_delete(&[], yes),
        },
        Some(Cmd::Move { game, to, kind, name, softly, back }) => cmds::relocate(&game, cmds::Moving { to: to.as_deref(), kind: kind.as_deref(), name: name.as_deref(), softly, back }),
        Some(Cmd::Folder { cmd }) => match cmd {
            FolderCmd::List { kind, json } => cmds::folder_list(kind.as_deref(), json),
            FolderCmd::Make { path, kind } => cmds::folder_make(&kind, &path),
            FolderCmd::Rename { path, new, kind } => cmds::folder_rename(kind.as_deref(), &path, &new),
            FolderCmd::Delete { path, kind, all } => cmds::folder_delete(kind.as_deref(), &path, all),
        },
        Some(Cmd::Versions { game, play, newest }) => cmds::versions(&game, play.as_deref(), newest.as_deref()),
        Some(Cmd::Edit { game, version, title, about, developer, released, page, download, link, unlink, tag, untag, json }) => {
            cmds::edit(&game, cmds::Edit { version, title, about, developer, released, page, download, link, unlink, tag, untag }, json)
        }
        Some(Cmd::Picture { game, version, set, remove, screenshot, remove_screenshot }) => {
            cmds::picture(&game, cmds::Pictures { version: version.as_deref(), set: &set, remove: &remove, screenshots: &screenshot, remove_screenshots: &remove_screenshot })
        }
        Some(Cmd::Files { game, add, to, get, rename, remove, json }) => cmds::files(&game, cmds::Files { add: &add, to: to.as_deref(), get: &get, rename: two(&rename), remove: &remove, json }),
        Some(Cmd::Add { source, kind, group, name, version, first, password, dry_run, json }) => {
            cmds::add(&source, cmds::Adding { kind: &kind, group: group.as_deref(), name: name.as_deref(), version: &version, first: &first, password: &password, dry_run, json })
        }
        Some(Cmd::Art { again }) => cli::art(again),
        Some(Cmd::Verify { game }) => cli::verify(&game),
        Some(Cmd::Join { host, guest, softly, name, first, label }) => cli::join(&host, &guest, softly, name.as_deref(), first.as_deref(), label.as_deref()),
        Some(Cmd::Separate { game, versions }) => cli::separate(&game, !versions),
        Some(Cmd::Rename { game, title, folder, versions }) => cli::rename(&game, title.as_deref(), folder.as_deref(), &versions),
        Some(Cmd::Update { game, check, undo }) => cli::game_update(&game, check, undo),
        Some(Cmd::Mods { game, add, name, to, remove }) => cli::mods(&game, add.as_deref(), name.as_deref(), to.as_deref(), remove.as_deref()),
        Some(Cmd::Redownload { game, version, file }) => cli::redownload(&game, version.as_deref(), file.as_deref()),
        Some(Cmd::Link { url }) => match steam_fan_core::source::describe(&url) {
            Ok(t) => {
                println!("{t}");
                0
            }
            Err(e) => {
                eprintln!("{e:#}");
                1
            }
        },
        Some(Cmd::Install { game }) => cli::install(&game),
        Some(Cmd::Remove { game }) => cli::remove(&game),
        Some(Cmd::Extras { game, get, add, place, download, to, remove, rename, sort }) => match download {
            _ if !add.is_empty() => cli::extra_add(&game, &add, place.as_deref()),
            Some(n) => cli::extra_get(&game, &n, to.as_deref()),
            None if !(remove.is_empty() && rename.is_empty() && sort.is_empty()) => cli::extra_change(&game, &remove, two(&rename), two(&sort)),
            None => cli::extras(&game, get),
        },
        Some(Cmd::Saves { game, back }) => cli::saves(&game, back),
        Some(Cmd::Recomp { game, send }) => cli::recomp(&game, send),
        Some(Cmd::Programs { game: None, .. }) => cli::programs_list(),
        Some(Cmd::Programs { game: Some(game), add, system, remove }) => cli::programs(&game, add.as_deref(), system.as_deref(), remove.as_deref()),
        Some(Cmd::Archive { cmd }) => match cmd {
            ArchiveCmd::List => cli::archive_list(),
            ArchiveCmd::Restore { appid } => cli::archive_restore(appid),
            ArchiveCmd::Upload { appid } => cli::archive_upload(appid),
        },
        Some(Cmd::Emulators { check, update }) => match emulators(check, update) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e:#}");
                1
            }
        },
        Some(Cmd::SelfUpdate { check }) => cli::self_update(check),
        Some(Cmd::Server { cmd }) => match server(cmd) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e:#}");
                1
            }
        },
    };
    std::process::exit(code);
}

fn emulators(check: bool, update: Option<String>) -> anyhow::Result<()> {
    use anyhow::Context;
    use steam_fan_core::{config::Config, emulators as emu, remote};
    let cfg = Config::load()?;
    let on = || -> anyhow::Result<Vec<emu::OnShelf>> {
        Ok(if cfg.server_mode() { remote::emulators_on_server(&cfg)? } else if cfg.shelf_online() { emu::on_shelf(&cfg) } else { anyhow::bail!("the shelf isn't reachable") })
    };
    let os = emu::this_os();
    if let Some(id) = update {
        let d = emu::def(&id).with_context(|| format!("no emulator called {id}"))?;
        // the same line as the shelf's (a canary build stays canary)
        let line = on()?.into_iter().find(|s| s.id == d.id && s.os == os).and_then(|s| emu::channel_of(&s.version));
        let w = work::Work::start(&format!("Putting {} for {os} {}", d.name, cfg.put_where()), "emulator", None);
        // (a guest's own are on its PC)
        let done = if cfg.server_mode() && !cfg.guest() {
            remote::emulator_get(&cfg, d.id, os, line, &w.cancel(), &mut w.say(), &mut w.bar())
        } else {
            emu::get(&cfg.writable(), d, os, line, &w.cancel(), &mut w.say(), &mut w.bar())
        };
        std::process::exit(w.done(done));
    }
    let on = on()?;
    let newest = emu::newest(&on, check);
    for e in &cfg.emulators {
        let d = emu::def(&e.uses);
        let name = d.map_or_else(|| format!("its own command ({})", e.command.first().map_or("none", |c| c.as_str())), |d| d.name.to_string());
        let shelf = d.and_then(|d| on.iter().find(|s| s.id == d.id && s.os == os));
        let state = match (d, shelf) {
            (None, _) => String::new(),
            (Some(_), None) => "not on the shelf: Settings > Emulators > Get (or file…)".into(),
            (Some(d), Some(s)) => match newest.iter().find(|n| n.id == d.id && n.os == os) {
                Some(n) if n.newer == Some(true) => format!("{} on the shelf, newer: {} (steam-fan emulators --update {})", s.version, n.newest, d.id),
                Some(n) if n.newer == Some(false) => format!("{} on the shelf, the newest", s.version),
                Some(n) if !n.error.is_empty() => format!("{} on the shelf (couldn't look for newer: {})", s.version, n.error),
                _ => format!("{} on the shelf", s.version),
            },
        };
        println!("{:<10} {:<10} {state}", e.system, name);
    }
    Ok(())
}

fn server(cmd: ServerCmd) -> anyhow::Result<()> {
    use steam_fan_core::{config::Config, remote};
    let mut cfg = Config::load()?;
    let clean = |u: &str| u.trim().trim_end_matches('/').to_string();
    match cmd {
        ServerCmd::Pair { url, code } => {
            let url = clean(&url);
            remote::pair(&url, &code, &remote::device_name())?;
            if !cfg.servers.contains(&url) {
                cfg.servers.insert(0, url);
            }
            cfg.save()?;
            println!("Paired{}.", if cfg.guest() { " as a guest: this PC can download and play the games there; what you change, and your saves, stay on this PC" } else { "" });
            if cli::read(false) != 0 {
                println!("The library wasn't read: `steam-fan read` does it.");
            }
        }
        ServerCmd::Add { url } => {
            let url = clean(&url);
            if !cfg.servers.contains(&url) {
                cfg.servers.push(url);
            }
            cfg.save()?;
        }
        ServerCmd::Remove { url } => {
            let url = clean(&url);
            cfg.servers.retain(|s| *s != url);
            cfg.save()?;
        }
        ServerCmd::Find => {
            let found = remote::discover();
            if found.is_empty() {
                println!("No Steam-Fan-Server answered on this network (Tailscale addresses aren't searched).");
            }
            for f in found {
                println!("{f}{}", if cfg.servers.contains(&f) { "  (in use)" } else { "" });
            }
        }
        ServerCmd::Status => {
            if cfg.servers.is_empty() {
                println!("No server: games come from the shelf folder {}", cfg.shelf().display());
            }
            if !cfg.servers.is_empty() {
                println!("Addresses: {}", cfg.servers.join(", "));
                println!("The shelf is reached through: {}", cfg.shelf_via());
                let b = remote::builds(&cfg);
                let day = |b: &Option<remote::Build>| match b {
                    None => "?".to_string(),
                    // from before servers said which code they run
                    Some(b) if b.stamp.is_empty() => format!("{}, older than self-update", b.version),
                    Some(b) => format!("code {}, built {}", b.stamp, built_at(b.built)),
                };
                println!("Server program: {} · this PC's: {}", day(&b.server), day(&b.here));
                println!(
                    "{}",
                    match b.state.as_str() {
                        "same" => "Both run the same code.".to_string(),
                        "older" => "The server runs older code: steam-fan server update".to_string(),
                        "newer" => "The server runs newer code than this PC: update Steam-Fan here.".to_string(),
                        "once" => format!("The server can't update itself yet. Once, from the Steam-Fan project folder: {}", b.command),
                        "no-program" => "This PC has no standalone server program to send: ./install.sh builds one.".to_string(),
                        _ => "The server doesn't answer.".to_string(),
                    }
                );
            }
        }
        ServerCmd::Update => {
            let b = remote::builds(&cfg);
            match b.state.as_str() {
                "same" => println!("The server already runs this PC's code."),
                "once" => anyhow::bail!("this server can't update itself yet. Update it once from this PC: {}", b.command),
                _ => {
                    let w = work::Work::start("Updating Steam-Fan-Server", "server", None);
                    let done = remote::update_server(&cfg, &mut w.say(), &mut w.bar());
                    std::process::exit(w.done(done.map(|d| format!("Updated: the server runs code {} now.", d.stamp))));
                }
            }
        }
    }
    Ok(())
}

/// A time (seconds since 1970) as the date and time here, the way `date` shows it.
fn built_at(secs: u64) -> String {
    std::process::Command::new("date")
        .arg("-d")
        .arg(format!("@{secs}"))
        .arg("+%Y-%m-%d %H:%M")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| secs.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steams_old_entries_still_start_the_game() {
        let v = |a: &[&str]| a.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        let bin = "/home/zain/.local/bin/steam-fan";
        // what Steam ran for an emulator game
        let got = without_repeated_self(v(&[bin, bin, "launch", "rom:Switch/Super Mario 3D World + Bowsers Fury"]));
        assert_eq!(got, v(&[bin, "launch", "rom:Switch/Super Mario 3D World + Bowsers Fury"]));
        let a = Args::parse_from(got);
        assert!(matches!(a.cmd, Some(Cmd::Launch { ref id, .. }) if id == "rom:Switch/Super Mario 3D World + Bowsers Fury"));
        // nothing else is touched
        assert_eq!(without_repeated_self(v(&[bin, "launch", "fan:a", "/games/a/steam-fan"])).len(), 4);
        assert_eq!(without_repeated_self(v(&["steam-fan", "list"])), v(&["steam-fan", "list"]));
    }
}
