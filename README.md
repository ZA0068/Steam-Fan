<h1 align="center"><img src="docs/pictures/banner.svg" alt="Steam-Fan: all your games in one place, and all of them in Steam"></h1>

<p align="center"><b>🗄️ Your NAS is the shelf &nbsp;·&nbsp; 💻 your PC is the box &nbsp;·&nbsp; 🎮 Steam is the launcher</b></p>

<p align="center">Press <b>Play</b> in Steam, and the game comes to your PC by itself.</p>

<p align="center">
  <a href="../../releases/latest"><img src="docs/pictures/button-windows.svg" width="200" alt="Download for Windows: setup.exe"></a>
  <a href="#install"><img src="docs/pictures/button-linux.svg" width="200" alt="Install on Linux: install.sh or AppImage"></a>
  <a href="../../releases/latest"><img src="docs/pictures/button-mac.svg" width="200" alt="Download for Mac: .dmg"></a>
  <a href="#nas"><img src="docs/pictures/button-nas.svg" width="200" alt="Set up the NAS: Docker"></a>
</p>

<p align="center">
  <a href="#index">📑 Index</a> &nbsp;·&nbsp;
  <a href="#idea">💡 The idea</a> &nbsp;·&nbsp;
  <a href="#start">🚀 Get started</a> &nbsp;·&nbsp;
  <a href="#play">▶️ Play</a> &nbsp;·&nbsp;
  <a href="#add">➕ Add games</a> &nbsp;·&nbsp;
  <a href="#share">🎟️ Share</a> &nbsp;·&nbsp;
  <a href="#help">🔧 Fix a problem</a> &nbsp;·&nbsp;
  <a href="#more">📚 More</a>
</p>

---

<a id="index"></a>

## 📑 Index

| I want to… | Step by step |
|---|---|
| 🚀 **Start** | [set up a NAS](docs/TUTORIALS.md#nas) · [without a NAS](docs/TUTORIALS.md#no-nas) · [install Steam-Fan](docs/TUTORIALS.md#install) |
| 🔗 **Link softly or hard** | [soft and hard, explained](docs/TUTORIALS.md#soft-hard) · [my own PC](docs/TUTORIALS.md#hard-pair) · [someone else's PC](docs/TUTORIALS.md#soft-pair) · [place a game softly](docs/TUTORIALS.md#soft-place) · [move it for real](docs/TUTORIALS.md#hard-move) |
| ▶️ **Play** | [a game](docs/TUTORIALS.md#play-game) · [get it ready for later](docs/TUTORIALS.md#copy) · [free up space](docs/TUTORIALS.md#remove-pc) · [Steam is down](docs/TUTORIALS.md#steam-down) · [on a phone or TV](docs/TUTORIALS.md#phone) |
| ➕ **Add** | [a game](docs/TUTORIALS.md#add-game) · [a version](docs/TUTORIALS.md#add-version) · [an emulator game](docs/TUTORIALS.md#add-rom) · [a recomp](docs/TUTORIALS.md#add-recomp) · [a program for another system](docs/TUTORIALS.md#add-windows) · [a mod](docs/TUTORIALS.md#add-mod) |
| 🗂️ **Tidy up** | [folders](docs/TUTORIALS.md#folder) · [rename](docs/TUTORIALS.md#rename) · [put games together](docs/TUTORIALS.md#together) · [collections](docs/TUTORIALS.md#collections) |
| 🎨 **Make it pretty** | [covers](docs/TUTORIALS.md#covers) · [screenshots](docs/TUTORIALS.md#screenshots) · [the look](docs/TUTORIALS.md#look) |
| 🔧 **Repair and update** | [a broken game](docs/TUTORIALS.md#verify) · [an old save](docs/TUTORIALS.md#saves) · [the trash](docs/TUTORIALS.md#trash) · [updates](docs/TUTORIALS.md#update-game) |
| 🕹️ **Use emulators** | [get one](docs/TUTORIALS.md#emulator-get) · [keys and BIOS](docs/TUTORIALS.md#keys) · [updates and DLC](docs/TUTORIALS.md#dlc) |

➡️ **All tutorials:** [docs/TUTORIALS.md](docs/TUTORIALS.md)

<a id="idea"></a>

## 💡 The idea

![New games go from the stores to the shelf. Press Play and a game goes from the shelf to your PC; its saves go back to the shelf](docs/pictures/idea.svg)

- 🟦 **The shelf** is your NAS. It keeps **every game**, all your saves and all the pictures.
- 🟩 **Your PC** only holds what you're **playing right now**. Need space? Remove a game: it stays on the shelf, and so do its saves.
- 🟨 **The stores** are where new games come from. A store closes or a link dies? **Your copy is still on the shelf.**

> [!TIP]
> **No NAS?** Any folder on your PC can be the shelf.

## ✨ What you get

| | |
|---|---|
| 🎮 **Everything in Steam** | Fan games, other PC games, recomps and emulator games sit beside your Steam games, with covers, banners and logos |
| 💾 **Saves that follow you** | Stop on one PC, go on with another. The **last 10 saves** of each game are kept, to go back to |
| 🕹️ **Emulators, ready to play** | Steam-Fan gets them, sets them up and keeps them up to date ([more](docs/EMULATORS.md)) |
| 🛠️ **Recomps** | Console games made into PC programs. Set one up **once**, and it plays on your other PCs ([more](docs/GUIDE.md#recomps)) |
| 🧩 **Mods, versions, extras** | Kept with their game: several versions side by side, mods, updates, DLC, manuals |
| 📱 **On your phone or TV** | Play all of it with Steam Link, at home and away ([more](docs/EMULATORS.md#steam-link-phone-tablet-tv)) |
| 🎨 **Your own look** | Five skins, seven colour schemes, or make your own ([more](docs/SKINS.md)) |

<a id="start"></a>

## 🚀 Get started

<a id="nas"></a>

### 1️⃣ Set up the shelf 🗄️

**With a NAS** (Synology with Docker), get the project on your Linux PC first:

```bash
git clone https://github.com/ZA0068/Steam-Fan.git && cd Steam-Fan
```

Then run this, with your own name and your NAS's address:

```bash
docker/deploy-nas.sh you@192.168.1.41
```

It asks for your NAS password, installs **Steam-Fan-Server** and shows a **6-digit code** 🔑. The whole story is in [docs/SERVER.md](docs/SERVER.md#install-on-the-ds423).

**Without a NAS**, skip this step.

<a id="install"></a>

### 2️⃣ Install Steam-Fan 💻

| Your PC | What to do |
|---|---|
| 🪟 **Windows** | Get the file ending in **`setup.exe`** from the [newest release](../../releases/latest) and open it |
| 🍎 **Mac** (Apple Silicon) | Get the **`.dmg`** and drag Steam-Fan to Applications. Windows games need CrossOver or Wine |
| 🐧 **Linux** | Get the **`.AppImage`**, `.deb` or `.rpm`, or build it yourself: |

```bash
sudo pacman -S --needed webkit2gtk-4.1
```

```bash
./install.sh
```

(In the project's folder. The first line is for Arch Linux, and you also need Rust. What the script does: [docs/BUILDING.md](docs/BUILDING.md).)

### 3️⃣ Connect the two 🔗

- 🗄️ **With a NAS:** open **Settings → Find on my network**, type the 6-digit code, press **Pair**.
- 📁 **Without:** open **Settings → Shelf** and press **Folder on this PC**.

Your games show up, and Steam gets them too. 🎉

> [!NOTE]
> **The code is too old?** It works for 10 minutes. This shows a new one, on the NAS: `sudo docker exec steam-fan-server steam-fan-server pair`

<a id="play"></a>

## ▶️ Press Play

![Press Play, the game comes from the shelf with your saves, you play, and the saves go back to the shelf](docs/pictures/play.svg)

It works from **Steam** and from **Steam-Fan**. Every file is checked when it arrives. On Linux, Windows games run through Steam's **Proton**; on a Mac, through CrossOver or Wine.

> [!TIP]
> Want a game ready for later, on a trip for example? Press **Copy to this PC** on its page.

### ☁️ Steam is down? Play anyway

![Every day the NAS updates its copies of your Steam games. When Steam is down, install a game from the shelf and play it in offline mode](docs/pictures/steam-down.svg)

> [!NOTE]
> This needs the daily Steam job on the NAS and the NAS folder on your PC: [how it works](docs/GUIDE.md#steam-games).

<a id="add"></a>

## ➕ Add a game

![Drop a download, say what kind of game it is, and it is unpacked on the shelf, gets a cover and appears in Steam](docs/pictures/add.svg)

**Drop it on the window**, or press **Add game**. That's all.

| Kind | For example |
|---|---|
| ⭐ **Fan game** | Sonic, Mario or Kirby games made by fans |
| 💠 **Non-Steam game** | demos, indie games and other PC games |
| 🛠️ **Recomp** | a console game made into a PC program |
| 🕹️ **Emulator game** | a game for Wii, Wii U, Switch, PlayStation… |

Give a game its **download link**, and **Check for update** tells you when there's a new version.

<a id="share"></a>

## 🔗 Soft and hard: share your library

- 🔑 **Hard pairing** is for **your own PCs**. They can do everything.
- 🎟️ **Soft pairing** is for **someone else's PC**, a guest. It downloads and plays, and can change anything **on its own PC**: pictures, names, mods, emulators. Your shelf is **read-only** for it.

![Your own PCs can do everything. A guest can do everything on its own PC, but can't change the shelf, and its saves stay on that PC](docs/pictures/sharing.svg)

**Pair a guest's PC:**

1. 💻 **On your PC:** Settings → **Share with other PCs** shows the **guest code**.
2. 🎟️ **On the other PC:** install Steam-Fan, Settings → **Find on my network**, type the code, press **Pair**.

**Pair your own PC:** the same, with a 6-digit code from the NAS ([step by step](docs/TUTORIALS.md#hard-pair)).

> [!IMPORTANT]
> A guest **can't break anything**: the server itself refuses every change to the shelf. But a guest's saves are **only on that PC**, so nothing brings them back if it breaks.

### ↗ Games can be linked softly, too

![Soft: the game is shown in another group and its folder stays. Hard: the folder really moves on the shelf](docs/pictures/placing.svg)

On a game's page, press **Move / Rename**. **Only place it there** is the soft way, **Move the folder** the hard one ([step by step](docs/TUTORIALS.md#soft-place)).

<a id="windows-versions"></a>

### 💻 One game on Linux, Windows and a Mac

![The shelf keeps the big game files once. A Linux PC gets them with the Linux program, a Windows PC with the Windows program](docs/pictures/windows.svg)

Add each system's program once, under **Programs** on the game's page: an `.exe`, `.AppImage`, `.dmg` or zip. Every PC then gets the right one by itself. Some recomps build the game once more at their first start there: press **Prepare** and give it a few minutes ([more](docs/GUIDE.md#windows-versions)).

<a id="help"></a>

## 🔧 Something's wrong?

| 😕 What happened | 👉 What to do |
|---|---|
| 🎮 A game won't start | On its page: **Files → Verify** |
| 💾 A save is broken or played over | On its page: **Earlier saves → Go back to this save** |
| 🗑️ I took a game off the shelf by mistake | **Settings → Trash**: it waits there for 30 days |
| 👻 A game isn't in Steam | Press **Restart Steam & update** |
| 🔌 The shelf is offline | Games on this PC **still play**. Their saves are sent when the shelf is back |
| 🎨 The window looks wrong | Press **Ctrl + Shift + 0** (⌘⇧0 on a Mac) |

![Verify repairs your PC from the shelf, and the server repairs the shelf from the game's download link](docs/pictures/repair.svg)

## 🔄 Always up to date

![Steam-Fan looks for a new version every 4 hours, downloads and checks it, waits until nothing is running, and puts it in](docs/pictures/update.svg)

Nothing to do for you. (The `.deb` and `.rpm` only tell you: installing them needs your password.) Switch it off or look right now in **Settings → Steam-Fan**. The server on the NAS has its own button: **Settings → Steam-Fan-Server → Update server**.

<a id="more"></a>

## 📚 More

| | |
|---|---|
| 🎓 [Tutorials](docs/TUTORIALS.md) | every action, step by step |
| 📖 [The guide](docs/GUIDE.md) | every button, folder and terminal command |
| 🕹️ [Emulators](docs/EMULATORS.md) | setting them up, keys and BIOS, controllers, Steam Link |
| 🗄️ [Steam-Fan-Server](docs/SERVER.md) | the NAS: installing, pairing, settings, API |
| 🎨 [Skins](docs/SKINS.md) | changing the look, making your own |
| 🧰 [Building it](docs/BUILDING.md) | the code, changing the interface, releases |

> [!WARNING]
> Steam-Fan brings **no games, keys or BIOS files**. You add your own.
