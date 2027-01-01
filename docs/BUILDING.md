# 🧰 Building and changing Steam-Fan

For working on the program itself. Using it is in the [README](../README.md), the [tutorials](TUTORIALS.md) and the [guide](GUIDE.md).

**📑 Index:** [Installing from the source](#install) · [What is where in the code](#code) · [Changing the interface](#interface) · [Releases](#releases) · [Next steps](#next)

<a id="install"></a>

## 🏗️ Installing from the source (Linux)

```bash
sudo pacman -S --needed webkit2gtk-4.1     # once: the library window needs it
cd ~/Projects/Steam-Fan
./install.sh
```

The script:

- builds two programs and puts them in `~/.local/bin`:
  - `steam-fan-app` is the library window;
  - `steam-fan` is what Steam runs when you press Play, plus the terminal commands;
- adds **Steam-Fan** to the app menu;
- makes the **Steam** menu entry start Steam through Steam-Fan, so new shelf games show up every time Steam starts;
- moves your Steam entries over from the old scripts and removes them (copies are in [legacy](../legacy/)). Quit Steam first.

<a id="code"></a>

## 🗺️ What is where in the code

```text
crates/core      the library: no window code, all tested
  config.rs        settings file and secrets.env
  shelf.rs         reading the shelf (folder listings only, fast over the network), picking programs and ROM files
  db.rs            SQLite index: what was found, which program starts each game, artwork lookups, history
  library.rs       refresh, install, remove, upload, artwork pass, keeping Steam in step
  artwork.rs       pictures on the shelf and on this PC, SteamGridDB, Steam's grid folder
  steam_store.rs   Steam's own pictures and store text for Steam's games
  import.rs        adding games from zip / 7z / rar / folders
  steam.rs         Steam's library (shortcuts.vdf), Proton per game (config.vdf), manifests
  vdf.rs           Steam's binary and text file formats
  archive.rs       Steam archive: compare versions, install from shelf, copy to shelf
  launch.rs        Play: Proton prefix saves, emulator command, backups
  saves.rs         save backup and restore
  save_history.rs  the last 10 saves of each game, and going back to one
  unsent.rs        saves of a game that ended together with Steam-Fan (Steam's Stop): sent afterwards
  stuck.rs         closes a Ryujinx that hangs after its game was stopped
  extras.rs        an emulator game's updates and DLC: finding them, getting them, which are used
  extras/          wiiu.rs (Cemu), switch.rs (Ryujinx)
  switch_updates.rs  puts a Switch game's newest update on Ryujinx's list
  recomps.rs       recompiled console games: how they start, which of their files are saves, the finished game on the shelf
  recomp_update.rs a newer version of a recomp takes the old one's place, and what was set up stays
  kept.rs          a game's Extras: files kept with it on the shelf that it doesn't use
  programs.rs      a game's programs: its own, and the ones for other systems beside it on the shelf
  mods.rs          mods kept with their game: where they go, checking them, adding, removing, each PC's copy
  mods/            sonic_world.rs: what each Sonic World version loads, and its lists
  transfer.rs      copying that resumes and skips identical files
  downloads.rs     a game's files from the server: several at once, and which game goes first
  icons.rs         icons from .exe / .ico / .png / Wii U meta
crates/server   steam-fan-server: the shelf as a service in Docker on the NAS (catalog, downloads, updates, file streaming). See docs/SERVER.md
crates/desktop   steam-fan-app: the Tauri window; commands the interface calls, background jobs, art:// pictures
crates/app       steam-fan: Play (with a small progress window), terminal commands
ui/              the interface (Svelte). ui/dist is the built copy the window uses
docker/          Dockerfile and compose.yaml for the server
legacy/          the earlier scripts, the NAS archive script, docs
```

<a id="interface"></a>

## 🎨 Changing the interface

You need Node.js. Run `cd ui && npm install` once. Then:

- **Live editing:** run `npm run dev` in `ui/`, and in another terminal `cargo run -p steam-fan-app --no-default-features`. The window reloads as you edit `ui/src`.
- **When you're done:** run `npm run build`, then `./install.sh`.

Run the tests with `cargo test`.

<a id="releases"></a>

## 🚀 Releases

```bash
scripts/release.sh patch    # 0.1.0 → 0.1.1; or minor, major, or an exact 0.3.0
```

The script runs the tests, bumps the version, commits, tags `vX.Y.Z` and pushes. GitHub Actions then:
- builds the apps for Linux, Windows and macOS and puts them in a release at
  [github.com/ZA0068/Steam-Fan/releases](https://github.com/ZA0068/Steam-Fan/releases), with notes listing the changes. Every Steam-Fan (0.6.0 or newer) then updates itself to it;
- publishes the server image as `ghcr.io/za0068/steam-fan-server:X.Y.Z` and `:latest`.

<a id="next"></a>

## 🔭 Next steps

1. ~~Steam-Fan-Server~~ and ~~the app as its client~~: done ([SERVER.md](SERVER.md)).
2. ~~Themes~~: done (Settings → Appearance).
3. The Steam archive job (`legacy/nas/archive.sh`) moves into the server, with progress visible in the app.
4. Remote: a "wake the PC and start this game" button. Steam Remote Play already streams every library entry, Steam-Fan ones included.
