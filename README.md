<p align="center"><img src="docs/logo.svg" width="160" alt="Steam-Fan logo"></p>

# Steam-Fan

**Your NAS is the shelf, your PC is the box, Steam is the launcher.**

Every game you have is kept on the shelf: fan games, other non-Steam games,
emulator games, and an offline archive of your Steam games. Steam on your PC
shows all of them. Press Play and the game is copied from the shelf to the PC
first, if it isn't there yet. When you quit, its saves go back to the shelf.

## The idea

Think of a **huge shelf** at home, a **small box** you carry around, and the
**stores** outside where new things come from.

```mermaid
flowchart LR
    STORE["🏬<br/><b>The stores</b><br/>Steam's servers<br/>fan game sites<br/>SteamGridDB"]
    SHELF["🗄️<br/><b>The huge shelf</b><br/>your NAS<br/><br/>every game you own<br/>saves · artwork · checksums"]
    BOX["📦<br/><b>The small box</b><br/>your PC<br/><br/>only what you<br/>play right now"]
    STORE -- "new games and updates<br/>are put on the shelf" --> SHELF
    SHELF -- "take a game out to play it" --> BOX
    BOX -- "saves go back,<br/>the game goes back when<br/>you need space" --> SHELF
    STORE -. "Steam games also come<br/>straight to the box, as always" .-> BOX
    style STORE fill:#fff4e0,stroke:#e0a040,color:#000
    style SHELF fill:#e3eeff,stroke:#2a6bb3,color:#000
    style BOX fill:#e6f7ea,stroke:#3aa060,color:#000
```

- **The shelf** holds everything, and it's always there for you, even when a store closes (Steam's servers down, a fan game's link gone).
- **The box** only holds what you're playing. Taking a game out of the box loses nothing: it's still on the shelf, and so are its saves.
- **The stores** are where new games and updates come from. They fill the shelf; Steam also delivers its own games straight to the box, as it always has.

## The pieces

```mermaid
flowchart TB
    subgraph NET["Internet"]
        direction LR
        STEAM[("☁️ Steam servers")]
        SGDB[("🖼️ SteamGridDB")]
        SRC[("🌐 Fan game sites<br/>SFGHQ · MEGA · Drive")]
    end

    subgraph NAS["🗄️ NAS: the shelf (Synology)"]
        direction TB
        CMD["SteamCMD container<br/>daily archive job"]
        FILES["steam-games share<br/>steam/ · fangames/ · nonsteam/ · recomps/ · roms/<br/>saves/ · save-history/ · extras/ · artwork/"]
        CMD --> FILES
    end

    subgraph PC["💻 Desktop PC: the box"]
        direction TB
        APP["Steam-Fan<br/>(library window + steam-fan)"]
        STEAMAPP["Steam app<br/>(the launcher for everything)"]
        LOCAL["Games on this PC<br/>~/Games · Steam library"]
        APP -- "adds every shelf game<br/>to Steam's library" --> STEAMAPP
        STEAMAPP -- "Play" --> APP
        APP --> LOCAL
        STEAMAPP --> LOCAL
    end

    STEAM == "① updates the Steam archive<br/>every day (SteamCMD)" ==> CMD
    STEAM == "② downloads and updates<br/>Steam games, as usual" ==> STEAMAPP
    FILES <== "③ games to the PC, saves back<br/>(home network or Tailscale)" ==> APP
    SGDB -. "covers, banners, logos" .-> APP
    SRC -. "new fan games, re-downloads,<br/>update checks" .-> APP
```

| Link | What travels | When |
|---|---|---|
| ① Steam servers → NAS | Every Steam game you own, kept up to date by SteamCMD | Every day at 10:00, by itself |
| ② Steam servers → PC | Steam games you install and play, updated by Steam | As always, when Steam is online |
| ③ NAS ↔ PC | Fan games, non-Steam games and ROMs when you press Play; Steam games when Steam's servers are down; saves back after playing; artwork; games you add or re-download | Whenever you play or add something |

Artwork from SteamGridDB and pictures from a game's web page are saved **on the shelf**, so every PC gets them and they stay even if the site goes away.

## How it works

### Pressing Play on a fan game

```mermaid
sequenceDiagram
    actor You
    participant Steam as Steam app
    participant SF as steam-fan
    participant NAS as Shelf (NAS)
    participant Game

    You->>Steam: Play
    Steam->>SF: steam-fan launch "fan:…" + the Proton command
    alt not on this PC yet
        SF->>NAS: copy the game (progress window)
        SF->>SF: check every file against its checksum
        NAS-->>SF: your saves from last time
    end
    SF->>Game: start it (through Proton for Windows games)
    You->>Game: play
    Game-->>SF: you quit
    SF->>NAS: back up the saves
    Note over SF,NAS: closed within seconds? A window shows Proton's error log
```

### A Steam game while Steam's servers are down

```mermaid
sequenceDiagram
    actor You
    participant SF as Steam-Fan
    participant NAS as Shelf (NAS)
    participant Steam as Steam app

    Note over NAS: every day, SteamCMD has kept the archive up to date
    You->>SF: game page → Install from shelf (Steam closed)
    SF->>NAS: copy the archived game
    SF->>Steam: put it in Steam's library with its manifest
    You->>Steam: start Steam in offline mode → Play
    Note over Steam: when the servers are back, Steam updates it as usual
```

### Adding a new fan game

```mermaid
flowchart TB
    A["Download<br/>(zip, 7z, rar, folder)"] --> B["Drop it on Steam-Fan<br/>or + Add game"]
    B --> C{"What is it?"}
    C -->|"Fan game"| D["fangames/&lt;group&gt;/&lt;name&gt;[/&lt;version&gt;]"]
    C -->|"Non-Steam game"| E["nonsteam/&lt;group&gt;/&lt;name&gt;"]
    C -->|"Recomp"| R["recomps/&lt;group&gt;/&lt;name&gt;"]
    C -->|"Emulator game"| F["roms/&lt;system&gt;/GAMES/&lt;name&gt;"]
    D & E & R & F --> G["Unpacked onto the shelf<br/>+ checksums recorded"]
    G --> H["Artwork found<br/>(SteamGridDB or its web page)"]
    H --> I["Added to Steam's library<br/>(right away if Steam is closed,<br/>else with the next Update)"]
```

### Keeping everything healthy (the way Steam does it)

Like Steam's content servers, **the shelf only changes when a game is added or downloaded**:
a zip/rar/folder you add, a link the server downloads, a Re-download, an automatic update.
A PC never writes game files to it. **Verify on the PC** fixes the PC's copy from the shelf,
like Steam's "Verify integrity of game files". The server checks the shelf itself and
patches it from the game's download link.

```mermaid
flowchart LR
    subgraph In["The shelf changes only here"]
        A["Add game<br/>(zip, rar, folder)"] & L["Download from a link"] & RD["Re-download /<br/>auto update"] --> SH[("Shelf<br/>+ checksums")]
    end
    SH -->|"Play: copy to the PC"| PC["PC copy"]
    PC -->|"won't run? Verify"| V{"PC files match<br/>the checksums?"}
    V -->|"no"| FIX["Download the damaged files<br/>again from the shelf<br/>(settings and saves kept)"]
    V -->|"yes"| OK["All good"]
    SH -.->|"server check"| SV{"Shelf files<br/>match?"}
    SV -.->|"no"| PL["Patch them from<br/>the download link"]
```

The diagrams show on GitHub and in VS Code (with a Mermaid preview extension).

## Install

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
- moves your Steam entries over from the old scripts and removes them (copies are in `legacy/`). Quit Steam first.

### Windows and Mac

GitHub Actions builds the app for all three systems on every push. The files are under the run's
**Artifacts**, and a `v*` tag also turns them into a release:

- **Windows**: `-setup.exe` (recommended: it later updates itself without asking) or an `.msi`. Windows games run directly, without Proton. Steam is found through the registry.
- **macOS** (11 or newer, Apple Silicon): a `.dmg`. Windows fan games run through **CrossOver**
  (a bottle named `Steam-Fan`) or **Wine** (`brew install --cask wine-stable`); set another command under Settings → This PC → Wine.
  macOS games run directly.
- **Linux**: `.deb`, `.rpm` and `.AppImage`, or `./install.sh` as above.

Steam entries work the same on all three systems: Steam starts `steam-fan`, and it gets the game ready first.

### Updates

Steam-Fan keeps itself up to date (from 0.6.0 on; older ones need the new version installed by hand once). It asks GitHub for a newer release
every few hours, downloads it in the background and checks it against GitHub's checksum. It goes in:

- when Steam-Fan starts the next time, before the window opens;
- while it sits in the tray with nothing to do for five minutes (it goes back to the tray);
- or right away with **Restart now** in the bar at the top.

Never while a game is being played or Steam-Fan is working on something. On Linux and Mac the new program is started once as a test first: one that doesn't run on
that PC never replaces one that does. **Settings → Steam-Fan** shows the version, looks for a new one, and switches this off. In the terminal: `steam-fan self-update [--check]`.

| Installed as | What happens |
|---|---|
| `./install.sh` (`~/.local/bin`), AppImage | the programs are swapped |
| Windows `-setup.exe` | the new setup runs by itself and starts Steam-Fan again |
| Windows `.msi` | the same, but Windows asks for permission, so only with **Restart now** |
| Mac | the app is swapped (keep it in Applications) |
| `.deb`, `.rpm` | Steam-Fan says that a new version is out; installing it needs your password |

This is about the app on each PC. Steam-Fan-Server is updated from **Settings → Steam-Fan-Server → Update server**.

### Emulators and Steam Link

Emulators are kept on the shelf like games. **Settings → Emulators → Get** downloads them for you, or you can add one from a file. Each PC copies the one it needs and sets it up to keep everything in its own folder. Saves, save states and settings (controller layouts too) sync through the shelf. Everything, including how to play on your phone with Steam Link (at home and away, touch controls included): [docs/EMULATORS.md](docs/EMULATORS.md).

### Releases

```bash
scripts/release.sh patch    # 0.1.0 → 0.1.1; or minor, major, or an exact 0.3.0
```

The script runs the tests, bumps the version, commits, tags `vX.Y.Z` and pushes. GitHub Actions then:
- builds the apps for Linux, Windows and macOS and puts them in a release at
  [github.com/ZA0068/Steam-Fan/releases](https://github.com/ZA0068/Steam-Fan/releases), with notes listing the changes. Every Steam-Fan (0.6.0 or newer) then updates itself to it;
- publishes the server image as `ghcr.io/za0068/steam-fan-server:X.Y.Z` and `:latest`.

### With Steam-Fan-Server

Settings → **Steam-Fan-Server**: add the server's address with a pairing code
(`docker exec steam-fan-server steam-fan-server pair` on the NAS), and add the Tailscale address too.
After that the share doesn't need to be mounted, and any PC on Tailscale works. Games, pictures and saves come from the server, and
adding, re-downloading and updating become requests that the server carries out. Details are in [docs/SERVER.md](docs/SERVER.md#the-app-as-a-client).
From the terminal: `steam-fan server pair http://192.168.1.41:8484 123456`, `steam-fan server status`.

### Sharing your library

Settings → **Share with other PCs** shows a **guest code**. A PC paired with it (Settings → **Find on my network**, type the code, **Pair**) is a guest:

| | A guest | Paired with a 6-digit code |
|---|---|---|
| see the library, download games, play them, remove its own copy | yes | yes |
| add, rename, move or delete games, change pictures and text, mods, extras, emulators | no | yes |
| saves | stay on that PC | go to the shelf, so every PC continues |
| Steam games | not shown (Steam shares those itself, with Steam Families) | yes |

**Windows PCs** play Windows games, and Linux recomps once the shelf has their Windows version ([more](#windows-versions)). Until then such a game says "only for Linux" there, and can't be downloaded.

The guest code stays the same until you press **New code** or **Turn off**; PCs that are in stay in until you press **Remove** beside them. The server refuses a guest's changes itself, whatever app asks.
A guest's saves are only on its PC: nothing brings them back if that PC breaks. Emulator games come with the emulator, and with the keys, firmware or BIOS they need to start.

## Using it

Open **Steam-Fan** from the app menu.

- **Library:** a cover grid of everything on the shelf, grouped by kind or by group (Sonic, Kirby, wii, ...). Search at the top; the slider at the bottom changes the cover size. "on PC" marks games copied to this PC.
- **Getting around, like Steam:** the ‹ › arrows at the top go back and forward through where you've been (sections, games, their tabs); so do the mouse's side buttons and Alt+←/→. Next to them, the path ("Fan games › Sonic Boll (Series) › Boll Deluxe") can be clicked. A game's tags lead to their section: its kind, its group, Windows/Linux, on this PC or only on the shelf. Section titles in a list open just that group.
- **A game's page:** a big banner with the logo, then (click the cover or logo to change it, the title to rename it):
  - **Play** (through Steam; a game Steam doesn't have yet is added first, after a question: Steam closes, opens again with the game and starts it), **Copy to this PC** / **Remove from PC** (saves go to the shelf first).
  - For Steam games: **Install from shelf** when Steam is down, **Copy to shelf** when this PC has the newer version.
  - **About**: a description, who made it, when, the game's page (SFGHQ, itch.io...), its download link (MEGA, Google Drive, direct) and other links. Press **Edit** to write it.
  - **Files**: **Verify** works like Steam's "Verify integrity": it checks the copy on this PC against the game's fingerprints (SHA-256) and downloads damaged or missing files again from the shelf, keeping settings and saves the game changed. It never changes the shelf. A game not on this PC gets its shelf copy checked instead, patched from its download link. Games added in the app get fingerprints right away; for others the first Verify records them. **Check for update** asks the download link whether it serves a different file now. **Re-download** gets the game again from its link, either replacing a damaged shelf copy or adding the download as a new version. Download links can be direct (forum attachments like SFGHQ's, GitHub, itch.io files), **Game Jolt game pages** (the newest Windows build is picked), **GameBanana pages** like `https://gamebanana.com/mods/548177` (the newest uploaded file; a new upload counts as an update), **GitHub projects** like `https://github.com/STJr/SRB2` (the latest release's Windows game file, e.g. `SRB2-v2215-Full.zip`; a new release counts as an update), Google Drive, Dropbox or MEGA (`sudo pacman -S megatools`). A link that only works in a browser: download it there and use Re-download > Use a file I downloaded. `steam-fan link <url>` shows what a link leads to without downloading it.
  - **Mods** (fan and non-Steam games): **Add mod…** takes a file, a zip/7z/rar, a folder or a link (GameBanana, GitHub, a direct link), unpacks it and keeps it with the game on the shelf, in the folder the game loads mods from: `addons` for Sonic Robo Blast 2, the game's own `mods` folder for others (with `character`, `level`… when it sorts them: Steam-Fan asks when the mod doesn't say). A game without one gets a `Mods` folder beside its program, for you or a mod manager. The game's own files never change, with one exception: **Sonic World**. Release 7 to 10 and Ultimate only load characters and stages that their own lists (`Characters.xml`, `Stages.xml`) name, so Steam-Fan adds a line for each and takes it out again with the mod (Release 7 takes 6 characters, Release 8 to 10 26, Ultimate 165; examples make room). DX finds its mods by itself. Voice packs need a line you add by hand; Steam-Fan says which. A game kept in versions has mods per version, and **Also add it to** puts one mod in several. Empty, cut-off and web-page "downloads" are refused with the reason. The list also shows mods put there by hand, and marks empty files and ones the game can't load. Each PC gets added mods, and loses removed ones, the next time it plays; a removed mod waits in the shelf's trash for 30 days. Mods stay when the game is downloaded again, moved or renamed.
  - **Earlier saves**: when a save is broken or was played over, **Go back to this save** brings an earlier one back. Before a game's save on the shelf is replaced, the one there is kept with its date; the last 10 stay. The save you had is kept too, so going back can be undone. Settings stay as they are. An emulator keeps the saves of all its games together: Steam-Fan finds each game's own with Cemu, Ryujinx and Dolphin, and goes back in that game only.
  - **Extras**: files kept with a game that it doesn't use as it is now: an update newer than a recomp takes, DLC, patches, the console game it was built from, a manual. **Add extras…** copies files or folders to the shelf and sorts them into Game files, Updates, DLC, Patches and Other (by a Switch file's id, else by its name; the list beside each one changes it). They're on the shelf only and never come to a PC with the game, and updating the game doesn't touch them: **Download** puts one in this PC's Downloads. They go along when the game is moved, renamed or joined with another as a version, and stay when it's taken off the shelf. **Remove** moves one to the shelf's trash (30 days).
  - **Windows version** (recomps and games made for Linux): adds the program Windows PCs need ([more](#windows-versions)).
  - **Updates and DLC** (Wii U and Switch games): what the shelf has for this game, and which of it the emulator uses. They come to each PC with the game, or before the next Play ([more](docs/EMULATORS.md#updates-and-dlc)).
  - **Screenshots**: add as many as you like (button, drop pictures onto the page, or **From a web page**: paste the SFGHQ page and pick its pictures); click one to see it large, arrow keys to flip through.
  - **Move / Rename**: move it to another group (or between fan games, non-Steam games and recomps), or rename it. Saves, artwork, screenshots, history and the copy on this PC go with it, and Steam keeps the same entry with its play time.
  - **Remove from shelf**: takes the game (or just the version shown) off the shelf, out of the library, this PC and Steam. It waits in the shelf's trash (`.steam-fan-trash/` on the shelf) for 30 days; **Settings > Trash** puts it back with its pictures, or deletes it for good sooner to free the space. Its saves stay on the shelf, so a game added again later has its progress.
  - **Artwork** tab: cover, banner, logo, icon. For each, **Change** lets you pick from a web page (the game's SFGHQ page), from SteamGridDB, upload a file, drop a picture onto the window, or paste a link. Automatic artwork only uses SteamGridDB results whose name really matches, so a fan game without an entry there gets no picture rather than a wrong one.
- **Add game:** drop a download (zip, 7z, rar), a folder or a ROM onto the window, or press **Add game**. Pick **Fan game / Non-Steam game / Emulator game**, the group or system, and the name. It's unpacked straight onto the shelf, gets artwork, and goes into Steam if Steam is closed.
- **Read shelf** looks for new or changed games, then fills in missing artwork. **Artwork** does only the artwork: new pictures come to this PC and go straight into Steam, which shows them when it starts next (it can stay open). **Update Steam library** adds, updates and removes Steam entries. When Steam is running, the button becomes **Restart Steam & update**: it quits Steam, updates the library and starts Steam again (Steam rewrites its library when it quits, so it can't stay open).
- **Settings:** where the shelf is (the NAS, or any folder on this PC), API keys, where games go on this PC, Proton, emulators.

### Appearance

Settings → **Appearance** changes how Steam-Fan looks:

- **Skins** change the whole look: layout, icons and style. Five are built in:
  - **Steam-Fan**: the standard grid.
  - **Cards**: in the style of Gameyfin.
  - **Details**: a list with columns, in the style of Playnite's details view.
  - **Media center**: rows of big covers under a spotlight, for the TV and arrow keys, in the style of Kodi.
  - **Steam**.

  You can install skins from a zip or a folder, or make your own with **Save my look as a skin…**. How they work, and how to write one: [docs/SKINS.md](docs/SKINS.md). An example to copy is in `skins/Neon/`.
- **Library layout:** the three buttons at the bottom of the library switch between grid, list and shelves. The slider sets the cover size.
- **Colors:** seven color schemes, or your own colors on top of any of them.
- **Layout:** the sidebar on the left, on the right, or icons only; compact, normal or roomy spacing; text size; corners; font; the accent glow.
- **Custom CSS** for anything else.

Changes show right away and are kept when you press **Save look**. **Copy look** / **Paste look** let you share one.
The look is stored in its own file, `theme.json` beside the settings, so a damaged look can't stop the app from starting.

If a look goes wrong, there are four ways back:
- New CSS (yours or a skin's) has to be confirmed within 15 seconds with **Keep**. Otherwise, or with **Esc**, it's taken back by itself.
- **Ctrl+Shift+0** (⌘⇧0 on a Mac) restores the default look. **Undo last save** brings yours back.
- `steam-fan-app --default-theme` starts once with the default look.
- Delete `theme.json`.

### Artwork

Pictures you pick or upload are saved **on the shelf** in `artwork/<game>/` (with `info.toml` for the About text and `screenshots/`), so every PC gets them and they survive with the games. Pictures you put inside a game's own folder also count: `cover.*`, `folder.*`, `boxart.*`, `hero.*`, `logo.*`, `icon.*`. Missing covers are fetched from SteamGridDB automatically, once per game, with the SteamGridDB key in this PC's **Settings** (with a server: the server's own key if it has one, else this PC's).

**Steam's own games** show Steam's pictures: the cover, banner and logo Steam keeps on this PC, so they're there without internet too. Their About text (what the game is, who made it, when it came out) comes from the game's public store page; it's asked once per game, slowly in the background or when you open the game, and kept on this PC with a sharper cover. **Edit** and the **Artwork** tab work for these games as well: what you set yourself wins, and goes to the shelf. **Use Steam's own** takes a picture back out, also from Steam. A game Steam doesn't sell any more may have neither.

A copy of each picture is kept on this PC, and the pictures are also copied into **Steam's own artwork folder**. Steam's library then shows the same covers, banners, logos and icons. Steam reads new artwork when it starts.

### API keys

Keys live in `~/.config/steam-fan/secrets.env`, readable only by you, not in the settings file:

```text
STEAMGRIDDB_API_KEY=...
STEAM_API_KEY=...        # optional
STEAM_ID=...             # optional
```

Set them in **Settings** or edit the file. An environment variable with the same name wins over the file.

### Terminal commands

```text
steam-fan                    open the library window
steam-fan add <zip|folder|rom> --group "Sonic The Hedgehog" [--kind fan|nonsteam|recomp|rom] [--name ...]
steam-fan art [--again]      artwork: copy from the shelf, fetch missing ones, update Steam's
steam-fan verify "Sonic Robo Blast 2"          repair the PC copy from the shelf (like Steam's Verify integrity)
steam-fan redownload "Sonic Robo Blast 2" [--version "v2.2.14"]   get it again from its download link
steam-fan redownload "Sonic Quantum Collision" --file ~/Downloads/sqc.zip   same, from a file you downloaded
steam-fan mods "Sonic Robo Blast 2"             its mods; --add <file or link> [--name ...] [--to character], --remove <mod>
steam-fan saves "New Super Mario Bros"         its earlier saves; --back <number> goes back to one
steam-fan extras "Age of Calamity"             its extras; --add <file or folder> [--as updates], --download <name> [--to folder], --remove <name>
steam-fan recomp "Super Mario 3D World" [--send]  a recomp: finished here, on the shelf? --send puts the finished game there
steam-fan windows                                which Linux recomps have a Windows version on the shelf
steam-fan windows "Super Mario 3D World"         one game's; --add <file or folder> adds or replaces it, --remove
steam-fan extras "Breath of the Wild" [--get]    an emulator game's updates and DLC, and which are used
steam-fan link "https://gamejolt.com/games/ChaosShards/415280"          what a download link leads to (file, size, version)
steam-fan link "https://github.com/STJr/SRB2"                           the latest GitHub release and the file it would download
steam-fan sync [--dry-run] [--only "Mario 63"] [--rescan]
steam-fan list [--installed]
steam-fan install "Super Mario 63"
steam-fan remove  "Super Mario 63"
steam-fan archive list | restore <appid> | upload <appid>
steam-fan steam              update the library if Steam is closed, then start Steam
steam-fan launch <id> %command%   what Steam runs when you press Play
```

## The shelf

```text
<shelf>/fangames/<group>/<game>/              Sonic The Hedgehog/Sonic Mania Plus, ...
<shelf>/fangames/<group>/<game>/<version>/    Sonic World/Sonic World Release 10, ...: one game, several versions
<shelf>/fangames/<group>/<collection>/<game>/ Sonic - Infinity Engine/..., Classic/...: a folder of games (marked)
<shelf>/nonsteam/<group>/<game>/              Demos/..., same rules as fangames
<shelf>/recomps/<group>/<game>/               console games made into PC programs; data/ holds the finished game
<shelf>/roms/<system>/<GAMES>/<game>/         wii, WIIU, Switch: one folder or file per game
<shelf>/steam/<appid>/                        the Steam archive (SteamCMD on the NAS fills it)
<shelf>/saves/                                save backups, never deleted by Steam-Fan
<shelf>/save-history/                         the last 10 saves of each game, to go back to
<shelf>/extras/                               files kept with a game that it doesn't use (Extras on its page)
<shelf>/windows/                              Windows versions of Linux games: only what differs from the game's folder
<shelf>/artwork/                              pictures picked or uploaded in the app
```

**Which folder is a game.** A folder is one game when a program sits directly in it. It's also one game when its programs are only in build folders like `bin/` or `x64/`, when fewer than two subfolders have programs, or when it's laid out like an Unreal game (`Binaries/`, `Engine/`, `<Name>Game/`). Folders that hold only zip files or source code are listed as "no program found" and left out of Steam.

**Versions.** A folder holding several games (`Sonic World/` with `Sonic World Release 1` ... `Release 10`, `Sonic World DX 1.2.4`) is **one game in several versions**: one library entry, one Steam entry, and a **Version** menu on its page, like Steam's betas.
- **Play uses the newest version.** That's the version whose program file is the newest build; folders called `Old` are never picked.
- **Or a version you choose.** The choice is kept with the game's info on the shelf, so every PC and the server agree.
- **Switching versions:** the Steam entry stays the same, with its playtime and pictures. The next Play copies the chosen version to the PC if it isn't there yet.
- **Saves:** each version has its own.
- **Moving or renaming:** Move/Rename moves the whole game or just one version.
- **Each version has its own profile.** A version is a member of its game, and the game is the group. On the game's page, the strip under its name (*The game · 3.2.1 ★ · 0.0.1*) opens one version. There you can:
  - give it its own cover, logo, banner and icon, and its own description, credits and links;
  - copy just that version to this PC, or remove it;
  - make it the one Play uses.

  Whatever a version leaves empty comes from the newest version, then from the game. A version's own **download link** belongs to it alone, so Check for update and Re-download fetch that version's file. Its pictures and info are kept on the shelf in `artwork/<kind>/<game>/<version>/`.
- **＋ Add version** on a game's page adds a version (Sonic Boll 0.0.1, then 3.2.1…) from a zip, a folder or its own download link. A game that isn't kept in versions yet becomes one: you name the version you already have, and both end up under one entry.

**Two kinds of groups.**
- **Folders (physical):** a game's group is the folder it's in (`fangames/Sonic The Hedgehog/...`), and a folder can hold folders of its own (`Sonic The Hedgehog/Classic`), two levels in all. They're listed under **Fan games** and **Non-Steam games** in the sidebar, with how many games each holds; click one to see its games.
  - **Drag a game's cover onto a folder** to put it there. Its folder really moves on the shelf, like **Move / Rename**: its saves, pictures, its copy on this PC and its Steam entry go along. **Undo** puts it back.
  - **Drop a download from your file manager onto a folder** to add it there.
  - **Right-click a folder** for *Add a game here*, *New folder inside*, *Rename* (its games go along) and *Delete* (only when no game is left in it; an emulator's system too). An empty folder is gone at once; one that still holds other files goes into the shelf's trash for 30 days, after a question. A folder without games also has a **Delete folder** button beside its name. **＋ New folder** under the list makes one; right-click *Fan games* for one too.
  - A folder made in the app holds a small marker file (`.steam-fan-collection`), so it stays when its last game moves out, and one game in it isn't taken for the folder itself.
- **Collections (soft):** names you give games, like *Favourites*, *SAGE 2025* or *Multiplayer*. Nothing moves, and a game can be in several. Add one with **＋ Collection** under a game's name; see them all under **Collections** in the sidebar. They're kept with the game's info on the shelf, so every PC and the server see them.

**Folders of different games.** A folder of *different* games (`Sonic - Infinity Engine/`, `Sonic Adventure/` with Blast, Remix, SX...) is marked as a collection: each game is its own entry, and the folder is shown as their group. Switch between the two on a game's page ("Different games?" / "Versions of one game?"). That writes a small marker file into the folder: `.steam-fan-collection`, or `.steam-fan-versions` for a folder with just one version so far.

**Names.** Windows file sharing can't pass on `:` in a name: such a folder shows up on the PC as an empty folder plus a garbled copy (`S6G8TJ~9`). Steam-Fan never makes such names: `Sonic: Codename Backstreet` becomes `Sonic - Codename Backstreet`.

**Recompiled console games ("recomps").** Programs like SMM2Recomp and Super3D have their own section, **Recomps**: add the download, copy it, press Play. They build what they need from your own copy of the console game the first time; their own window asks for its files.
- **The finished game can go to the shelf too.** Once it's set up on a PC, its page has **Put the finished game on the shelf**. After that it plays right after it's copied to a PC, without the setup, your game files or keys, also when you removed it from this PC. It goes into the game's `data` folder on the shelf; only what the shelf lacks is sent.
- What's only right on one PC stays there: logs, and what was prepared for its graphics card.
- One that comes with a `recomplauncher.json` (Super3D) is started the way that file says. Until it's set up on a PC, Play opens its launcher.
- After playing, only its saves, settings and mods go to the shelf, never the gigabytes it built. That includes SMM2Recomp's. Its 100 Mario runs and won costumes count as saves; what it can download again (its offline course pack, its server's cache) stays on the PC. What any recomp prepares for your graphics card (hundreds of megabytes), its logs and updates it got itself aren't saves either, so Steam stops showing the game as running a moment after it's closed. With a server, this PC also remembers what the server has of a game, because asking after every game took it up to a minute for one with tens of thousands of files.
- **Controllers (Linux):** started from Steam, a recomp opens a window Steam can see (X11). In a Wayland window Steam takes the controller away from the game after a few seconds. Turn the controller on before you press Play.
- **Closing one (Linux):** some recomps crash the moment you close their window with X. Steam-Fan starts them so that Linux writes no crash file (over 10 GB) then: the window goes away at once instead of hanging for half a minute. On the first start after a download some prepare their graphics for a minute or two (3D World). They only close once that's done.
- **A new version:** put the project's GitHub page in About > Edit as the download link. **Check for update** then says when there's a new release, and **Update…** puts it on the shelf: the Linux file for a Linux recomp, checked against GitHub's checksum. What was set up from your console game stays, with saves, settings and mods, and this PC's copy gets only the files that changed. A file you downloaded yourself works too. The program itself may still rebuild its game code on the next start, when the new version needs it.
- **Wonder** keeps a note outside its folder of where its game files are, which is wrong after it has been to the shelf and back ("Game files not set up"). Steam-Fan tells it at every start (`NX_DATA_ROOT`).
- **All of a game is in its own folder.** SMM2Recomp normally puts its game files and saves in `~/.local/share/smm2recomp`; started from Steam or Steam-Fan it uses the `data` folder in the game's own folder. Was it set up without Steam-Fan before, they move there at the next start (not while another copy of it on this PC uses them). Start it from Steam or Steam-Fan: started by hand, the program looks in its usual place and asks for the game again.
- <a id="windows-versions"></a>**Windows versions.** A Linux recomp doesn't run on Windows, but most projects have a download for Windows too. **Windows version** on the game's page (on a PC paired with a 6-digit code) takes that download: an archive, a folder or the `.exe`. Only what's different is kept, in `windows/` on the shelf; the game's own files, the gigabytes, are there once and both versions use them. Windows PCs then get the game's files without the Linux programs, with the Windows ones on top. Linux PCs notice nothing.
  - **Building it for Windows.** Many recomps turn the console game's code into a library (`.so` on Linux, `.dll` on Windows). The Linux one is no use on Windows, so the box says **not set up yet** until there's a Windows one. Until then each Windows PC builds it itself at the first start, a guest's too: the recomp's own setup opens (Mario Galaxy: press **Prepare**, it takes a few minutes; the game's files are there already). To do it once for all of them, start it on a Windows PC paired with a 6-digit code, then press **Put the finished game on the shelf**. A folder where it was set up already can be added as well: files the game has aren't sent, and saves and settings stay out.
  - Its setup can fail under Proton or Wine: the compiler that comes with some (Zig) locks files in a way Wine 11 doesn't know (`manifest_create Unexpected`). That's not so on Windows.
  - Replacing it keeps what was built. It goes along when the game is moved, renamed or removed.
  - It needs Steam-Fan-Server: that puts the two together. To see on Linux what a Windows PC gets, start Steam-Fan with `STEAM_FAN_SYSTEM=windows` (and other folders for its settings and games).
- Linux programs don't need a file ending: Steam-Fan looks inside the file. It also makes the programs in a Linux game runnable when it copies them.

**Emulator systems.** Each system folder in `roms/` needs an entry under **Settings > Emulators**, with the emulator that plays it: Dolphin (`wii`), Cemu (`WIIU`) and Ryujinx (`Switch`) are set up already. **Get** puts each emulator on the shelf, and Steam-Fan tells you when there's a newer one (see [docs/EMULATORS.md](docs/EMULATORS.md)). Systems without an entry, like `Nintendo 64` and `XBOX 360`, which hold source code right now, are shown in the sidebar and skipped. Wii U update and DLC folders aren't games of their own: they're used with their game (see [Updates and DLC](docs/EMULATORS.md#updates-and-dlc)).

## Where things are on the PC

| What | Where |
|---|---|
| Settings | `~/.config/steam-fan/config.toml` (also holds the optional Steam API key, readable only by you) |
| Library database and history | `~/.local/share/steam-fan/library.db`. Safe to delete: it's rebuilt from the shelf. |
| Artwork | `~/.local/share/steam-fan/art/` (copies from the shelf), `icons/` (icons taken out of each `.exe`) |
| API keys | `~/.config/steam-fan/secrets.env` |
| Fan games | `~/Games/NonSteam/<group>/<game>` (the same place the old scripts used, so games you already have count as installed) |
| Non-Steam games | `~/Games/NonSteam/Non-Steam Games/...` |
| Recomps | `~/Games/Recomps/<group>/<game>` |
| Emulator games | `~/Games/Emulation/<system>/<game>` |
| Steam's files | Steam-Fan backs up `shortcuts.vdf` and `config.vdf` (`*.bak-<date>`) every time it changes them |

## How it's built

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
  windows.rs       the Windows version of a Linux game, beside it on the shelf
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

**Changing the interface:** you need Node.js. Run `cd ui && npm install` once. Then:

- **Live editing:** run `npm run dev` in `ui/`, and in another terminal `cargo run -p steam-fan-app --no-default-features`. The window reloads as you edit `ui/src`.
- **When you're done:** run `npm run build`, then `./install.sh`.

Run the tests with `cargo test`.

## Next steps

1. ~~Steam-Fan-Server~~ and ~~the app as its client~~: done ([docs/SERVER.md](docs/SERVER.md)).
2. ~~Themes~~: done (Settings → Appearance).
3. The Steam archive job (`legacy/nas/archive.sh`) moves into the server, with progress visible in the app.
4. Remote: a "wake the PC and start this game" button. Steam Remote Play already streams every library entry, Steam-Fan ones included.
