# Emulators

Emulator games live in `roms/<system>/` on the shelf, for example `roms/wiiu/`, `roms/switch/Games/` or `roms/ps2/`. They show up in Steam like any other game. When you press Play, Steam-Fan:

1. copies the game to this PC if it isn't there yet;
2. gets the emulator for this PC's system from the shelf, copying only what changed;
3. brings the emulator's newer saves, save states and settings from the shelf;
4. starts the game full screen;
5. after it closes, sends the emulator's newer saves, states and settings back to the shelf.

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
| RPCS3 | Sony's `PS3UPDAT.PUP`: install it in RPCS3 (File > Install Firmware) | carried with RPCS3's folder |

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

Caches (shader caches above all), logs and crash dumps aren't synced. Each PC builds its own.

Firmware and keys (Ryujinx `system/`, RPCS3's firmware, BIOS files for PCSX2 and DuckStation) live in the emulator's data folder. So once you've added them on one PC, every PC gets them.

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
