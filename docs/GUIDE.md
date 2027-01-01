# 📖 The Steam-Fan guide

Everything Steam-Fan can do, in detail. New here? Start with the [README](../README.md). Want steps to follow? See the [tutorials](TUTORIALS.md).

<a id="index"></a>

## 📑 Index

| | |
|---|---|
| 🧭 [Getting around](#around) | 🗄️ [The shelf: games, versions, folders](#shelf) |
| 🎮 [A game's page](#page) | 🛠️ [Recomps](#recomps) and their 💻 [programs for every system](#windows-versions) |
| ➕ [Adding games and the other buttons](#buttons) | 🕹️ [Emulator systems](#emulators) |
| 🎨 [Appearance](#appearance) and 🖼️ [artwork](#artwork) | 🎟️ [Sharing your library](#sharing) |
| 🔄 [Updates of Steam-Fan](#updates) | 🪟 🍎 [Windows and Mac](#systems) |
| 🔗 [Soft and hard](#soft-hard) | 🗄️ [With Steam-Fan-Server](#server) |
| ⌨️ [Terminal commands](#terminal) | 📁 [Where things are on the PC](#where) and 🔑 [API keys](#keys) |

<a id="around"></a>

## 🧭 Getting around

- **Library:** a cover grid of everything on the shelf, grouped by kind or by group (Sonic, Kirby, wii, ...). Search at the top; the slider at the bottom changes the cover size. "on PC" marks games copied to this PC.

- **Getting around, like Steam:** the ‹ › arrows at the top go back and forward through where you've been (sections, games, their tabs); so do the mouse's side buttons and Alt+←/→. Next to them, the path ("Fan games › Sonic Boll (Series) › Boll Deluxe") can be clicked. A game's tags lead to their section: its kind, its group, Windows/Linux, on this PC or only on the shelf. Section titles in a list open just that group.

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="page"></a>

## 🎮 A game's page

A big banner with the logo. Click the cover or logo to change it, the title to rename it. Below it:

### ▶️ Play, copy, remove

**Play** (through Steam; a game Steam doesn't have yet is added first, after a question: Steam closes, opens again with the game and starts it), **Copy to this PC** / **Remove from PC** (saves go to the shelf first).

What happens when you press Play:

1. The game is copied from the shelf if it isn't on this PC yet, with a progress window, and every file is checked against its checksum.
2. Your newer saves and the game's mods come from the shelf.
3. The game starts, through Proton when it's a Windows game on Linux.
4. When you quit, its saves go to the shelf.

Did it close within seconds? Then a window shows Proton's error log.

<a id="steam-games"></a>

### ☁️ Steam games

**Install from shelf** when Steam is down, **Copy to shelf** when this PC has the newer version.

![Every day the NAS updates its copies of your Steam games; when Steam is down, install one from the shelf](pictures/steam-down.svg)

Steam games normally come straight from Steam, as always. The shelf keeps a second copy:

1. Every day at 10:00 a SteamCMD job on the NAS gets the newest version of each of your Steam games ([legacy/nas/archive.sh](../legacy/nas/archive.sh)).
2. Steam's servers are down? Close Steam and press **Install from shelf** on the game's page. It's copied to this PC and put in Steam's library. The NAS folder has to be mounted on the PC for this, also with Steam-Fan-Server.
3. Start Steam in offline mode and play. When the servers are back, Steam updates the game as usual.

### ℹ️ About

A description, who made it, when, the game's page (SFGHQ, itch.io...), its download link (MEGA, Google Drive, direct) and other links. Press **Edit** to write it.

### 🔧 Files: Verify, Check for update, Re-download

- **Verify** works like Steam's "Verify integrity": it checks the copy on this PC against the game's fingerprints (SHA-256) and downloads damaged or missing files again from the shelf, keeping settings and saves the game changed. It never changes the shelf. A game not on this PC gets its shelf copy checked instead, patched from its download link. Games added in the app get fingerprints right away; for others the first Verify records them.
- **Check for update** asks the download link whether it serves a different file now.
- **Re-download** gets the game again from its link, either replacing a damaged shelf copy or adding the download as a new version.
- 🔗 Download links can be direct (forum attachments like SFGHQ's, GitHub, itch.io files), **Game Jolt game pages** (the newest Windows build is picked), **GameBanana pages** like `https://gamebanana.com/mods/548177` (the newest uploaded file; a new upload counts as an update), **GitHub projects** like `https://github.com/STJr/SRB2` (the latest release's Windows game file, e.g. `SRB2-v2215-Full.zip`; a new release counts as an update), Google Drive, Dropbox or MEGA (`sudo pacman -S megatools`).
- 🌐 A link that only works in a browser: download it there and use Re-download > Use a file I downloaded. `steam-fan link <url>` shows what a link leads to without downloading it.

### 🧩 Mods

For fan and non-Steam games.

- **Add mod…** takes a file, a zip/7z/rar, a folder or a link (GameBanana, GitHub, a direct link), unpacks it and keeps it with the game on the shelf, in the folder the game loads mods from: `addons` for Sonic Robo Blast 2, the game's own `mods` folder for others (with `character`, `level`… when it sorts them: Steam-Fan asks when the mod doesn't say). A game without one gets a `Mods` folder beside its program, for you or a mod manager.
- The game's own files never change, with one exception: **Sonic World**. Release 7 to 10 and Ultimate only load characters and stages that their own lists (`Characters.xml`, `Stages.xml`) name, so Steam-Fan adds a line for each and takes it out again with the mod (Release 7 takes 6 characters, Release 8 to 10 26, Ultimate 165; examples make room). DX finds its mods by itself. Voice packs need a line you add by hand; Steam-Fan says which.
- A game kept in versions has mods per version, and **Also add it to** puts one mod in several. Empty, cut-off and web-page "downloads" are refused with the reason. The list also shows mods put there by hand, and marks empty files and ones the game can't load.
- More than 8 mods: the list gets a search field and a button per type, and scrolls in a box of its own.
- Each PC gets added mods, and loses removed ones, the next time it plays; a removed mod waits in the shelf's trash for 30 days. Mods stay when the game is downloaded again, moved or renamed.

### ⏪ Earlier saves

When a save is broken or was played over, **Go back to this save** brings an earlier one back. Before a game's save on the shelf is replaced, the one there is kept with its date; the last 10 stay. The save you had is kept too, so going back can be undone. Settings stay as they are. An emulator keeps the saves of all its games together: Steam-Fan finds each game's own with Cemu, Ryujinx and Dolphin, and goes back in that game only.

### 📎 Extras

Files kept with a game that it doesn't use as it is now: an update newer than a recomp takes, DLC, patches, the console game it was built from, a manual. **Add extras…** copies files or folders to the shelf and sorts them into Game files, Updates, DLC, Patches and Other (by a Switch file's id, else by its name; the list beside each one changes it). They're on the shelf only and never come to a PC with the game, and updating the game doesn't touch them: **Download** puts one in this PC's Downloads. They go along when the game is moved, renamed or joined with another as a version, and stay when it's taken off the shelf. **Remove** moves one to the shelf's trash (30 days).

### 💻 Programs

What starts the game, in one list: a line for **Linux**, **Windows** and **Mac**, as far as it has them. **＋ Add program…** takes an `.exe`, `.AppImage`, `.dmg`, a zip or a folder and sees by itself which system it's for. Every PC gets its own ([more](#windows-versions)). A recomp also says here whether it's set up, and puts the finished game on the shelf.

### 📦 Updates and DLC

**Updates and DLC** (Wii U and Switch games): what the shelf has for this game, and which of it the emulator uses. They come to each PC with the game, or before the next Play ([more](EMULATORS.md#updates-and-dlc)).

### 📸 Screenshots

Add as many as you like (button, drop pictures onto the page, or **From a web page**: paste the SFGHQ page and pick its pictures); click one to see it large, arrow keys to flip through.

### ✏️ Move / Rename

Move it to another group (or between fan games, non-Steam games and recomps), or rename it. Saves, artwork, screenshots, history and the copy on this PC go with it, and Steam keeps the same entry with its play time.

### 🗑️ Remove from shelf

Takes the game (or just the version shown) off the shelf, out of the library, this PC and Steam. It waits in the shelf's trash (`.steam-fan-trash/` on the shelf) for 30 days; **Settings > Trash** puts it back with its pictures, or deletes it for good sooner to free the space. Its saves stay on the shelf, so a game added again later has its progress.

### 🖼️ Artwork

Cover, banner, logo, icon. For each, **Change** lets you pick from a web page (the game's SFGHQ page), from SteamGridDB, upload a file, drop a picture onto the window, or paste a link. Automatic artwork only uses SteamGridDB results whose name really matches, so a fan game without an entry there gets no picture rather than a wrong one.

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="buttons"></a>

## ➕ Adding games and the other buttons

- **Add game:** drop a download (zip, 7z, rar), a folder or a ROM onto the window, or press **Add game**. Steam-Fan sorts it by itself:
  - 📦 It's **unpacked**, also when the game is in an archive inside the archive, or in several parts (`.part1.rar`, `.7z.001`).
  - 🧹 **What isn't the game stays out**: links to websites, shortcuts, `Thumbs.db`; beside a console game also covers, notes and programs. You see what's left out. Your download stays as it is.
  - 📂 **The folder is picked** where games like it are. When that isn't clear, it asks.
  - 🔒 **An archive that can't be unpacked** (it needs a password, or it's damaged) goes onto the shelf **packed**: it can be downloaded, not played. Give the password, if you have it, and it's unpacked like any other.

  Then it gets artwork, and goes into Steam if Steam is closed. Unpacking is gentle: one archive at a time, behind everything else that runs, and it stops before the disk is full.

- **Read shelf** looks for new or changed games, then fills in missing artwork. **Artwork** does only the artwork: new pictures come to this PC and go straight into Steam, which shows them when it starts next (it can stay open). **Update Steam library** adds, updates and removes Steam entries. When Steam is running, the button becomes **Restart Steam & update**: it quits Steam, updates the library and starts Steam again (Steam rewrites its library when it quits, so it can't stay open).

- **Settings:** where the shelf is (the NAS, or any folder on this PC), API keys, where games go on this PC, Proton, emulators.

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="shelf"></a>

## 🗄️ The shelf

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
<shelf>/linux/, windows/, mac/                a game's programs for other systems: only what differs from the game's folder
<shelf>/artwork/                              pictures picked or uploaded in the app
```

### 📂 Which folder is a game

A folder is one game when a program sits directly in it. It's also one game when its programs are only in build folders like `bin/` or `x64/`, when fewer than two subfolders have programs, or when it's laid out like an Unreal game (`Binaries/`, `Engine/`, `<Name>Game/`). Folders that hold only zip files or source code are listed as "no program found" and left out of Steam.

### 🔢 Versions

A folder holding several games (`Sonic World/` with `Sonic World Release 1` ... `Release 10`, `Sonic World DX 1.2.4`) is **one game in several versions**: one library entry, one Steam entry, and a **Version** menu on its page, like Steam's betas.
- **Play uses the newest version.** That's the version whose program file is the newest build; folders called `Old` are never picked.
- **Or a version you choose.** The choice is kept with the game's info on the shelf, so every PC and the server agree.
- **Switching versions:** the Steam entry stays the same, with its playtime and pictures. The next Play copies the chosen version to the PC if it isn't there yet.
- **Saves:** each version has its own.
- **Moving or renaming:** Move/Rename moves the whole game or just one version.
- **Each version has its own profile.** A version is a member of its game, and the game is the group. On the game's page, the **Version** list (★ the newest, ▶ the one Play starts) opens one version. There you can:
  - give it its own cover, logo, banner and icon, and its own description, credits and links;
  - copy just that version to this PC, or remove it;
  - make it the one Play uses.

  Whatever a version leaves empty comes from the newest version, then from the game. A version's own **download link** belongs to it alone, so Check for update and Re-download fetch that version's file. Its pictures and info are kept on the shelf in `artwork/<kind>/<game>/<version>/`.
- **＋ Add version** on a game's page adds a version (Sonic Boll 0.0.1, then 3.2.1…) from a zip, a folder or its own download link. A game that isn't kept in versions yet becomes one: you name the version you already have, and both end up under one entry.
- **A game that's in the library already** can be a version too, without moving: **＋ Add version → A game that's in the library already**. This is the way for recomps (*Mario Kart Wii* and its *Retro Rewind*), whose own tools often look for their folder where it was.
  - One tile with one version list. The tile shows the version you played last, and opens it.
  - Both keep their folder, pictures, text, saves and their own Steam entry, with its play time.
  - **Not a version?** on its page takes it out of the list again.

### 🗂️ Two kinds of groups

- **Folders (physical):** a game's group is the folder it's in (`fangames/Sonic The Hedgehog/...`), and a folder can hold folders of its own (`Sonic The Hedgehog/Classic`), two levels in all. They're listed under **Fan games** and **Non-Steam games** in the sidebar, with how many games each holds; click one to see its games.
  - **Drag a game's cover onto a folder** to put it there. Its folder really moves on the shelf, like **Move / Rename**: its saves, pictures, its copy on this PC and its Steam entry go along. **Undo** puts it back.
  - **Drop a download from your file manager onto a folder** to add it there.
  - **Right-click a folder** for *Add a game here*, *New folder inside*, *Rename* (its games go along) and *Delete* (only when no game is left in it; an emulator's system too). An empty folder is gone at once; one that still holds other files goes into the shelf's trash for 30 days, after a question. A folder without games also has a **Delete folder** button beside its name. **＋ New folder** under the list makes one; right-click *Fan games* for one too.
  - A folder made in the app holds a small marker file (`.steam-fan-collection`), so it stays when its last game moves out, and one game in it isn't taken for the folder itself.
- **Collections (soft):** names you give games, like *Favourites*, *SAGE 2025* or *Multiplayer*. Nothing moves, and a game can be in several. Add one with **＋ Collection** under a game's name; see them all under **Collections** in the sidebar. They're kept with the game's info on the shelf, so every PC and the server see them.

<a id="soft-hard"></a>

### ↗ Soft and hard: place a game, or move it

![Soft: the game is shown in another group and its folder stays. Hard: the folder really moves](pictures/placing.svg)

**Move / Rename** on a game's page has both ways:

- **Only place it there** (soft): nothing moves on the shelf. The game is shown in the group you choose, also in Steam's collections, and every PC sees it that way. It can also be in another game's version list; its own page, saves and Steam entry stay its own. **Make it real** moves the folder later, **Undo** takes the placement back. Emulator games can't be placed softly.
- **Move the folder** (hard): the folder really moves, with its saves, pictures, history, the copy on this PC and its Steam entry. Dragging a cover onto a folder does this too.

PCs have a soft and a hard way as well: see [Sharing your library](#sharing). Step by step: [Soft and hard](TUTORIALS.md#soft-hard).

### 📚 Folders of different games

A folder of *different* games (`Sonic - Infinity Engine/`, `Sonic Adventure/` with Blast, Remix, SX...) is marked as a collection: each game is its own entry, and the folder is shown as their group. Switch between the two on a game's page ("Different games?" / "Versions of one game?"). That writes a small marker file into the folder: `.steam-fan-collection`, or `.steam-fan-versions` for a folder with just one version so far.

### 🔤 Names

Windows file sharing can't pass on `:` in a name: such a folder shows up on the PC as an empty folder plus a garbled copy (`S6G8TJ~9`). Steam-Fan never makes such names: `Sonic: Codename Backstreet` becomes `Sonic - Codename Backstreet`.

### 🛡️ The shelf stays healthy

![Repairs go from the download link to the shelf, and from the shelf to your PC](pictures/repair.svg)

Like Steam's content servers, **the shelf only changes when a game is added or downloaded**: a zip, rar or folder you add, a link the server downloads, a Re-download, an automatic update, a finished recomp or a mod you put there. **Verify** on the PC repairs the PC's copy from the shelf; the server checks the shelf itself and patches it from the game's download link.

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="recomps"></a>

## 🛠️ Recomps

Console games made into PC programs.

Programs like SMM2Recomp and Super3D have their own section, **Recomps**: add the download, copy it, press Play. They build what they need from your own copy of the console game the first time; their own window asks for its files.
- **The finished game can go to the shelf too.** Once it's set up on a PC, its page has **Put the finished game on the shelf**. After that it plays right after it's copied to a PC, without the setup, your game files or keys, also when you removed it from this PC. It goes into the game's `data` folder on the shelf; only what the shelf lacks is sent.
- What's only right on one PC stays there: logs, and what was prepared for its graphics card.
- One that comes with a `recomplauncher.json` (Super3D) is started the way that file says. Until it's set up on a PC, Play opens its launcher.
- After playing, only its saves, settings and mods go to the shelf, never the gigabytes it built. That includes SMM2Recomp's. Its 100 Mario runs and won costumes count as saves; what it can download again (its offline course pack, its server's cache) stays on the PC. What any recomp prepares for your graphics card (hundreds of megabytes), its logs and updates it got itself aren't saves either, so Steam stops showing the game as running a moment after it's closed. With a server, this PC also remembers what the server has of a game, because asking after every game took it up to a minute for one with tens of thousands of files.
- **Controllers (Linux):** started from Steam, a recomp opens a window Steam can see (X11). In a Wayland window Steam takes the controller away from the game after a few seconds. Turn the controller on before you press Play.
- **Closing one (Linux):** some recomps crash the moment you close their window with X. Steam-Fan starts them so that Linux writes no crash file (over 10 GB) then: the window goes away at once instead of hanging for half a minute. On the first start after a download some prepare their graphics for a minute or two (3D World). They only close once that's done.
- **A new version:** put the project's GitHub page in About > Edit as the download link. **Check for update** then says when there's a new release, and **Update…** puts it on the shelf: the Linux file for a Linux recomp, checked against GitHub's checksum. What was set up from your console game stays, with saves, settings and mods, and this PC's copy gets only the files that changed. A file you downloaded yourself works too. The program itself may still rebuild its game code on the next start, when the new version needs it.
- **Wonder** keeps a note outside its folder of where its game files are, which is wrong after it has been to the shelf and back ("Game files not set up"). Steam-Fan tells it at every start (`NX_DATA_ROOT`).
- **All of a game is in its own folder.** SMM2Recomp normally puts its game files and saves in `~/.local/share/smm2recomp`; started from Steam or Steam-Fan it uses the `data` folder in the game's own folder. Was it set up without Steam-Fan before, they move there at the next start (not while another copy of it on this PC uses them). Start it from Steam or Steam-Fan: started by hand, the program looks in its usual place and asks for the game again.
- Linux programs don't need a file ending: Steam-Fan looks inside the file. It also makes the programs in a Linux game runnable when it copies them.

<a id="windows-versions"></a>

### 💻 One game, a program for every system

![The shelf keeps the game's big files once and adds the Linux and the Windows program](pictures/windows.svg)

A Linux recomp doesn't run on Windows, but most projects have a download for Windows too, and many fan games have one for Linux or a Mac. **＋ Add program…** under **Programs** on the game's page (on a PC paired with a 6-digit code) takes it: an archive, a folder, or the `.exe`, `.AppImage` or `.dmg` itself. Only what's different is kept, in `windows/`, `linux/` or `mac/` on the shelf; the game's own files, the gigabytes, are there once and all of them use them.

| This PC | starts |
|---|---|
| 🐧 Linux | the Linux program, else the Windows one through Proton |
| 🪟 Windows | the Windows program |
| 🍎 Mac | the Mac program, else the Windows one through Wine |

- **The same system again** replaces that one, and what was built for it stays. The game's own program gets a newer version with **Update…** or **Re-download…** instead.
- **A copy that's on this PC already** plays on as it is. Press **Verify** to give it the new program.
- **On a Mac** a `.dmg` is opened by itself at the first start. (Nobody has tried Steam-Fan's Mac part on a real Mac yet.)

- **Building it for Windows.** Many recomps turn the console game's code into a library (`.so` on Linux, `.dll` on Windows). The Linux one is no use on Windows, so its line says **needs setup** until there's a Windows one. Until then each Windows PC builds it itself at the first start, a guest's too: the recomp's own setup opens (Mario Galaxy: press **Prepare**, it takes a few minutes; the game's files are there already). To do it once for all of them, start it on a Windows PC paired with a 6-digit code, then press **Put the finished game on the shelf**. A folder where it was set up already can be added as well: files the game has aren't sent, and saves and settings stay out.
- **Its own menu.** A recomp that opens with a menu on Linux (settings, online co-op, mods) does so on Windows too: New Super Mario Bros. U Deluxe, Wonder, Odyssey and Breath of the Wild. Others go straight into the game on both.
- **New Super Mario Bros. U Deluxe closes when File 1 is chosen?** The recomp (Reluxe 0.0.5) does that itself: left at the title screen for half a minute, it writes a blank game into an empty File 1. Steam-Fan empties that file again before the game starts. Files with a game in them aren't touched.
- **When a setup asks for the game**, choose the game's own folder (its page shows where it is): the game's files are in there already. Some setups also want your console's keys; Steam-Fan never puts those on the shelf by itself.
- Its setup can fail under Proton or Wine: the compiler that comes with some (Zig) locks files in a way Wine 11 doesn't know (`manifest_create Unexpected`). That's not so on Windows.
- They go along when the game is moved, renamed or removed.
- It needs Steam-Fan-Server: that puts the two together. To see on Linux what a Windows PC gets, start Steam-Fan with `STEAM_FAN_SYSTEM=windows` (and other folders for its settings and games).

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="emulators"></a>

## 🕹️ Emulator systems

Each system folder in `roms/` needs an entry under **Settings > Emulators**, with the emulator that plays it: Dolphin (`wii`), Cemu (`WIIU`) and Ryujinx (`Switch`) are set up already. **Get** puts each emulator on the shelf, and Steam-Fan tells you when there's a newer one (see [EMULATORS.md](EMULATORS.md)). Systems without an entry, like `Nintendo 64` and `XBOX 360`, which hold source code right now, are shown in the sidebar and skipped. Wii U update and DLC folders aren't games of their own: they're used with their game (see [Updates and DLC](EMULATORS.md#updates-and-dlc)).

Emulators are kept on the shelf like games. **Settings → Emulators → Get** downloads them for you, or you can add one from a file. Each PC copies the one it needs and sets it up to keep everything in its own folder. Saves, save states and settings (controller layouts too) sync through the shelf. Everything, including how to play on your phone with Steam Link (at home and away, touch controls included): [EMULATORS.md](EMULATORS.md).

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="appearance"></a>

## 🎨 Appearance

Settings → **Appearance** changes how Steam-Fan looks:

- **Skins** change the whole look: layout, icons and style. Five are built in:
  - **Steam-Fan**: the standard grid.
  - **Cards**: in the style of Gameyfin.
  - **Details**: a list with columns, in the style of Playnite's details view.
  - **Media center**: rows of big covers under a spotlight, for the TV and arrow keys, in the style of Kodi.
  - **Steam**.

  You can install skins from a zip or a folder, or make your own with **Save my look as a skin…**. How they work, and how to write one: [SKINS.md](SKINS.md). An example to copy is in [skins/Neon](../skins/Neon/).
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

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="artwork"></a>

## 🖼️ Artwork

Pictures you pick or upload are saved **on the shelf** in `artwork/<game>/` (with `info.toml` for the About text and `screenshots/`), so every PC gets them and they survive with the games. Pictures you put inside a game's own folder also count: `cover.*`, `folder.*`, `boxart.*`, `hero.*`, `logo.*`, `icon.*`. Missing covers are fetched from SteamGridDB automatically, once per game, with the SteamGridDB key in this PC's **Settings** (with a server: the server's own key if it has one, else this PC's).

**Steam's own games** show Steam's pictures: the cover, banner and logo Steam keeps on this PC, so they're there without internet too. Their About text (what the game is, who made it, when it came out) comes from the game's public store page; it's asked once per game, slowly in the background or when you open the game, and kept on this PC with a sharper cover. **Edit** and the **Artwork** tab work for these games as well: what you set yourself wins, and goes to the shelf. **Use Steam's own** takes a picture back out, also from Steam. A game Steam doesn't sell any more may have neither.

A copy of each picture is kept on this PC, and the pictures are also copied into **Steam's own artwork folder**. Steam's library then shows the same covers, banners, logos and icons. Steam reads new artwork when it starts.

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="sharing"></a>

## 🎟️ Sharing your library

![Your own PCs can do everything, a guest can do everything on its own PC only](pictures/sharing.svg)

Settings → **Share with other PCs** shows a **guest code**. A PC paired with it (Settings → **Find on my network**, type the code, **Pair**) is a guest:

| | A guest | Paired with a 6-digit code |
|---|---|---|
| see the library, download games, play them, remove its own copy | yes | yes |
| 🎨 change pictures, screenshots, names, text, collections, and the group a game is shown in | on that PC only | for every PC |
| 🧩 add mods, take mods out | in its own copy of the game | for every PC |
| 🕹️ get emulators, add keys, firmware or a BIOS | on that PC only | for every PC |
| ⏪ go back to an earlier save, restore from the trash | its own | the shelf's |
| 📎 extras | download | download, add, sort, remove |
| add games and versions, move or delete them on the shelf, make folders | no | yes |
| saves | stay on that PC | go to the shelf, so every PC continues |
| Steam games | not shown (Steam shares those itself, with Steam Families) | yes |

**Windows PCs** play Windows games, and Linux recomps once the shelf has their Windows program ([more](#windows-versions)). Until then such a game says "no program for this system" there, and can't be downloaded.

The guest code stays the same until you press **New code** or **Turn off**; PCs that are in stay in until you press **Remove** beside them. The server refuses a guest's changes to the shelf itself, whatever app asks.

**What a guest changes** is laid over the shelf's on that PC. What it didn't change keeps following the shelf: a new cover on the shelf still arrives, unless the guest chose its own. **Use the shelf's** (Artwork tab), **Back to the shelf's text** (About), **Show the shelf's again** (Screenshots), **Put back** (Mods) and **use the shelf's** (Emulators) undo it. When you rename or move a game on the shelf, what guests changed about it starts over.

**Pictures come along by themselves**: covers and banners of every game on the shelf, recomps too, the ones on the PC first. On Windows a guest can play with or without Steam: with **its own Steam** (installed there, with someone signed in) games are in Steam's library too; without one, Play starts them directly. No key is needed ([more](#keys)). A guest's own Steam library isn't shown in Steam-Fan, with a key or without.

**Everybody has their own saves.** A guest never gets yours: not from the shelf's saves, and not those that lie in a game's own folder there because you played it before you added it (a recomp's `save` folder, profiles, online name, logs). It starts every recomp from the beginning. Its settings do come along, and so do saves a fan game was downloaded with, since some don't start without. A game a guest got with Steam-Fan 0.7.0 or older may still have yours: remove it from that PC and download it again.

A guest's saves are only on its PC: nothing brings them back if that PC breaks. Emulator games come with the emulator, and with the keys, firmware or BIOS they need to start.

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="updates"></a>

## 🔄 Updates of Steam-Fan

![Steam-Fan looks for a new version, downloads it, waits and puts it in](pictures/update.svg)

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

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="systems"></a>

## 🪟 🍎 Windows and Mac

GitHub Actions builds the app for all three systems on every push. The files are under the run's
**Artifacts**, and a `v*` tag also turns them into a release:

- **Windows**: `-setup.exe` (recommended: it later updates itself without asking) or an `.msi`. Windows games run directly, without Proton. Steam is found through the registry.
- **macOS** (11 or newer, Apple Silicon): a `.dmg`. Windows fan games run through **CrossOver**
  (a bottle named `Steam-Fan`) or **Wine** (`brew install --cask wine-stable`); set another command under Settings → This PC → Wine.
  macOS games run directly.
- **Linux**: `.deb`, `.rpm` and `.AppImage`, or `./install.sh` as above.

Steam entries work the same on all three systems: Steam starts `steam-fan`, and it gets the game ready first.

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="server"></a>

## 🗄️ With Steam-Fan-Server

Settings → **Steam-Fan-Server**: add the server's address with a pairing code
(`docker exec steam-fan-server steam-fan-server pair` on the NAS), and add the Tailscale address too.
After that the share doesn't need to be mounted, and any PC on Tailscale works. Games, pictures and saves come from the server, and
adding, re-downloading and updating become requests that the server carries out. Details are in [SERVER.md](SERVER.md#the-app-as-a-client).
From the terminal: `steam-fan server pair http://192.168.1.41:8484 123456`, `steam-fan server status`.

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="keys"></a>

## 🔑 API keys

**Starting games needs no key**, on any PC. Games start through the Steam that's installed on that PC, with the account that signed in there; **Settings → Steam and API keys** shows which one that is.

Steam isn't a must either. On Windows and Mac, fan games, recomps and emulator games start directly when there's no Steam, or nobody signed in to it; when Steam is there but doesn't have the game yet, Play asks whether to add it, and offers **Play without Steam** as well. Without Steam there's no Steam overlay, and Steam doesn't count the playtime. On Linux, Windows games need Steam, because Proton comes with it.

Every PC has **its own keys**, a guest's too. They stay on that PC and are never sent to the shelf.

| Key | What it's for | On a guest's PC |
|---|---|---|
| **SteamGridDB** | finds covers, banners, logos and icons | optional: the shelf's pictures come without it; with it, that PC can look for others |
| **Steam Web API** + **Steam id** | belong to that PC's own Steam account; **Test the Steam key** says how many games it has | optional |

They're kept in `secrets.env` beside the settings ([where](#where)), not in the settings file:

```text
STEAMGRIDDB_API_KEY=...
STEAM_API_KEY=...        # optional
STEAM_ID=...             # optional; empty: the account signed in to Steam on this PC
```

Set them in **Settings** or edit the file. An environment variable with the same name wins over the file.

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="terminal"></a>

## ⌨️ Terminal commands

Everything the window does on the shelf, a terminal does too. `steam-fan help` lists the commands, `steam-fan help add` explains one. A game is named by its name, a part of it, or its id.

Uploads and downloads show their **%, size, speed and time left**, and they're in the window's bottom line too, with Stop, wherever they were started.

**👀 Look**

```text
steam-fan                                  open the library window
steam-fan status                           the shelf, the library, the trash, what's running
steam-fan status "Pikmin 4"                everything about one game
steam-fan list [text] [--installed] [--kind rom] [--group Kirby] [--packed]
steam-fan jobs [--watch] [--stop 1]        what's being copied now, in the window and in terminals
steam-fan read [--all]                     read the shelf again
```

**➕ Add**

```text
steam-fan add <file or folder>...          unpack, leave the clutter out, pick the folder
      --dry-run                            only say what it is and where it would go
      --group "Sonic The Hedgehog"  --kind fan|nonsteam|recomp|rom  --name ...  --version V2  --password ...
steam-fan redownload "Sonic Robo Blast 2" [--version v2.2.14] [--file sqc.zip]   again, from its download link or a file
steam-fan link <url>                       what a download link leads to
```

**✏️ Change**

```text
steam-fan move "Kirby Air" --to "Kirby/Racing" [--name ...] [--kind recomp]
steam-fan move "Kirby Air" --to Racing --softly      only show it there; --back undoes that
steam-fan rename "Kirby Air" --title "Kirby Air Ride" [--folder ...] [--version OLD=NEW]
steam-fan edit "Kirby Air" --about "..." --developer ... --link <url> --tag Racing     without options: show it
steam-fan picture "Kirby Air" --set cover=cover.png --screenshot shot.png [--remove logo]
steam-fan versions "Sonic World" [--play V2] [--newest V2]
steam-fan join <game> <other>              make two games versions of one; separate: the other way
steam-fan join "Mario Kart Wii" "Mario Kart Wii Retro Rewind"   recomps (and with --softly): one list, nothing moves
steam-fan folder list | make Sonic/Classic --kind fan | rename Sonic "Sonic The Hedgehog" | delete Sonic
```

**📄 Files, extras, mods**

```text
steam-fan files "Pikmin 4"                 every file of it on the shelf
steam-fan files "Pikmin 4" --add new.exe [--to data/] | --get data/a.pak | --rename a.txt b.txt | --remove old.dll
steam-fan extras "Pikmin 4" --add update.nsp --as updates | --download update.nsp | --rename a.nsp b.nsp | --sort a.nsp dlc | --remove a.nsp
steam-fan extras "Breath of the Wild" [--get]        an emulator game's updates and DLC, and which are used
steam-fan mods "Sonic Robo Blast 2" [--add <file or link>] [--remove <mod>]
steam-fan programs "Super Mario 3D World" [--add game.exe] [--remove windows]          one for each system (Linux, Windows, Mac)
steam-fan recomp "Super Mario 3D World" [--send]     put the finished recomp on the shelf
```

**🗑️ Take away, and back**

```text
steam-fan delete "Kirby Air" [--version V2]          off the shelf, into its trash for 30 days
steam-fan trash | trash restore "Kirby Air"          what's in it; put one back
steam-fan trash delete 1 --yes | trash empty --yes   for good
```

**🎮 This PC and Steam**

```text
steam-fan install "Super Mario 63"                   copy it to this PC; remove: take it off this PC
steam-fan saves "New Super Mario Bros" [--back 2]    its earlier saves
steam-fan verify "Sonic Robo Blast 2"                repair the PC copy from the shelf
steam-fan sync [--dry-run] [--only "Mario 63"]       put the library into Steam (Steam closed)
steam-fan art [--again]                              artwork: from the shelf, and what's missing
steam-fan steam                                      update the library, then start Steam
steam-fan archive list | restore <appid> | upload <appid>
steam-fan emulators [--check] [--update cemu]
steam-fan server status | pair <url> <code> | find | update
```

**🤖 In scripts:** `--json` gives `status`, `list`, `jobs`, `trash`, `folder list`, `files`, `info` and `add --dry-run` as JSON. The exit code is 0 when it worked, 1 when it didn't, 2 when the command was wrong, and 3 when `add` has to be told the folder. A 🟩 soft-paired PC can look, download and change things for itself; what would change the shelf is refused.

<p align="right"><a href="#index">⬆️ Index</a></p>

<a id="where"></a>

## 📁 Where things are on the PC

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
| On Windows | settings and keys in `%APPDATA%\steam-fan`, games in `C:\Users\<name>\Games\...` with the same folders inside |
| On a Mac | settings and keys in `~/Library/Application Support/steam-fan`, games in `~/Games/...` |
| Steam's files | Steam-Fan backs up `shortcuts.vdf` and `config.vdf` (`*.bak-<date>`) every time it changes them |
