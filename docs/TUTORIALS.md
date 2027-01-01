# 🎓 Tutorials: how to do everything

Short steps for every action. Words in **bold** are the buttons, just as they're written in Steam-Fan.

> [!TIP]
> 🟩 = every PC can do it. On a guest's PC it changes **that PC only**, never the shelf. 🔑 = only a PC with **hard pairing** ([what's that?](#soft-hard)).

<a id="index"></a>

## 📑 Index

| | |
|---|---|
| **🚀 [Start](#start)** | [Set up the shelf on a NAS](#nas) · [Without a NAS](#no-nas) · [Install Steam-Fan](#install) |
| **🔗 [Soft and hard](#soft-hard)** | [Hard-pair your own PC](#hard-pair) · [Soft-pair someone else's PC](#soft-pair) · [Change soft to hard, or back](#switch) · [Remove a PC](#unpair) · [Play away from home](#away) · [Place a game softly](#soft-place) · [Move it for real](#hard-move) |
| **▶️ [Play](#play)** | [Play a game](#play-game) · [Get it ready for later](#copy) · [Free up space](#remove-pc) · [Pick a version](#pick-version) · [Play when Steam is down](#steam-down) · [Play on a phone or TV](#phone) |
| **➕ [Add](#add)** | [A game](#add-game) · [Several at once](#add-many) · [A new version](#add-version) · [An emulator game](#add-rom) · [A recomp](#add-recomp) · [A program for another system](#add-windows) · [A mod](#add-mod) · [Extras](#add-extras) · [From a terminal](#terminal) |
| **🗂️ [Tidy up](#tidy)** | [Make a folder](#folder) · [Rename or delete a folder](#folder-edit) · [Rename a game](#rename) · [Put two games together](#together) · [Collections](#collections) |
| **🎨 [Make it pretty](#pretty)** | [Covers and logos](#covers) · [Screenshots](#screenshots) · [The About text](#about) · [Change the look](#look) |
| **🔧 [Repair and update](#repair)** | [Repair a game](#verify) · [Update a game](#update-game) · [Go back to an earlier save](#saves) · [Take a game off the shelf](#off-shelf) · [Get it back](#trash) · [Update Steam-Fan](#update-app) · [Update the server](#update-server) |
| **🕹️ [Emulators](#emulators)** | [Get an emulator](#emulator-get) · [Add keys, firmware or a BIOS](#keys) · [Add a system](#system) · [Updates and DLC](#dlc) |
| **🎮 [Steam](#steam)** | [Show new games in Steam](#steam-update) · [Get covers by themselves](#cover-key) · [A game doesn't start](#no-start) |

---

<a id="start"></a>

## 🚀 Start

<a id="nas"></a>

### 🗄️ Set up the shelf on a NAS

1. On the NAS, install **Container Manager** (Synology: Package Center) and turn on **SSH** (Control Panel → Terminal & SNMP).
2. On your Linux PC, get the project:

   ```bash
   git clone https://github.com/ZA0068/Steam-Fan.git && cd Steam-Fan
   ```

3. Send it to the NAS, with your own name and your NAS's address:

   ```bash
   docker/deploy-nas.sh you@192.168.1.41
   ```

4. Type your NAS password when it asks. At the end it shows a **6-digit code** 🔑. Go on with [hard-pairing your PC](#hard-pair).

More: [SERVER.md](SERVER.md#install-on-the-ds423)

<a id="no-nas"></a>

### 📁 Without a NAS

1. Open **Settings → Shelf**.
2. Press **Folder on this PC**, or **Browse…** for another folder. On Windows that's `C:\Users\you\Games\Shelf`, on Linux and Mac `~/Games/Shelf`.
3. Press **Save settings**.

<a id="install"></a>

### 💻 Install Steam-Fan

- 🪟 **Windows:** open the file ending in `setup.exe` from the [newest release](https://github.com/ZA0068/Steam-Fan/releases/latest).
- 🍎 **Mac** (Apple Silicon): open the `.dmg` and drag Steam-Fan to Applications.
- 🐧 **Linux:** use the `.AppImage`, `.deb` or `.rpm`, or run `./install.sh` in the project's folder ([more](BUILDING.md)).

<p align="right"><a href="#index">⬆️ Index</a></p>

---

<a id="soft-hard"></a>

## 🔗 Soft and hard

Steam-Fan has two kinds of links, for **PCs** and for **games**. The idea is the same both times:

| | 🎟️ Soft | 🔑 Hard |
|---|---|---|
| **A PC** | can do everything **on that PC**; the shelf is read-only | can do **everything** |
| **A game in a folder** | is only **shown** there | really **moves** there |
| **Changes files on the shelf?** | 🟢 No, never | 🟠 Yes |

![Hard: your own PCs, paired with a 6-digit code, can do everything. Soft: a guest's PC, paired with the guest code, can do everything on its own PC but can't change the shelf](pictures/sharing.svg)

<a id="hard-pair"></a>

### 🔑 Hard-pair your own PC

1. On the NAS, get a 6-digit code:

   ```bash
   sudo docker exec steam-fan-server steam-fan-server pair
   ```

2. On the PC, open **Settings**, press **Find on my network** and click the address it finds. Nothing found? Type it yourself, for example `http://192.168.1.41:8484`.
3. Type the code and press **Pair**.

It worked when it says *This PC is paired and can do everything*. The code works **once**, for **10 minutes**.

<a id="soft-pair"></a>

### 🎟️ Soft-pair someone else's PC

1. **On your PC**, open **Settings → Share with other PCs**. There's the **guest code** (press **Make a guest code** if there's none yet).
2. **On the other PC**, install Steam-Fan, open **Settings**, press **Find on my network** and click the address it finds.
3. Type the guest code and press **Pair**.

4. **To play**, press **Play**. If that PC has its own Steam with someone signed in, it asks to add the game there: **Add & play**, or **Play without Steam**. Without Steam the game starts right away. No key is needed.

Done. That PC sees your library with its pictures, downloads and plays. It can also choose its own covers, names, texts, mods and emulators: only that PC sees them. The code stays the same, so it works for the next PC too.

> [!IMPORTANT]
> A guest's saves are **only on that PC**. And a game that says *no program for this system* needs its [Windows program](#add-windows) first.

<a id="switch"></a>

### 🔁 Change soft to hard, or back

- **Soft → hard:** pair that PC again, this time with a 6-digit code.
- **Hard → soft:** take the PC's old pairing away on the NAS, then pair it with the guest code. The first line shows the names, the second removes one:

  ```bash
  sudo docker exec steam-fan-server steam-fan-server devices
  ```

  ```bash
  sudo docker exec steam-fan-server steam-fan-server revoke my-old-pc
  ```

<a id="unpair"></a>

### 🚪 Remove a PC

- 🎟️ **A guest:** **Settings → Share with other PCs → Remove**, beside its name.
- 🔑 **A hard-paired PC:** on the NAS, with `revoke` as above.
- **Nobody new may come in:** press **New code** (the old one stops working) or **Turn off**. PCs that are in stay in.

<a id="away"></a>

### 🌍 Play away from home

1. Put **Tailscale** on the NAS and on the PC.
2. In **Settings → Steam-Fan-Server**, type the NAS's Tailscale address and press **Add without pairing**. The pairing you have works there too.

Steam-Fan tries the addresses from top to bottom. The arrow **↑** moves one up.

<a id="soft-place"></a>

### ↗ Place a game softly 🟩

![Soft: the game is shown in another group, its folder stays. Hard: the folder really moves](pictures/placing.svg)

1. Open the game and press **Move / Rename** (on a guest's PC: **Rename / Place**).
2. Pick **Only place it there**.
3. Choose the group, and the name to show. With **As** you can also show it as a version of another game.
4. Press **Place it there**.

On its page you now see *↗ Placed softly*, with two buttons: **Make it real** moves the folder after all, **Undo** puts it back. (Emulator games can't be placed softly.)

🎟️ On a guest's PC, only that PC shows it there, and there's no **Make it real**. Dragging the cover onto a folder does the same.

<a id="hard-move"></a>

### 📦 Move it for real 🔑

**The quick way:** drag the game's cover onto a folder in the sidebar. **Undo** puts it back.

**With more choices:**

1. Open the game and press **Move / Rename**.
2. Pick **Move the folder**.
3. Choose the kind, the group and the name, and press **Move**.

Saves, pictures, the copy on this PC and the Steam entry with its play time go along.

<p align="right"><a href="#index">⬆️ Index</a></p>

---

<a id="play"></a>

## ▶️ Play

<a id="play-game"></a>

### 🎮 Play a game 🟩

Press **Play**, in Steam or on the game's page. If it isn't on this PC yet, it's copied first.

A game Steam doesn't know yet? Steam-Fan asks, closes Steam, adds the game and starts it.

<a id="copy"></a>

### ⬇️ Get it ready for later 🟩

Open the game and press **Copy to this PC**. After that it also plays without the shelf.

<a id="remove-pc"></a>

### 🧹 Free up space 🟩

Open the game and press **Remove from PC**. The game stays on the shelf.

- 🔑 On your own PC, its saves go to the shelf first.
- 🎟️ On a guest's PC, the saves stay on that PC.

<a id="pick-version"></a>

### 🔢 Pick a version 🟩

Press the small **▾** beside **Play** and choose. Or choose one under **Version** on the page to see its own pictures and text. ★ is the newest, ▶ is the one Steam starts.

<a id="steam-down"></a>

### ☁️ Play when Steam is down 🔑

1. Close Steam.
2. Open the Steam game in Steam-Fan and press **Install from shelf**.
3. Start Steam in offline mode and press **Play**.

This needs the daily Steam job on the NAS ([more](GUIDE.md#steam-games)).

<a id="phone"></a>

### 📱 Play on a phone or TV 🟩

1. Open the **Steam Link** app and pick your PC.
2. Choose any game. Away from home, turn on **Settings → Remote Play** in Steam first.

Touch controls and more: [EMULATORS.md](EMULATORS.md#steam-link-phone-tablet-tv)

<p align="right"><a href="#index">⬆️ Index</a></p>

---

<a id="add"></a>

## ➕ Add 🔑

<a id="add-game"></a>

### ⭐ A game

1. Drop the download (zip, 7z, rar) or a folder onto the window. Or press **Add game → Choose files…**
2. Steam-Fan looks inside: what it is, its name, and the group where games like it are. Check them. Isn't the group clear? Then it asks.
3. Press **Add to shelf**. It's unpacked, and adverts, web links and other clutter stay out.

🔒 **It needs a password?** Type it in. Without it, the game goes onto the shelf **packed**: it can be downloaded, not played.

💡 Drop it **onto a folder** in the sidebar, and the group is filled in already.

<a id="add-many"></a>

### 📚 Several at once

1. Drop all the files together.
2. Pick **Games of their own**, or **Versions of one game** (V1, V2, V3…).
3. Check the names, and press the button that counts them, for example **Add 3 games**.

<a id="add-version"></a>

### 🔢 A new version of a game

1. Open the game and press **＋ Add version**.
2. Give the new version a name, for example `3.2.1`. If there was only one so far, name that one too.
3. Choose **A file or folder on this PC** or **Its download link**, and add it.

Both versions stay, under one name.

<a id="add-rom"></a>

### 🕹️ An emulator game

1. [Get the emulator](#emulator-get) first, and [its keys or BIOS](#keys) if it needs them.
2. Drop the game's file onto the window and pick **Emulator game**.
3. Choose the system (`wii`, `Switch`, `ps2`…), and press **Add to shelf**.

<a id="add-recomp"></a>

### 🛠️ A recomp

1. Drop the recomp's download onto the window and pick **Recomp**.
2. Open its page and press **Play**. Its own setup opens: choose your game files there. That's needed **once**.
3. Close it. On its page, press **Put the finished game on the shelf**.

Every other PC now plays it right away, without setup, game files or keys.

<a id="add-windows"></a>

### 💻 A program for another system

![The shelf keeps the game's big files once, with a small program for Linux and one for Windows](pictures/windows.svg)

1. Get the project's download for **Windows**, **Linux** or a **Mac**. Use the same version as the one you have.
2. Open the game and press **＋ Add program…** under **Programs**. An `.exe`, `.AppImage`, `.dmg` or zip: Steam-Fan sees which system it's for.
3. Look at its line:
   - 🟢 **ready:** nothing left to do.
   - 🟡 **needs setup:** each PC with that system builds the game's code itself at the first start. Press **Set up** or **Prepare** there and wait a few minutes.

The game's own files are **not copied again**. Every PC gets its own system's program and notices nothing of the others.

💡 To spare everyone the wait, start it once on a hard-paired Windows PC, then press **Put the finished game on the shelf**.

<a id="add-mod"></a>

### 🧩 A mod 🟩

1. Open the game and press **Add mod…**
2. Paste a link (GameBanana, GitHub, a direct one), press **Choose files…**, or drop the file there.
3. Press **Add**. The next time you play, it's in the game.

**Remove** takes it out again. It waits in the trash for 30 days.

🎟️ On a guest's PC, download the game first: the mod goes into that PC's copy. A mod of the shelf's can be taken out there too, and **Put back** brings it back.

<a id="add-extras"></a>

### 📎 Extras: updates, DLC, manuals

1. Open the game and press **Add extras…**
2. Choose files or a folder, check the kind beside each one, and press **Add**.

They're kept with the game, on the shelf only. **Download** puts one into this PC's Downloads 🟩.

<a id="terminal"></a>

### ⌨️ All of it from a terminal

```bash
steam-fan add ~/Downloads/*.zip --dry-run
```

Shows what each one is and where it would go. Without `--dry-run` they're added, with **%, size and speed**, here and in Steam-Fan's window. [Every command](GUIDE.md#terminal)

<p align="right"><a href="#index">⬆️ Index</a></p>

---

<a id="tidy"></a>

## 🗂️ Tidy up 🔑

<a id="folder"></a>

### 📁 Make a folder

Press **＋ New folder** under the list in the sidebar. For a folder in a folder, right-click one and pick **New folder inside** (two levels at most).

<a id="folder-edit"></a>

### ✏️ Rename or delete a folder

Right-click the folder:

- **Rename:** its games go along.
- **Delete:** only when there's no game left in it.

<a id="rename"></a>

### 🏷️ Rename a game 🟩

1. Click its title, or press **Move / Rename** and pick **Rename**.
2. Type the new name and press **Rename**.

Saves, pictures and the play time in Steam stay. 🎟️ A guest's name for it is on that PC only.

<a id="together"></a>

### 🤝 Put two games together

Drag one cover onto the other, then choose:

- **Versions of one game:** one tile, and you pick the version to play. Recomps stay in their own folders, with their own Steam entry; other games share one.
- **A folder with both:** they stay two games, side by side.

Did Steam-Fan take different games for versions? Press **Different games?** on the page. The other way round: **Versions of one game?**

<a id="collections"></a>

### 🔖 Collections 🟩

1. Open a game and press **＋ Collection** under its name.
2. Type a name, for example *Favourites*, and press **Add**.

Nothing moves, and a game can be in many. They're all under **Collections** in the sidebar.

<p align="right"><a href="#index">⬆️ Index</a></p>

---

<a id="pretty"></a>

## 🎨 Make it pretty

<a id="covers"></a>

### 🖼️ Covers, banners and logos 🟩

1. Click the cover on the game's page, or open the **Artwork** tab and press **Change**.
2. Pick one from the game's web page or SteamGridDB, press **Upload…**, or paste a link and press **Use link**.

Every PC gets it, and Steam shows it after its next start.

🎟️ On a guest's PC, only that PC shows it. **Use the shelf's** goes back.

<a id="screenshots"></a>

### 📸 Screenshots 🟩

Press **＋ Add screenshots…**, drop pictures onto the page, or press **From a web page…**, paste the address and pick the ones you like.

<a id="about"></a>

### ✍️ The About text and links 🟩

1. Open the game and press **Edit** beside **About**.
2. Fill in what you like: description, who made it, when, its page.
3. Put the **Download link** in too: that's what [updates](#update-game) and repairs use.
4. Press **Save**.

🎟️ On a guest's PC, **Back to the shelf's text** takes the changes away again.

<a id="look"></a>

### 🌈 Change the look of Steam-Fan 🟩

1. Open **Settings → Appearance**.
2. Pick a **Skin**, a colour scheme and a layout. You see it right away.
3. Press **Save look**.

Went wrong? **Ctrl + Shift + 0** brings the default look back. Making your own skin: [SKINS.md](SKINS.md)

<p align="right"><a href="#index">⬆️ Index</a></p>

---

<a id="repair"></a>

## 🔧 Repair and update

<a id="verify"></a>

### ✔️ Repair a game that won't start 🟩

Open the game and press **Verify**. Broken or missing files come from the shelf again. Your saves and settings stay.

Is the game not on this PC? Then **Verify** checks the shelf's copy and repairs it from the download link 🔑.

<a id="update-game"></a>

### ⬆️ Update a game 🔑

1. The game needs a [download link](#about).
2. Press **Check for update**.
3. Is there one? Press **Re-download…** (a recomp: **Update…**) and choose:
   - **Replace the shelf copy**, or
   - **Add as a new version**, and keep the old one too.

Does the link only work in a browser? Download it there and choose **Use a file I downloaded…**

💡 Some games bring their own updater. There the button says **Update to …** with the new version, and **Undo update** goes back.

<a id="saves"></a>

### ⏪ Go back to an earlier save 🟩

1. Close the game.
2. Open its page, find **Earlier saves** and look at the dates.
3. Press **Go back to this save**, then **Yes, go back**.

The save you had is kept too, so you can undo this. The last 10 of each game stay.

<a id="off-shelf"></a>

### 🗑️ Take a game off the shelf 🔑

1. Open the game and press **Remove from shelf**.
2. Has it several versions? Choose one, or the whole game.
3. Press **Remove from shelf** again.

It waits in the trash for **30 days**. Its saves stay on the shelf.

<a id="trash"></a>

### ♻️ Get it back 🟩

Open **Settings → Trash** and press **Restore** beside it. (A guest's trash holds the mods taken out on that PC.)

> [!CAUTION]
> **Delete now** and **Empty trash** delete **for good**. Nothing brings those games back.

<a id="update-app"></a>

### 🔄 Update Steam-Fan 🟩

It does that by itself. To do it right now: **Settings → Steam-Fan → Look now**, then **Restart now**.

<a id="update-server"></a>

### 🗄️ Update the server 🔑

Open **Settings → Steam-Fan-Server** and press **Update server**. It waits until nothing is being copied, and goes back to the old one by itself if the new one doesn't run.

<p align="right"><a href="#index">⬆️ Index</a></p>

---

<a id="emulators"></a>

## 🕹️ Emulators

<a id="emulator-get"></a>

### ⬇️ Get an emulator 🟩

1. Open **Settings → Emulators**.
2. Press **Get** beside it. For one without a download there, press **file…** and choose the one you got yourself.

Every PC takes it from the shelf when it plays. **Check for updates** looks for newer ones.

🎟️ A guest's PC gets the shelf's by itself. One you get there is for that PC only, and is used before the shelf's until you press **use the shelf's**.

<a id="keys"></a>

### 🔐 Add keys, firmware or a BIOS 🟩

1. Open **Settings → Emulators → System files**.
2. Press **Add…** beside what's *missing*, and choose the file from your own console (a zip is fine too).

Steam-Fan checks it and puts it in the right place, for every PC (a guest's: for that PC).

<a id="system"></a>

### 📺 Add a system 🟩

1. In **Settings → Emulators → Systems**, choose one under **Add a system…** and press **Add**.
2. Press **Save settings**, then **Read shelf** in the library.

<a id="dlc"></a>

### 📦 Updates and DLC (Switch and Wii U) 🔑

1. Put the update or DLC file into the game's folder on the shelf (Wii U: its folder beside the games).
2. Press **Read shelf**.

The game's page shows them under **Updates and DLC**, and the emulator uses them the next time you play ([more](EMULATORS.md#updates-and-dlc)).

<p align="right"><a href="#index">⬆️ Index</a></p>

---

<a id="steam"></a>

## 🎮 Steam

<a id="steam-update"></a>

### 👻 Show new games in Steam 🟩

- **Steam is closed:** press **Update Steam library**.
- **Steam is open:** press **Restart Steam & update**. It closes Steam, adds the games and opens it again.

<a id="cover-key"></a>

### 🖼️ Get covers by themselves 🟩

1. Make a free key on [steamgriddb.com](https://www.steamgriddb.com/profile/preferences/api).
2. Paste it under **Settings → Steam and API keys** and press **Save**.
3. Press **Artwork** in the library. Missing covers come by themselves from now on.

A guest's PC gets the shelf's pictures without a key. With its own key it can look for others.

<a id="no-start"></a>

### 🚑 A game doesn't start 🟩

1. Open **Settings → Steam and API keys**. The first line says whether this PC's Steam was found, and who's signed in.
   - 🟡 **Steam wasn't found**, or **nobody has signed in:** on Windows games start without it. To have them in Steam, install it and sign in once with your own account, or put its folder into **Steam folder** further down. On Linux, Windows games need Steam.
   - 🟢 **Signed in:** Steam is fine. No key is needed.
2. Press **Play** again. If it asks to add the game to Steam, press **Add & play**, or on Windows **Play without Steam**.
3. A recomp that's **not set up yet** opens its own setup first. When that's done, press **Play** once more.

<p align="right"><a href="#index">⬆️ Index</a></p>
