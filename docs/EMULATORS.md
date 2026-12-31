# Emulators

**📑 Index:** [Setting it up](#setting-it-up) · [System files (keys, firmware, BIOS)](#system-files-keys-firmware-bios) · [Where things are](#where-things-are) · [Updates and DLC](#updates-and-dlc) · [When a game stops](#when-a-game-stops) · [Controllers](#controllers) · [Steam Link (phone, tablet, TV)](#steam-link-phone-tablet-tv)

Emulator games live in `roms/<system>/` on the shelf, for example `roms/wiiu/`, `roms/switch/Games/` or `roms/ps2/`. They show up in Steam like any other game. When you press Play, Steam-Fan:

1. copies the game to this PC if it isn't there yet;
2. gets the emulator for this PC's system from the shelf, copying only what changed;
3. brings the emulator's newer saves, save states and settings from the shelf;
4. starts the game full screen;
5. after it closes, sends the emulator's newer saves, states and settings back to the shelf.
   Saves beside the game's file go too; games, updates, DLC and archives someone put there don't.

So you can play on one PC and continue on another, or on the same PC over Steam Link.

## Setting it up

Go to **Settings → Emulators**.

**Emulators on the shelf** (the table):
- **Get** downloads the newest release onto the shelf (with Steam-Fan-Server, the server downloads it). This works for Dolphin (Linux), Cemu, Ryujinx, PCSX2, DuckStation, RPCS3, mGBA, melonDS and Azahar.
  Ryujinx also has **canary**: its test builds, with every change as soon as it's made (newer, less tested).
- **file…** / **folder…** add one you downloaded yourself: the AppImage, the zip/7z/tar, or the unpacked folder. Use these for Dolphin for Windows, which has no download Steam-Fan knows. The version is read from the file name (`ryujinx-canary-1.4.14-x64.appimage` is canary 1.4.14).
- **Newer versions:** Steam-Fan looks once a day (or now, with **Check for updates**) and shows **Update to …** beside an emulator that has a newer one. An emulator on canary is compared with canary builds. **use canary** / **use releases** switches Ryujinx between them.
- An update reaches each PC the next time it plays: the old program goes and its settings, saves and keys move to the new one.

From a terminal: `steam-fan emulators` lists them (`--check` looks for newer ones now, `--update ryujinx` updates one).

**Systems:** pick which emulator plays each `roms/` folder. **Add a system…** lists the ones Steam-Fan knows. **My own command…** keeps any emulator you set up yourself, with your own command line.

On Linux, if the shelf has no copy of an emulator, an installed package is used instead (`dolphin-emu`, `ryujinx`, `pcsx2-qt`…). Dolphin and Ryujinx are pointed at a data folder in Steam-Fan's emulator folder, so their saves still sync.

| Emulator | Plays (`roms/…`) | Download |
|---|---|---|
| Dolphin | wii, gc | Get on Linux (an AppImage of each release, by pkgforge-dev); Windows: dolphin-emu.org, then file… |
| Cemu | wiiu | Get |
| Ryujinx | switch | Get, or canary (from git.ryujinx.app) |
| PCSX2 | ps2 | Get |
| DuckStation | ps1, psx | Get |
| PPSSPP | psp | Get (Linux AppImage, Windows zip) |
| RPCS3 | ps3 | Get |
| mGBA | gba, gb, gbc | Get |
| melonDS | nds | Get |
| Azahar | 3ds | Get |

## System files (keys, firmware, BIOS)

Some emulators need files from your own console before games start. In **Settings > Emulators > System files**, pick the file, a zip or a folder: Steam-Fan takes out what's needed, checks it, and puts it where the emulator looks, in its folder on the shelf, for Linux and Windows. Every PC gets it the next time it plays. Steam-Fan never downloads these: only the files you pick.

| Emulator | Needs | Goes to (in `emulators/<id>/data-linux/`) |
|---|---|---|
| Ryujinx | `prod.keys`, `title.keys` | `Ryujinx/system/` |
| Ryujinx | firmware (its zip, or the folder of `.nca` files); not newer than the keys | `Ryujinx/bis/system/Contents/registered/<name>.nca/00`, replacing the one before |
| PCSX2 | a PS2 BIOS (`.bin`, 4 MB) | `.config/PCSX2/bios/` |
| DuckStation | a PS1 BIOS (`.bin`, 512 KB) | `.local/share/duckstation/bios/` |
| Cemu | `keys.txt`, only for `.wud`/`.wux` dumps | `.local/share/Cemu/` |
| Azahar | `aes_keys.txt`, only for encrypted games | `.local/share/azahar-emu/sysdata/` |
| RPCS3 | Sony's `PS3UPDAT.PUP` | the shelf's RPCS3 (0.0.41 or newer) installs it on this Linux PC, into `.config/rpcs3/dev_flash`; then it's carried with RPCS3's folder. On Windows: RPCS3's File > Install Firmware |

What an emulator needs is only called *missing* once the shelf has a game for it.

A file that isn't what's asked for is refused with the reason: a PS2 BIOS picked for DuckStation, a `prod.keys` that isn't a keys file, a single `.nca` instead of a firmware.

## Where things are

| | |
|---|---|
| `emulators/<name>/linux/`, `…/windows/` | the emulator on the shelf, one folder per system |
| `emulators/<name>/data-linux/`, `…/data-windows/` | its saves, save states and settings; the newest file wins, nothing is deleted |
| `~/Games/Emulation/Emulators/<name>/` | the emulator on this PC (Settings → This PC → Emulator games go to) |

Each emulator is set up to keep everything in its own folder:
- an AppImage gets a `<file>.AppImage.home` folder beside it, which it uses as its home folder;
- Windows builds get their portable marker (`portable.txt`, `portable.ini` or a `portable/` folder);
- Dolphin and Ryujinx as packages get `-u` / `-r` pointing at a data folder.
- Ryujinx's AppImage gets `-r` with its `.home/Ryujinx` folder. Without it, it switches to an empty `.config/Ryujinx` as soon as anything makes a `.config` folder there ("RYU-0001: Keys not found").

Caches (shader caches above all), logs and crash dumps aren't synced. Each PC builds its own. Nor is Dolphin's virtual SD card (`WiiSD.raw`, 128 MB or more): Dolphin makes it itself, and saves aren't on it.

Firmware and keys (Ryujinx `system/`, RPCS3's firmware, BIOS files for PCSX2 and DuckStation) live in the emulator's data folder. So once you've added them on one PC, every PC gets them.

## Updates and DLC

An emulator only uses the updates and DLC it knows of, so Steam-Fan finds them on the shelf, copies them to the PC with the game, and tells the emulator. The game's page lists what was found under **Updates and DLC** and which of them is used; `steam-fan extras "<game>"` shows the same (`--get` copies them now). One added to the shelf later comes before the next Play, on every PC. The newest update is used.

**Wii U (Cemu).** Put the update's or DLC's folder on the shelf beside the games. Its name doesn't matter: Steam-Fan knows it by the id inside (`code/app.xml`, or `title.tmd` for one still packed as Nintendo sends it). On the PC they're kept in `Updates and DLC`, in the system's folder, and Cemu gets links to them; nothing is installed twice. One still packed needs Cemu's keys and all its files. When files are missing, the page says **not whole**: Cemu doesn't open those.

**Switch (Ryujinx).** Put the `.nsp` in the game's folder on the shelf. Its name doesn't matter when the file itself says what it is, or has the id in its name (`… [01009B90006DC800][v393216].nsp`).

- If you choose another update in Ryujinx, or none, or turn a DLC off, that stays.
- Updates and DLC packed into the game's own file (`… +[v3.0.1].xci`) are used too. Ryujinx finds the DLC in there itself, when you open it once by itself.
- A game without its id in the file name gets its update from the second start on: Steam-Fan first has to hear the id from Ryujinx.
- Compressed files (`.nsz`) aren't handled.

## When a game stops

**If Ryujinx hangs when you stop a game:** it sometimes never finishes stopping, and then neither its menu nor its window reacts. When it's still stuck 15 seconds after the game was stopped, Steam-Fan closes it and backs up your saves. Going back to Ryujinx's list of games, or its Restart, is left alone.

**If you press Stop in Steam:** that ends Steam-Fan together with the game, before it can back up your saves. They are still on this PC: Steam-Fan's app sends them to the shelf within seconds when it's open (or in the tray), otherwise when you start that game again. This goes for fan games too.

## Controllers

Steam passes every controller to the games it starts as one standard Xbox-style controller (Steam Input). That's true for PlayStation, Switch Pro and 8BitDo controllers, a Steam Deck, and **the Steam Link app's touch controls**. So:

1. **Set up the controls in each emulator once**, on any PC, with any controller. Most emulators have an "automatic mapping" button.
2. Steam-Fan syncs the emulator's settings, so every PC and every controller uses that same setup.

If a controller does nothing in a game, make sure Steam Input is on for that game: in Steam, right-click it → **Properties → Controller → Enable Steam Input**.

## Steam Link (phone, tablet, TV)

Steam-Fan's games are normal Steam entries, so the Steam Link app streams them: fan games, non-Steam games and emulator games.

- **At home:** open the Steam Link app on the phone and pick your PC.
- **Away from home:** in Steam on the PC, go to **Settings → Remote Play** and turn it on. Then sign in to the same Steam account in the Steam Link app. It connects through Valve's servers, and the games still come from your NAS at home.
- **Touch controls:** they appear when no controller is connected to the phone. Non-Steam games start in mouse mode. While streaming, tap **…** → touch controls, switch to **Controller**, and pick a gamepad layout. Steam Link remembers it per game. For games that only read the keyboard, set Steam Input to send keys: in Steam on the PC, **Properties → Controller → Enable Steam Input → Controller Layout → Templates → "Gamepad with Keyboard"**.
- If the "copying from the shelf" window is in the way the first time you play a game, wait until it's done. The game starts right after it.
