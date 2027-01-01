# Steam-Fan-Server

**📑 Index:** [Install on the DS423+](#install-on-the-ds423) · [Pair a PC](#pair-a-pc) · [Reaching it](#reaching-it) · [Settings](#settings) · [API](#api) · [The app as a client](#the-app-as-a-client)

The shelf as a service. It runs in Docker on the NAS, next to the games, and does
the heavy work so the PC app doesn't have to:

- **Catalog:** reads the shelf every 15 minutes (and when asked) and keeps the database.
- **Downloads:** direct links (SFGHQ attachments, itch.io files), GitHub projects' latest release, Game Jolt game pages, GameBanana pages, Google Drive,
  Dropbox and MEGA (megatools is in the image). Unpacks zip, 7z, rar and tar.
- **Adding from a PC:** on the home network the PC unpacks the archive itself (far quicker than
  the NAS) and sends the files, which the server writes straight into place with their checksums.
  From outside (Tailscale) the archive goes as it is: the server unpacks it in
  `<shelf>/.steam-fan-incoming` and moves it into place, so nothing is copied twice. Jobs show
  how far unpacking is, Stop really stops it, and the same game can't be added twice at once.
- **Updates:** every 12 hours it asks each game's download link whether it serves a
  new file. It reports it, or with `SF_AUTO_UPDATE=replace` downloads it by itself.
- **Integrity:** keeps SHA-256 checksums of every game; verify on the server.
- **Versions, artwork, info:** same rules as the app (SteamGridDB, uploads, screenshots).
- **Game files to the PC:** every file can be fetched on its own, resumably (HTTP `Range`),
  with its size and checksum, so a PC fetches only what changed.

```
PC (Steam-Fan app)  ── Tailscale ─▶  NAS: steam-fan-server (Docker)  ──▶  /volume1/steam-games
   asks, plays                         catalog · downloads · updates        (the shelf)
   ◀──────────── game files, pictures, info ──────────────
```

The app gets everything from the server. Is the NAS's share mounted on a PC as well? Then
the app uses that when no server answers.

## Install on the DS423+

**One command, on the PC:**

```sh
cd ~/Projects/Steam-Fan && docker/deploy-nas.sh zain@192.168.1.41
```

It asks for your NAS password (SSH, then sudo) and:

1. finds your DSM user and group numbers, the share holding `fangames/`, and Docker;
2. copies the project to `/volume1/docker/steam-fan-src` and makes `/volume1/docker/steam-fan-server` for the server's data;
3. writes `docker/.env` there, which `compose.yaml` reads (user, shelf, data folder);
4. builds the image: **on the PC** if Docker runs on it (a few minutes, then the image is sent over),
   otherwise **on the NAS** (15 to 30 minutes the first time). `--build-on-nas` forces the NAS;
5. starts the container, shows its log and a **pairing code**.

Run it again to update the server. **Or, faster:** GitHub Actions builds the image on every push
(`ghcr.io/za0068/steam-fan-server`), so on the NAS only this is needed:

```sh
sudo sh /volume1/docker/steam-fan-src/docker/nas-up.sh pull
```

### Updating it from the app

Once the server runs a version that can update itself (from Dec 2026 on), **Settings >
Steam-Fan-Server > Update server** (or `steam-fan server update`) updates it in seconds, with
no SSH and no image build. The PC sends its own server program (`~/.local/bin/steam-fan-server`,
a static build that `./install.sh` makes with zig, or `scripts/build-server.sh`). The server then:

- waits until no PC is copying files and no download or scan is running, or says why it can't yet;
- checks that the program runs here and says what it is (`steam-fan-server build-info`);
- keeps it in `<data>/bin/` and starts it in place of its own (same container, same address);
- goes back to the old one by itself if the new one doesn't stay up for 30 seconds.

A newer image (from `deploy-nas.sh` or `nas-up.sh pull`) wins over an older program sent earlier.
Settings shows whether the server runs the same code as the PC, older or newer.

Before the first run:

- DSM > Control Panel > Terminal & SNMP: **Enable SSH service**.
- Your DSM user is in the **administrators** group (sudo needs it).
- **Container Manager** is installed (Package Center). It makes the `docker` shared folder.
- Your user can read and write the games share (it's the same user the container runs as).

Then check from the PC: `curl http://zainnas-1.snowy-rigel.ts.net:8484/api/health`.

**By hand instead:** copy the project to the NAS, put `SF_UID`, `SF_GID`, `SF_SHELF_HOST` and
`SF_DATA_HOST` into `docker/.env` (see `compose.yaml`), then Container Manager > Project > Create on
the `docker` folder, or `sudo docker compose up -d --build` in it.

## Pair a PC

Every request needs a token; each PC gets its own.

```sh
sudo docker exec steam-fan-server steam-fan-server pair      # prints a 6-digit code, valid 10 minutes
```

In the app: **Settings → Steam-Fan-Server**, type the address (`http://192.168.1.41:8484`) and the code, press **Pair**.
Add the Tailscale address too (**Add without pairing**: the same token works). Addresses are tried in order.
From the command line: `steam-fan server pair http://192.168.1.41:8484 123456`. By hand:

```sh
curl -X POST http://zainnas-1.snowy-rigel.ts.net:8484/api/pair \
     -H 'content-type: application/json' -d '{"code":"123456","device":"zain-pc"}'
```

A code works once and dies after 5 wrong tries. Only a hash of each token is kept
(`data/server/devices.json`). `steam-fan-server devices` lists PCs, `steam-fan-server revoke zain-pc` unpairs one.
When nothing is paired yet, the log shows a code at start (`sudo docker logs steam-fan-server`).

### Guests

A PC paired with the **guest code** can download games and play them, and change them on its own PC, but the shelf is read-only for it, and its saves stay on that PC. The code is in the app under
**Settings → Share with other PCs** (on a PC paired with a 6-digit code), or:

```sh
sudo docker exec steam-fan-server steam-fan-server guest         # shows the code (makes one the first time)
sudo docker exec steam-fan-server steam-fan-server guest new     # another code; PCs that are in stay in
sudo docker exec steam-fan-server steam-fan-server guest off     # nobody new gets in
```

It has 6 letters and digits, at least one letter, and works until it's changed. After 10 wrong tries in 10 minutes no guest code is taken for a while. A guest's token starts with `guest-`; what it may ask is a short list of `GET`s
(`crates/server/src/guests.rs`), and everything else answers 403. Of saves and emulator data it only gets what emulators need to start games: keys, firmware, BIOS. Steam games are left out, unless that's turned on; then they're only listed.
Pairing a guest with a 6-digit code makes it a PC that can do everything.

## Reaching it

| From | Address |
|---|---|
| anywhere (Tailscale) | `http://zainnas-1.snowy-rigel.ts.net:8484`: Tailscale already encrypts it |
| home network (fallback) | `http://192.168.1.41:8484` |
| HTTPS (optional) | `sudo tailscale serve --bg --https=8485 http://127.0.0.1:8484` on the NAS, then `https://zainnas-1.snowy-rigel.ts.net:8485` (needs HTTPS certificates turned on for your tailnet; not 8443, Vaultwarden uses that) |

Nothing is opened on the router. The NAS firewall can limit port 8484 to the home
network and Tailscale (100.64.0.0/10).

## Settings

Environment variables in `compose.yaml`:

| Variable | Default | |
|---|---|---|
| `SF_SHELF` | `/shelf` | the shelf inside the container |
| `SF_DATA` | `/data` | database, picture cache, downloads in progress, paired PCs |
| `SF_PORT` | `8484` | |
| `SF_SCAN_MINUTES` | `15` | read the shelf this often; `0`: only when asked |
| `SF_UPDATE_HOURS` | `12` | check download links this often; `0`: only when asked |
| `SF_AUTO_UPDATE` | `off` | `replace`: download a new file by itself (old copy kept until the new one is in place; saves stay) |
| `STEAMGRIDDB_API_KEY` | | for automatic covers; or in `data/config/steam-fan/secrets.env`. Not needed when a PC has the key in its Settings: that PC finds the missing ones and gives them to the server |
| `SF_TOKEN` | | a fixed token for scripts (optional) |

Emulator settings come from `data/config/steam-fan/config.toml`, the same format as the app's.

## API

All under `/api`, with `Authorization: Bearer <token>` (or `?token=` for picture links).
A game is named by its id, e.g. `id=fan:Sonic The Hedgehog/Sonic Quantum Collision` (URL-encoded).
Long work answers `{"job": n}`; follow it with `GET /api/job?id=n`.

| | | |
|---|---|---|
| `GET` | `/health` | no token: name, version, shelf found, number of games, what it can do (`features`), which code it runs (`stamp`, `built`) |
| `POST` | `/pair` | no token: `{code, device}` → `{token}` |
| `POST` | `/server-update` | body: a `steam-fan-server` program → starts it in place of the running one (409 while a PC copies files or work runs) |
| `GET` | `/library` | one entry per game, with its pictures, link and update state; a game kept in several versions lists them (`versions`, newest first) and is shown as the one Play uses |
| `POST` | `/set-version` | `{id, version}`: the version Play uses, for every PC (`""`: the newest) |
| `POST` | `/set-newest` | `{id, version}`: mark a version as the newest (`""`: worked out from names and dates) |
| `GET` | `/game?id=` | one game: info, screenshots, history, checksums kept |
| `GET` | `/manifest?id=` | its files: path, size, mtime, sha256. `&system=linux`, `windows` or `mac` (every PC asks with its own, for `/file` and `/recomp` too): with that system's program, when the shelf has one beside the game's own, put together with the game's files |
| `GET` | `/file?id=&path=` | one file; `Range` supported |
| `GET` `PUT` `DELETE` | `/art?id=&kind=` | `cover` `hero` `logo` `icon` `wide` (`thumb` to get a small cover); `&shot=<name>` for a screenshot |
| `POST` `DELETE` | `/screenshot?id=&name=` | add (body: the picture) or remove a screenshot |
| `PUT` | `/info?id=` | description, developer, page, download link… |
| `GET` | `/page-images?url=` | pictures on a game's web page (SFGHQ, Game Jolt, GameBanana, itch.io…) |
| `POST` | `/screenshots-from-urls` | `{id, urls}`: the server downloads them onto the shelf → `{added, failed}` |
| `POST` | `/refresh` | `{full}`: read the shelf (job) |
| `POST` | `/artwork` | `{id?, again}`: find artwork (job) |
| `POST` | `/add-url` | `{url, kind, group, name, version?, page?}`: the server downloads and adds a game (job) |
| `POST` | `/import?kind=&group=&name=&version=&filename=` | body: an archive from the PC (job) |
| `POST` | `/redownload` | `{id, version?}`: from its link; replaces it, or adds it as a version (job). A recomp keeps what was built for it, and its saves, settings and mods |
| `POST` | `/redownload-file?id=&version=&filename=` | body: a file downloaded in the browser (job) |
| `POST` | `/check-update` | `{id}` → `{state: current/new/unknown/error, msg}` |
| `POST` | `/check-updates` | check every link (job) |
| `GET` | `/updates` | last check per game |
| `POST` | `/verify` | `{id}`: check the shelf copy against its checksums and patch damaged files from the download link (job) |
| `POST` | `/relocate` | `{id, kind, group, name, version?, whole?}`: move or rename a game; `group` can be a folder inside a folder (`Sonic/Classic`) → its new id |
| `POST` | `/folders/make` | `{kind, path}`: a folder (`Sonic`) or one inside it (`Sonic/Classic`) → its path |
| `POST` | `/folders/rename` | `{kind, path, name}`: its games, saves and pictures go along → its new path |
| `GET` | `/folders/left?kind=&path=` | what a folder still holds that's no game: `{names, files, size}` |
| `POST` | `/folders/delete` | `{kind, path, all}`: only when no game is in it (`kind` `rom`, `path` `Switch`: an emulator's system). Other files in it: refused, or with `all` into the trash with them |
| `GET` | `/trash` | the shelf's trash; `POST` `/trash/remove` `{id, version?}`, `/trash/restore` `{key}`, `/trash/delete` `{key?}` (job) |
| `GET` | `/extras?id=` | an emulator game's updates and DLC on the shelf; `/manifest` and `/file` take their `extra:…` ids too |
| `GET` | `/recomp?id=` | does this game have to be built from a console game, and is it finished on the shelf → `{builds, finished, size}` |
| `POST` | `/recomp?id=` | body: what a PC built for it, laid out as in the game (file by file, as `/import-files`) |
| `GET` | `/programs?id=` | a game's programs, one for each system → `{programs: [{system, own, program, size, files, built, ready}], free}`; `POST` `/programs?id=&system=` with its files as body (as `/import-files`) adds or replaces one; `POST` `/programs/remove` `{id, system}`: into the shelf's trash |
| `GET` | `/mods?id=` | a game's mods, and the folder they go in; `/mods/notes?id=`: only what was added and removed (a PC asks before each Play) |
| `POST` | `/mods?id=&name=&source=` | body: a mod's files, laid out as in the game (file by file, as `/import-files`) |
| `POST` | `/mods/remove` | `{id, key}`: into the shelf's trash |
| `GET` | `/save-history?id=&os=` | the save now and the earlier ones kept (the last 10); `os`: the PC's system (`linux`, `windows`), as an emulator's data is kept for each |
| `POST` | `/save-history/back` | `{id, os, key}`: back to that one; the save there was is kept → which files changed |
| `GET` | `/kept?id=` | a game's extras (files kept with it that it doesn't use) and the room left; `/kept/files?id=&key=`: the files of one, each read with `/file?id=kept:<game id>&path=` |
| `POST` | `/kept?id=&place=` | body: one file or folder (file by file, as `/import-files`); `place`: `Game files`, `Updates`, `DLC`, `Patches` or `Other` |
| `POST` | `/kept/sort`, `/kept/remove` | `{id, key, place}`: sort it under something else; `{id, key}`: into the shelf's trash |
| `GET` | `/jobs`, `/job?id=` | progress, result or error |
| `POST` | `/job/cancel` | `{id}` |
| `GET` | `/devices` | paired PCs, and which are guests |
| `GET` | `/guests` | the guest code (`""`: none), whether guests see Steam games, the PCs that are guests |
| `POST` | `/guests` | `"new-code"`, `"no-code"`, `{"steam": true}` or `{"remove": "<name>"}` → the same as `GET` |

## The app as a client

With a server address in Settings, the app works through the server:

- **Library, details, pictures**: the library comes from `/snapshot`; pictures and screenshots are fetched when shown and kept in the cache.
- **Install / Play**: the app reads the game's manifest and downloads only missing or changed files. Downloads resume and are checked with sha256.
- **Several downloads**: a game's files come six at a time, over connections that stay open. When more games download, the one you started first goes first. The others get one file at a time and hold back while it has a big file on the way; when it's done, the next one goes first. Emulators and updates go before games.
- **Saves**: they go up to the server after playing, and newer ones come down before playing. Before a save is replaced, the server keeps the one there (`save-history/` on the shelf, the last 10 of each game).
- **Add game, Re-download, Check for update, Move, Versions**: these are requests. The server does the work and patches the shelf.
- **Verify**: checks this PC's copy against the server's manifest and downloads the bad files again. It never changes the shelf.
- **Archived Steam games** still use the shelf folder, so mount it for those.
- **No server answering, but the share is mounted** (Settings → Shelf): the app uses the share directly until the server is back.
  The server keeps its files on that same share, so nothing is lost: the server sees the changes at its next scan, and saves are matched by date.
- **No server and no share:** games that are already on the PC still play.
- **Find on my network** (Settings, or `steam-fan server find`) looks for the server on your home network, so you don't need to know its address. Tailscale addresses still have to be typed in.
