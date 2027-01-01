const mockTheme = { now: "", prev: "" };
// localStorage "mock-guest" = "1": this PC is a guest
const mockKeys = {};
// localStorage "mock-steam-here": "none" = Steam isn't installed, "nobody" = nobody signed in
const mockSteam = () => {
  const m = typeof localStorage !== "undefined" ? localStorage.getItem("mock-steam-here") : "";
  return { found: m !== "none", folder: mockOs() === "windows" ? "C:\\Program Files (x86)\\Steam" : "~/.local/share/Steam", name: m ? "" : "Player One", id: m ? "" : "76561190000000000" };
};
const mockStart = Math.floor(Date.now() / 1000);
const mockOff = {}; // a guest took these mods of the shelf's out: { [game]: { [key]: true } }
const mockMine = {}; // what a guest gave back: { [game]: { text: false, screenshots: false } }
const mockGuest = () => typeof localStorage !== "undefined" && localStorage.getItem("mock-guest") === "1";
// localStorage "mock-os" = "windows" or "macos": the settings of such a PC; "mock-new" = "1": no server set yet
const mockOs = () => localStorage.getItem("mock-os") || "linux";
const mockDir = (rel) => (mockOs() === "windows" ? `C:\\Users\\Zed\\Games\\${rel.replace("/", "\\")}` : `~/Games/${rel}`);
// Steam-Fan's own update in the demo: localStorage "mock-update" = ready, by-hand, soon, failed, found, installed
const mockUpdate = { here: "0.5.0", state: "newest", version: "", page: "https://github.com/ZA0068/Steam-Fan/releases/latest", fraction: null, text: "", was: null, asks: false, auto: true };
{
  const m = typeof localStorage !== "undefined" ? localStorage.getItem("mock-update") : null;
  const as = (state, version = "0.6.0", text = "") => Object.assign(mockUpdate, { state, version, text });
  if (m === "installed") as("ready", "");
  else if (m === "was") mockUpdate.was = "0.4.0";
  else if (m === "by-hand") as(m, "0.6.0", "it was installed as a system package");
  else if (m === "failed") as(m, "0.6.0", "the new steam-fan-app doesn't run on this PC: libwebkit2gtk-4.1.so.0 is missing");
  else if (m) as(m);
}
const mockGuests = { code: "KX7M2Q", steam: false, n: 1, pcs: [{ name: "living-room", paired: 1798500000, last_seen: 1798700000 }] };
const storeAsked = new Set(); // Steam games whose store page the demo "read"
// A demo library for working on the design in a plain browser (npm run dev).
const kinds = { fan: "Fan games", nonsteam: "Non-Steam games", recomp: "Recomps", rom: "Emulator games", steam: "Steam archive" };
const mk = (kind, group, name, extra = {}) => ({
  id: `${kind}:${group}/${name}`, name, kind: kind[0].toUpperCase() + kind.slice(1), kind_label: kinds[kind],
  group, system: kind === "rom" ? group : "", platform: kind === "rom" ? "Emulator" : "Windows",
  program: "game.exe", playable: true, on_pc: false, fresh: null, fresh_code: null, size: 0, appid: 0,
  buildid: "", steam_id: null, art: { cover: null, hero: null, logo: null, icon: null }, tags: [], ...extra,
});
const games = [
  mk("fan", "Multiplayer", "Sonic Robo Blast 2", { on_pc: true, tags: ["Favourites", "Multiplayer"], soft: { group: "Sonic The Hedgehog", name: "Sonic Robo Blast 2", place: { group: "Sonic The Hedgehog/Multiplayer", name: "", version_of: "", label: "" } } }),
  mk("fan", "Sonic The Hedgehog", "Sonic 3 A.I.R."),
  mk("fan", "Sonic The Hedgehog", "Sonic Worlds Delta"),
  mk("fan", "Super Mario Bros", "Super Mario 63", { on_pc: true, steam_id: 1, tags: ["Favourites"] }),
  mk("fan", "Kirby", "Kirby's Dream Course DX"),
  mk("fan", "Sonic The Hedgehog", "Sonic World", {
    steam_id: 2, version: "DX 1.2.4", version_folder: "Sonic World DX 1.2.4", version_id: "fan:Sonic The Hedgehog/Sonic World/Sonic World DX 1.2.4", pinned: false, on_pc: true,
    versions: [
      { id: "fan:Sonic The Hedgehog/Sonic World/Sonic World DX 1.2.4", folder: "Sonic World DX 1.2.4", label: "DX 1.2.4", on_pc: true, playable: true, built: 1702425600, old: false, art: { cover: null, hero: null, logo: null, icon: null }, own_art: [], own_info: true },
      { id: "v2", folder: "Sonic World Release 10", label: "Release 10", on_pc: false, playable: true, built: 1596153600, old: false, art: { cover: null, hero: null, logo: null, icon: null }, own_art: [], own_info: false },
      { id: "v3", folder: "Sonic World Release 9", label: "Release 9", on_pc: false, playable: true, built: 1542585600, old: false, art: { cover: null, hero: null, logo: null, icon: null }, own_art: [], own_info: false },
      { id: "v4", folder: "Old", label: "Old", on_pc: false, playable: true, built: 1390000000, old: true, art: { cover: null, hero: null, logo: null, icon: null }, own_art: [], own_info: false },
      { id: "fan:Sonic The Hedgehog/Sonic World Battle", folder: "", label: "Sonic World Battle", on_pc: false, playable: true, built: 0, old: false, soft: true, art: { cover: null, hero: null, logo: null, icon: null }, own_art: [], own_info: false },
    ],
  }),
  mk("fan", "Sonic The Hedgehog/Classic", "Sonic 1 Forever", { group: "Classic" }),
  mk("fan", "Sonic The Hedgehog", "Sonic Mugen"),
  mk("fan", "Sonic The Hedgehog", "Sonic Mugen V2"),
  mk("nonsteam", "Demos", "Rog and Roll"),
  mk("recomp", "Super Mario Bros", "Super Mario 3D World + Bowser's Fury", { on_pc: true, platform: "Linux", program: "Super3D" }),
  mk("recomp", "Super Mario Bros", "Super Mario Maker 2", { platform: "Linux", program: "smm2recomp" }),
  mk("recomp", "Super Mario Bros", "Mario Kart Wii", { on_pc: true, platform: "Linux", program: "MarioKartWii", steam_id: 21, art: { cover: "https://picsum.photos/id/1071/600/900", hero: null, logo: null, icon: null } }),
  mk("recomp", "Super Mario Bros", "Mario Kart Wii Retro Rewind", { platform: "Linux", program: "RetroRewind", steam_id: 22, art: { cover: "https://picsum.photos/id/1072/600/900", hero: null, logo: null, icon: null },
    soft: { group: "Super Mario Bros", name: "Mario Kart Wii Retro Rewind", place: { group: "", name: "", version_of: "recomp:Super Mario Bros/Mario Kart Wii", label: "Retro Rewind" } } }),
  mk("recomp", "Zelda", "Majora's Mask", { on_pc: true, platform: "Linux", program: "Zelda64Recompiled" }),
  mk("rom", "wii", "Super Mario Galaxy [VBKP]"),
  mk("rom", "wii/Mario", "Mario Kart Wii [RMCP]", { system: "wii", group: "wii" }),
  mk("rom", "WIIU", "SUPER MARIO 3D WORLD [ARDP]", { program: "" }),
  mk("rom", "switch", "Captain Toad"),
  // couldn't be unpacked: download only
  mk("rom", "switch", "Kirby's Locked Dream", { program: "", playable: false, packed: true }),
  mk("steam", "Steam", "Portal 2", { fresh: "up to date", fresh_code: "Same", on_pc: true, size: 12e9, appid: 620, steam_id: 620, art: { cover: "https://picsum.photos/id/1015/600/900", thumb: "https://picsum.photos/id/1015/300/450", hero: "https://picsum.photos/id/1015/1920/620", logo: "/logo.svg", icon: null } }),
  mk("steam", "Steam", "Commander: Conquest of the Americas Gold", { fresh: "on shelf", fresh_code: "OnlyShelf", size: 2e9, appid: 254020, steam_id: 254020 }),
];
// folders on the demo shelf, empty ones too
const folders = [
  { kind: "Fan", path: "Kirby" },
  { kind: "Fan", path: "Multiplayer" },
  { kind: "Fan", path: "Sonic The Hedgehog" },
  { kind: "Fan", path: "Sonic The Hedgehog/Classic" },
  { kind: "Fan", path: "Sonic The Hedgehog/Fan remakes" },
  { kind: "Fan", path: "Super Mario Bros" },
  { kind: "NonSteam", path: "Demos" },
  { kind: "Recomp", path: "Super Mario Bros" },
  { kind: "Rom", path: "Switch" }, // no games, but other files
  { kind: "Rom", path: "ps2" }, // nothing at all
  { kind: "Recomp", path: "Zelda" },
  { kind: "Rom", path: "wii" },
  { kind: "Rom", path: "wii/Mario" },
  { kind: "Rom", path: "WIIU" },
];
const relOf = (id) => id.slice(id.indexOf(":") + 1);
// updates and DLC of the demo emulator games
const extrasHere = new Set();
const recompSent = new Set();
// programs for other systems: 3D World has a finished one, Majora's Mask one that isn't set up
const others = {
  "3D World": [{ system: "windows", program: "Super3D.exe", size: 1.1e8, files: 214, built: 1796256000, ready: true }],
  "Majora": [{ system: "windows", program: "Zelda64Recompiled.exe", size: 4.2e7, files: 31, built: 1794873600, ready: false }],
};
const othersOf = (id) => (others[Object.keys(others).find((k) => id.includes(k)) ?? id] ??= []);
function extrasOf(id) {
  const g = games.find((x) => x.id === id);
  if (g?.kind !== "Rom" || !["wiiu", "switch"].includes(g.system.toLowerCase())) return null;
  const row = (what, version, name, extra = {}) => ({ what, id: "0005000e1010ec00", name, path: name, number: 1, version, size: 501e6, mtime: 0, missing: 0, titles: 1, on_shelf: true, here: false, state: "used", ...extra });
  if (g.system === "WIIU") {
    return { emulator: "Cemu", id: "000500001010ec00", on_pc: g.on_pc, place: "/mnt/nas-games/roms/WIIU/GAMES", form: "folder", why: "", rows: [
      row("update", "v64", "SUPER MARIO 3D WORLD (UPDATE DATA) (v64) (EUR) (unpacked)"),
      row("update", "v16", "SUPER MARIO 3D WORLD (UPDATE DATA) (v16)", { state: "older" }),
      row("update", "v208", "The Legend of Zelda Breath of the Wild [0005000E101C9500] (v208)", { state: "broken", missing: 56 }),
      row("dlc", "v80", "SUPER MARIO 3D WORLD (DLC) (640,582 MB)", { size: 640e6 }),
    ] };
  }
  const here = extrasHere.has(id);
  return { emulator: "Ryujinx", id: "01009bf0072d4000", on_pc: true, place: "/mnt/nas-games/roms/Switch/Games/Captain Toad", form: "file", why: "", rows: [
    row("update", "3.0.3", "Captain Toad v3.0.3 Update.nsp", { here }),
    row("update", "v393216", "Captain Toad [01009BF0072D4800][v393216].nsp", { state: "older", here: true }),
    row("dlc", "v0", "Captain Toad DLC 1 [01009BF0072D5001][v0].nsp", { here, size: 1.2e9 }),
    row("dlc", "v0", "Captain Toad DLC 2 [01009BF0072D5002][v0].nsp", { here: true, state: "off", size: 30e6 }),
    row("inside", "1.6.0", "Captain Toad [01009BF0072D4000][v1.6.0+2DLC].xci", { here: true, state: "opens", titles: 3 }),
  ] };
}
/** Move a demo game: its id and group follow, like on the shelf. */
function mockMove(id, kind, group, name) {
  const g = games.find((x) => x.id === id || x.version_id === id);
  if (!g) throw `${id} isn't in the demo library`;
  const pre = { Fan: "fan", NonSteam: "nonsteam", Recomp: "recomp", Rom: "rom" }[kind];
  const old = g.id;
  g.id = `${pre}:${group}/${name}`;
  g.kind = kind;
  g.group = kind === "Rom" ? group.split("/")[0] : group.split("/").at(-1);
  if (kind === "Rom") g.system = group.split("/")[0];
  if (g.version_id) g.version_id = g.version_id.replace(relOf(old), relOf(g.id));
  for (const v of g.versions ?? []) if (v.id.startsWith(old + "/")) v.id = g.id + v.id.slice(old.length);
  if (!folders.some((f) => f.kind === kind && f.path === group)) folders.push({ kind, path: group });
  return g.id;
}
// Jobs as the app runs them: a few at once, the rest wait in line; the window hears of changes.
const AT_ONCE = 3;
const mockJobs = [];
const heard = {};
export function mockListen(event, fn) {
  (heard[event] ??= []).push(fn);
  return () => heard[event].splice(heard[event].indexOf(fn), 1);
}
const tell = (event, payload) => (heard[event] ?? []).forEach((f) => f(payload));
// localStorage "mock-outside" = "1": an upload started in a terminal
const outside = () => globalThis.localStorage?.getItem("mock-outside") !== "1" ? [] : [{ id: 2 ** 50 + 1, title: "Adding Fire Emblem Engage to the shelf", what: "add", game: null, waiting: false, status: "sending the files to the server", done_bytes: 8_300_000_000, total_bytes: 17_600_000_000, speed: 13_800_000, time_left: 674, fraction: 0.47, done: false, error: null, result: null, outside: true }];
const jobList = () => [...outside(), ...mockJobs.map(({ ms, cancelled, ...j }) => ({ ...j }))];
let lastJob = 0;
const ownUp = { version: "1.0.9", seq: 10, date: "2026-12-06 01:51 UTC", undo_to: null, held: false };
function mockJob(title, what, game, ms = 9000) {
  mockJobs.push({ id: ++lastJob, title, what, game, waiting: true, status: "waiting in line", done_bytes: 0, total_bytes: 0, speed: null, time_left: null, fraction: null, done: false, error: null, result: null, ms, cancelled: false });
  pump();
  return lastJob;
}
function pump() {
  let running = mockJobs.filter((j) => !j.done && !j.waiting).length;
  let ahead = 0;
  for (const j of mockJobs.filter((j) => !j.done && j.waiting)) {
    if (running < AT_ONCE && ahead === 0) {
      j.waiting = false;
      running++;
      runJob(j);
    } else {
      j.status = ahead ? `waiting: ${ahead} ahead of it` : "waiting: it's next";
      ahead++;
    }
  }
  tell("jobs", jobList());
}
function runJob(j) {
  const start = Date.now();
  j.total_bytes = 1_800_000_000;
  const t = setInterval(() => {
    const f = Math.min(1, (Date.now() - start) / j.ms);
    if (j.cancelled || f >= 1) {
      clearInterval(t);
      j.done = true;
      if (j.cancelled) j.error = "stopped";
      else j.result = j.what === "add" ? `${j.title.replace(/^Adding /, "").replace(/ to the shelf$/, "")} is on the shelf` : "done";
      if (!j.cancelled) tell("library-changed");
      return pump();
    }
    Object.assign(j, { fraction: f, done_bytes: Math.round(j.total_bytes * f), speed: f < 0.1 ? null : Math.round((j.total_bytes / j.ms) * 1000), time_left: f < 0.1 ? null : Math.ceil(((1 - f) * j.ms) / 1000), status: j.what !== "add" ? "copying" : f < 0.5 ? "unpacking on this PC" : "sending the files to the server" });
    tell("jobs", jobList());
  }, 250);
}
const PLACES = ["Game files", "Updates", "DLC", "Patches", "Other"];
const kepts = {};
const keptItem = (place, name, size, files = 1) => ({ key: `${place}/${name}`, name, size, files, folder: files > 1 });
const keptOf = (id) => (kepts[id] ??= id.includes("Majora")
  ? [keptItem("Game files", "Majora's Mask (Europe).z64", 33_554_432), keptItem("Updates", "Majora's Mask Update v458752.nsp", 456_962_328), keptItem("DLC", "Expansion pass", 1_320_000_000, 3)]
  : []);
// earlier saves: Majora's Mask has some, Sonic Mania none yet, …
const savesOf = {};
const saveDay = (days, h) => Math.floor(Date.now() / 1000) - days * 86400 + h * 3600;
const mockSaves = (id) => (savesOf[id] ??= id.includes("Majora")
  ? { now: { key: "", at: saveDay(0, -2), files: 3, size: 1_204_224, part: "" }, items: [1, 2, 4, 5, 9, 12].map((d) => ({ key: String(100 - d), at: saveDay(d, -3), files: 3, size: 1_204_224 - d * 512, now: false, part: "" })), keep: 10, why: "" }
  : { now: { key: "", at: saveDay(0, -1), files: 1, size: 8192, part: "" }, items: [], keep: 10, why: id.includes("Kirby") ? "Steam-Fan-Server on the NAS is older than the save history: press Update server (Settings › Steam-Fan-Server) first" : "" });
const modStates = {};
function modsOf(id) {
  if (!/^(fan|nonsteam):/.test(id) && !/^v\d/.test(id)) return null;
  const m = (name, extra = {}) => ({ key: `addons/${name}`, name, kind: "", files: 1, size: 3_100_000, empty: false, unusable: false, added: 0, source: "", ...extra });
  return (modStates[id] ??= id.includes("Robo Blast")
    ? { place: { folder: "addons", made: false, kinds: [], loads: ["pk3", "wad", "soc", "lua", "kart", "cfg"] }, why: "", here: "/home/you/Games/Sonic Robo Blast 2/addons",
        mods: [m("CL_ModernSonic-V5.12", { key: "mod:a", added: 1766600000, source: "https://gamebanana.com/mods/1" }), m("CL_Tails.pk3", { empty: true, size: 0 }), m("ML_Hills.zip", { unusable: true }), ...Array.from({ length: 9 }, (_, i) => m(`KL_Level-v${i + 1}.pk3`))] }
    : id.includes("Sonic World")
      ? { place: { folder: "Mods", made: false, kinds: [], loads: [], world: { finds: true, stages: "", slots: 64, theme: "" } }, why: "", here: "", mods: [m("Shadow Android", { key: "mod:Shadow Android", files: 52, added: 1766600000, source: "https://gamebanana.com/mods/2" })] }
    : id.includes("A.I.R.")
      ? { place: { folder: "mods", made: false, kinds: [], loads: [] }, why: "", here: "", mods: Array.from({ length: 300 }, (_, i) => m(`${["neo_sonic", "Hill Top", "spanish.txt", "Metal Madness"][i % 4]} ${i + 1}`, { kind: ["character", "stage", "language", "music"][i % 7 % 4], files: 1 + (i % 40), size: 4000 * (i + 1) })) }
    : id === "v2"
      ? { place: { folder: "Mods", made: false, kinds: ["Characters", "Stages"], loads: [], world: { finds: false, stages: "Mods/Stages", slots: 26, theme: "CustomTheme2" } }, why: "", here: "", mods: Array.from({ length: 6 }, (_, i) => m(`ori${i + 1}`, { key: `Mods/Characters/ori${i + 1}`, kind: "Characters", files: 44 })) }
    : id === "v3"
      ? { place: { folder: "Mods", made: false, kinds: ["Characters", "Voices"], loads: [], world: { finds: false, stages: "Stages", slots: 6, theme: "CustomTheme2" } }, why: "", here: "", mods: [] }
      : { place: { folder: "Mods", made: true, kinds: [], loads: [] }, why: id.includes("Kirby") ? "Steam-Fan-Server on the NAS is older than mods: press Update server (Settings › Steam-Fan-Server) first, then mods can be added and removed here" : "", here: "", mods: [] });
}
const base = (p) => p.split(/[\\/]/).pop();

/** What the window does with games in another one's version list. */
let mockLast = null; // the one played last
function mockLibrary() {
  const all = (mockGuest() ? games.filter((g) => g.kind !== "Steam") : games).map((g) => ({ ...g, version_id: g.version_id ?? g.id, versions: (g.versions ?? []).filter((v) => !v.soft || !games.some((x) => x.id === v.id)) }));
  const as = (g, label, soft) => ({ id: g.id, folder: "", label, on_pc: g.on_pc, playable: g.playable, packed: !!g.packed, built: 0, old: false, program: g.program, soft, art: g.art, own_art: [], own_info: false });
  const listed = all.filter((g) => g.soft?.place?.version_of && all.some((h) => h.id === g.soft.place.version_of));
  for (const g of listed) {
    const h = all.find((x) => x.id === g.soft.place.version_of);
    if (!h.versions.length) h.versions.push(as(h, h.name, false));
    h.versions.push(as(g, g.soft.place.label || g.name, true));
    if (mockLast === g.id) h.tile = { id: g.id, label: g.soft.place.label || g.name, on_pc: g.on_pc, art: g.art };
  }
  return { games: all.filter((g) => !listed.includes(g)), listed };
}

export function mock(cmd, args = {}) {
  switch (cmd) {
    case "jobs": return jobList();
    case "job_cancel": {
      const j = mockJobs.find((x) => x.id === args.id && !x.done);
      if (j?.waiting) Object.assign(j, { done: true, waiting: false, error: "stopped before it started" });
      else if (j) j.cancelled = true;
      return pump();
    }
    case "import_inspect": {
      const n = base(args.path);
      const archive = /\.(zip|7z|rar)$/i.test(n);
      return { source: args.path, is_archive: archive, name: n.replace(/\.(zip|7z|rar)$/i, ""), kind: "Fan", system: "", found: n.includes("Docs") ? [] : ["Game.exe"], files: 140 + n.length, size: 1_000_000_000 + n.length * 37_000_000, inner: "", packed: n.includes("Locked") ? "the archive needs a password" : "", locked: n.includes("Locked"), clutter: archive ? ["visit us.url", "Thumbs.db"] : [], clutter_size: archive ? 2048 : 0, belongs: n.includes("Sonic") ? { group: "Sonic", sure: true, likely: ["Sonic", "Mario"] } : { group: "", sure: false, likely: ["Mario", "Sonic"] } };
    }
    case "import_place": return mockJob(`Adding ${[args.name, args.version].filter(Boolean).join(" ")} to the shelf`, "add", [`${args.kind === "NonSteam" ? "nonsteam" : args.kind.toLowerCase()}:${args.group}`, args.name, args.version].filter(Boolean).join("/"));
    case "add_version": return mockJob(`Adding ${games.find((g) => g.id === args.id)?.name ?? ""} ${args.version}`, "add", `${args.id}/${args.version}`);
    case "install": return mockJob(`Copying ${games.find((g) => g.id === args.id || g.versions?.some((v) => v.id === args.id))?.name ?? args.id} to this PC`, "copy", args.id, 6000);
    case "verify": return mockJob(`Verifying ${args.id}`, "verify", args.id, 5000);
    // the first demo game updates itself (like BEYOND JUMP ULTIMATE STARS)
    case "own_updater": return args.id === games[0].id ? { ...ownUp } : null;
    case "own_update_check":
      return ownUp.seq < 18
        ? { version: ownUp.version, seq: ownUp.seq, latest: "1.0.16", latest_seq: 18, date: "2026-12-17 15:08 UTC", notes: "TUTORIAL: STARDUST BASICS with picture cards\nOnline: FOR FUN TEAM BATTLE (2v2 to 4v4), titles and badges\nFixed: online matches using the host's life settings", files: 287, bytes: 101_000_000, removed: 0, kept: 0, quick: false }
        : { version: ownUp.version, seq: ownUp.seq, latest: ownUp.version, latest_seq: ownUp.seq, date: ownUp.date, notes: "", files: 0, bytes: 0, removed: 0, kept: 0, quick: false };
    case "own_update": {
      setTimeout(() => Object.assign(ownUp, { version: "1.0.16", seq: 18, date: "2026-12-17 15:08 UTC", undo_to: "1.0.9", held: false }), 4000);
      return mockJob(`Updating ${games[0].name}`, "update", args.id, 4000);
    }
    case "own_update_undo": {
      setTimeout(() => Object.assign(ownUp, { version: "1.0.9", seq: 10, date: "2026-12-06 01:51 UTC", undo_to: null, held: true }), 1500);
      return mockJob(`Undoing the update of ${games[0].name}`, "update", args.id, 1500);
    }
    // mods: SRB2 has its own folder, Sonic World sorts them, the rest get one made
    case "mods_list": {
      // a guest: the shelf's (one of them taken out here), and its own
      const st = modsOf(args.id);
      if (!mockGuest() || !st) return st;
      const g = games.find((x) => x.id === args.id);
      if (g && !g.on_pc && !g.versions?.some((v) => v.on_pc)) return { ...st, why: "download the game first: mods you add go into this PC's copy of it" };
      const off = mockOff[args.id] ?? {};
      return { ...st, mods: st.mods.map((m) => (off[m.key] ? { ...m, key: `off:${m.name}`, off: true } : { ...m, mine: m.key.startsWith("mod:") && m.added > mockStart })) };
    }
    case "mod_back": {
      const name = args.key.slice(4);
      delete (mockOff[args.id] ?? {})[`mod:${name}`];
      return `${name} is in the game again`;
    }
    case "mine_reset": (mockMine[args.id] ??= {})[args.what] = false; return null;
    case "extras_look": return extrasOf(args.id);
    case "recomp_look": {
      const g = games.find((x) => x.id === args.id);
      if (g?.kind !== "Recomp") return null;
      const sent = recompSent.has(args.id);
      const it = { on_pc: g.on_pc, finished: g.on_pc && g.program === "Super3D", shelf: { builds: true, finished: sent || !g.on_pc, size: sent || !g.on_pc ? 3.4e9 : 0 }, files: 0, size: 0, why: "" };
      return it.finished && !sent ? { ...it, files: 14102, size: 3.44e9 } : it;
    }
    case "recomp_send":
      setTimeout(() => recompSent.add(args.id), 3500);
      return mockJob(`Putting the finished ${games.find((x) => x.id === args.id)?.name} on the shelf`, "recomp", args.id, 4000);
    case "programs_look": {
      const g = games.find((x) => x.id === args.id);
      if (!g || g.kind === "Rom" || g.kind === "Steam") return null;
      const own = { system: g.platform.toLowerCase(), own: true, program: g.program, size: 0, files: 0, built: 1796256000, ready: true };
      return { programs: [own, ...othersOf(args.id).map((p) => ({ ...p, own: false }))], here: { macos: "mac" }[mockOs()] ?? mockOs(), free: 2.1e12, why: "" };
    }
    case "programs_add":
      setTimeout(() => othersOf(args.id).push({ system: "mac", program: "Game-macOS.dmg", size: 3.8e7, files: 1, built: 1798675200, ready: true }), 2500);
      return mockJob(`Adding a program of ${games.find((x) => x.id === args.id)?.name}`, "programs", args.id, 2600);
    case "programs_remove": {
      const all = othersOf(args.id);
      all.splice(all.findIndex((p) => p.system === args.system), 1);
      return `${games.find((x) => x.id === args.id)?.name}'s ${args.system} program is in the shelf's trash for 30 days (Settings > Trash puts it back)`;
    }
    case "extras_get": {
      const g = games.find((x) => x.id === args.id);
      setTimeout(() => extrasHere.add(args.id), 3500);
      return mockJob(`Getting the updates and DLC of ${g?.name ?? args.id}`, "extras", args.id, 4000);
    }
    case "save_list":
      return games.find((g) => g.id === args.id)?.kind === "Steam" ? null : structuredClone(mockSaves(args.id));
    case "save_back": {
      const s = mockSaves(args.id), i = s.items.find((x) => x.key === args.key), name = games.find((g) => g.id === args.id)?.name ?? args.id;
      setTimeout(() => {
        if (!s.items.some((x) => x.now)) s.items.unshift({ ...s.now, key: String(Date.now()) });
        s.items.forEach((x) => (x.now = x === i));
        s.now = { ...i, key: "" };
      }, 1200);
      return mockJob(`Going back to an earlier save of ${name}`, "saves", args.id, 1300);
    }
    // extras: Majora's Mask has some, the rest none yet
    case "kept_list": {
      if (games.find((g) => g.id === args.id)?.kind === "Steam") return null;
      return { items: [...keptOf(args.id)].sort((a, b) => PLACES.indexOf(a.key.split("/")[0]) - PLACES.indexOf(b.key.split("/")[0])), free: 2.1e12, at: "", why: args.id.includes("Kirby") ? "Steam-Fan-Server on the NAS is older than extras: press Update server (Settings › Steam-Fan-Server) first" : "" };
    }
    case "kept_add": {
      const n = base(args.source), place = args.place || (/upd/i.test(n) ? "Updates" : /dlc/i.test(n) ? "DLC" : "Other");
      setTimeout(() => keptOf(args.id).push(keptItem(place, n, 456_962_328)), 2500);
      return mockJob(`Keeping ${n} with ${games.find((g) => g.id === args.id)?.name ?? args.id}`, "kept", args.id, 2600);
    }
    case "kept_get": return mockJob(`Downloading ${base(args.key)}`, "kept", args.id, 2500);
    case "kept_sort": {
      const i = keptOf(args.id).find((x) => x.key === args.key);
      i.key = `${args.place}/${i.name}`;
      return `${i.name} is under ${args.place} now`;
    }
    case "kept_remove":
      kepts[args.id] = keptOf(args.id).filter((x) => x.key !== args.key);
      return `${base(args.key)} is in the shelf's trash for 30 days (Settings > Trash puts it back)`;
    case "mod_add": {
      const st = modsOf(args.id), n = args.name || base(args.source).replace(/\.(zip|7z|rar|pk3)$/i, "");
      const unsure = st.place.kinds.length && !args.kind && !st.place.world;
      const job = mockJob(`Adding ${base(args.source)}${/^v\d/.test(args.id) ? ` to Sonic World ${args.id === "v2" ? "Release 10" : "Release 9"}` : ""}`, "mod", args.id, 2500);
      const j = mockJobs.find((x) => x.id === job);
      if (unsure) setTimeout(() => { j.error = `where does ${base(args.source)} go? Pick one of the game's folders for mods (${st.place.kinds.join(", ")}), then add it again`; j.done = true; }, 1200);
      else setTimeout(() => st.mods.push({ key: `mod:${n}`, name: n, kind: args.kind === "." ? "" : args.kind, files: 1, size: 2_400_000, empty: false, unusable: false, added: Math.floor(Date.now() / 1000), source: args.source }), 2300);
      return job;
    }
    case "mod_remove": {
      const st = modsOf(args.id);
      const theirs = mockGuest() && args.key.startsWith("mod:") && !(st.mods.find((m) => m.key === args.key)?.added > mockStart);
      setTimeout(() => (theirs ? ((mockOff[args.id] ??= {})[args.key] = true) : (st.mods = st.mods.filter((m) => m.key !== args.key))), 900);
      return mockJob(`Removing ${args.name}`, "mod", args.id, 1000);
    }
    case "play":
      mockLast = args.id;
      setTimeout(() => tell("library-changed"), 50);
      return args.direct || !mockSteam().id || !!(games.find((g) => g.id === args.id) ?? games.find((g) => g.versions?.some((v) => v.id === args.id && !v.soft)))?.steam_id;
    case "play_adding": {
      const g = games.find((x) => x.id === args.id);
      if (g?.name === "Rog and Roll") throw "New Super Mario Bros U Deluxe is running, and would be closed with Steam: save and close it first, then press Play again";
      setTimeout(() => { g.steam_id = 99; tell("library-changed"); }, 3000);
      return mockJob(`Adding ${g?.name} to Steam`, "steam", args.id, 5000);
    }
    case "library": return { ...mockLibrary(), guest: mockGuest(), os: mockOs(), folders: [...folders], shelf: "/mnt/nas-games", unknown_systems: ["Nintendo 64"], has_sgdb_key: false, configured: true };
    case "relocate": case "relocate_title": return mockMove(args.id, args.kind, args.group, args.name);
    case "rename": {
      const g = games.find((x) => x.id === args.id);
      if (!g) throw "not in the demo library";
      for (const [vid, n] of args.versions) {
        const v = g.versions?.find((x) => x.id === vid);
        if (v) Object.assign(v, { folder: n, label: n });
      }
      const rel = relOf(g.id);
      const id = rel.split("/").pop() === args.folder ? g.id : mockMove(g.id, g.kind, rel.slice(0, rel.lastIndexOf("/")), args.folder);
      g.name = args.title || args.folder;
      return id;
    }
    case "make_versions": {
      const h = games.find((x) => x.id === args.host), guest = games.find((x) => x.id === args.guest);
      if (!h || !guest) throw "not in the demo library";
      const v = (g, label) => ({ id: `${h.id}/${label}`, folder: label, label, on_pc: g.on_pc, playable: true, built: 0, old: false, art: g.art, own_art: [], own_info: false });
      const real = (g) => (g.versions ?? []).filter((x) => !x.soft && x.folder);
      const mine = real(h).length ? real(h) : [v(h, args.hostLabel)];
      const theirs = real(guest).length ? real(guest).map((x) => v(guest, x.folder)) : [v(guest, args.guestLabel)];
      Object.assign(h, { name: args.name || h.name, versions: [...mine, ...theirs], version: mine[0].label, version_folder: mine[0].folder, version_id: mine[0].id });
      games.splice(games.indexOf(guest), 1);
      return h.id;
    }
    case "folder_make": {
      if (folders.some((f) => f.kind === args.kind && f.path === args.path)) throw `${args.path.replaceAll("/", " › ")} is already there`;
      folders.push({ kind: args.kind, path: args.path });
      return args.path;
    }
    case "folder_rename": {
      const to = args.path.includes("/") ? `${args.path.slice(0, args.path.lastIndexOf("/"))}/${args.name}` : args.name;
      const swap = (p) => (p === args.path || p.startsWith(args.path + "/") ? to + p.slice(args.path.length) : p);
      for (const f of folders) if (f.kind === args.kind) f.path = swap(f.path);
      for (const g of games) if (g.kind === args.kind) {
        const rel = relOf(g.id), cut = rel.lastIndexOf("/"), was = rel.slice(0, cut), now = swap(was);
        if (now !== was) mockMove(g.id, g.kind, now, rel.slice(cut + 1));
      }
      return to;
    }
    case "folder_left":
      return args.path === "Switch" ? { names: ["ryujinx-1.1.335-win_x64", "Tools"], files: 6174, size: 17_800_000_000 } : { names: [], files: 0, size: 0 };
    case "folder_delete": {
      if (args.path === "Switch" && !args.all) throw "Switch isn't empty: it holds Tools/a.zip, which isn't a game. Look at it in your file manager first";
      const n = games.filter((g) => g.kind === args.kind && (relOf(g.id).startsWith(args.path + "/"))).length;
      if (n) throw `${args.path.replaceAll("/", " › ")} isn't empty: it holds ${n} game${n === 1 ? "" : "s"}. Move them out first (drag them onto another folder)`;
      for (let i = folders.length - 1; i >= 0; i--) if (folders[i].kind === args.kind && (folders[i].path === args.path || folders[i].path.startsWith(args.path + "/"))) folders.splice(i, 1);
      return args.path;
    }
    case "status": case "shelf_check": {
      // localStorage "mock-online" = "1": the demo shelf is reachable (to try moving and folders); "mock-steam" = "1": Steam runs
      const on = typeof localStorage !== "undefined" && localStorage.getItem("mock-online") === "1";
      return on ? { shelf_online: true, steam_running: localStorage.getItem("mock-steam") === "1", via: "the demo shelf", pending: 0 }
        : { shelf_online: false, steam_running: false, via: "nothing: the server isn't answering and the shelf folder isn't mounted", pending: 2 };
    }
    case "store_look": {
      // Portal 2's page is read at once; the other one has none
      return new Promise((r) => setTimeout(() => (storeAsked.add(args.id), r(true)), 900));
    }
    case "details": {
      if (args.id.startsWith("steam:")) {
        const none = { description: "", developer: "", released: "", links: [], page: "", download: "" };
        const st = storeAsked.has(args.id) && args.id === "steam:Steam/Portal 2"
          ? { ...none, description: "The highly anticipated sequel to 2007's Game of the Year, with a cast of new characters and much larger test chambers.", developer: "Valve", released: "18 Apr, 2011", page: "https://store.steampowered.com/app/620/" } : none;
        return { own: null, inherited: st, info: st, store_due: !storeAsked.has(args.id), screenshots: [], shots_from: null, series: null, series_shots: 0, game_art: null, game_art_set: [], shelf_path: "/mnt/nas-games/steam/620", local_path: "", saves_path: "/mnt/nas-games/saves/…", rom_command: null, history: [], art_on_shelf: ["hero"] };
      }
      // the sample's newest (DX 1.2.4) has text of its own; the others borrow it; the game has old text
      const own = args.version === "fan:Sonic The Hedgehog/Sonic World/Sonic World DX 1.2.4";
      // "Old" shows nothing: the game's text and screenshots from before versions are offered
      if (args.version === "v4") {
        const none = { description: "", developer: "", released: "", links: [], page: "", download: "" };
        return { own: none, inherited: none, info: none, screenshots: [], shots_from: null, series: { ...none, description: "Text from before it was kept in versions" }, series_shots: 3, game_art: { cover: null, thumb: null, hero: null, logo: "/logo.svg", icon: null }, game_art_set: ["logo"], shelf_path: "/mnt/nas-games/…", local_path: "~/Games/NonSteam/…", saves_path: "/mnt/nas-games/saves/…", rom_command: null, history: [], art_on_shelf: [] };
      }
      const text = { description: "The newest release's text", developer: "Fans", released: "2023", links: [], page: "", download: "" };
      const empty = { description: "", developer: "", released: "", links: [], page: "", download: "" };
      return {
        own: args.version ? (own ? text : empty) : null,
        inherited: args.version ? (own ? empty : text) : null,
        info: args.version ? text : empty,
        screenshots: args.version ? [["001-1.png", "/logo.svg"], ...[1015, 1016, 1018, 1019, 1021].map((n, i) => [`00${i + 2}-1.jpg`, `https://picsum.photos/id/${n}/960/540`])] : [],
        shots_from: args.version && !own ? "DX 1.2.4" : null,
        series: args.version ? { ...empty, description: "Text from before it was kept in versions" } : null,
        series_shots: args.version ? 3 : 0,
        game_art: args.version ? { cover: null, thumb: null, hero: null, logo: "/logo.svg", icon: null } : null,
        game_art_set: args.version ? ["logo"] : [],
        mine: mockGuest() ? { text: true, hidden: 2, ...(mockMine[args.id]?.text === false && { text: false }), ...(mockMine[args.id]?.screenshots === false && { hidden: 0 }) } : null,
        shelf_path: "/mnt/nas-games/…", local_path: "~/Games/NonSteam/…", saves_path: "/mnt/nas-games/saves/…", rom_command: null, history: [["2026-11-26 07:00", "on this PC"]], art_on_shelf: [],
      };
    }
    case "groups": return { fan: ["Kirby", "Sonic The Hedgehog", "Super Mario Bros"], nonsteam: ["Demos"], rom: ["wii", "WIIU", "Switch"] };
    case "settings": return { os: mockOs(), own_shelf: mockDir("Shelf"), config: { shelf: mockOs() === "linux" ? "/mnt/nas-games" : mockDir("Shelf"), fan_local: mockDir("NonSteam"), nonsteam_local: mockDir("NonSteam/Non-Steam Games"), recomp_local: mockDir("Recomps"), rom_local: mockDir("Emulation"), steam_root: mockOs() === "windows" ? "C:\\Program Files (x86)\\Steam" : "~/.local/share/Steam", proton: "", steam_api_key: "", steam_id: "", emulators: [{ system: "wiiu", uses: "cemu", games_dir: "", extensions: ["rpx", "wua"], command: [], save_dirs: [], skip: [] }, { system: "switch", uses: "ryujinx", games_dir: "Games", extensions: ["nsp", "xci"], command: [], save_dirs: [], skip: [] }], servers: localStorage.getItem("mock-new") === "1" ? [] : ["http://192.168.1.41:8484"], wine: [], windows_env: [], gamescope: false, auto_update: mockUpdate.auto }, config_path: "~/.config/steam-fan/config.toml", secrets_path: "~/.config/steam-fan/secrets.env", keys: Object.fromEntries(["STEAMGRIDDB_API_KEY", "STEAM_API_KEY", "STEAM_ID"].map((k) => [k, mockKeys[k] ? { masked: "••••", source: "secrets.env" } : { masked: "", source: "not set" }])), paired: true, guest: mockGuest(), steam: mockSteam() };
    case "secret_set": mockKeys[args.name] = args.value; return;
    case "steam_key_check": if (mockKeys.STEAM_API_KEY === "wrong") throw "Steam doesn't accept this key"; return 42;
    case "server_pair": return [args.url];
    case "app_update": return { ...mockUpdate };
    case "app_update_look": {
      if (mockUpdate.state === "found" && args.get) {
        for (let i = 0; i <= 10; i++) setTimeout(() => (Object.assign(mockUpdate, i < 10 ? { state: "loading", fraction: i / 10 } : { state: "ready", fraction: null }), tell("app-update", { ...mockUpdate })), i * 200);
      }
      return { ...mockUpdate };
    }
    case "app_update_restart": throw "Steam-Fan is still working (Adding Sonic Battle HD V3): the update goes in after that";
    case "app_update_auto": mockUpdate.auto = args.on; return tell("app-update", { ...mockUpdate });
    case "guests": return mockGuests;
    case "guests_change": {
      const c = args.change;
      if (c === "new-code") mockGuests.code = ["KX7M2Q", "W3RHTE", "B9FJ4N"][mockGuests.n++ % 3];
      else if (c === "no-code") mockGuests.code = "";
      else if (c.steam !== undefined) mockGuests.steam = c.steam;
      else if (c.remove) mockGuests.pcs = mockGuests.pcs.filter((p) => p.name !== c.remove);
      return { ...mockGuests };
    }
    case "theme_load": return { json: mockTheme.now, forced_default: false, path: "~/.config/steam-fan/theme.json", previous: mockTheme.prev };
    case "emulators_info": return {
      os: "linux", server: true,
      on_shelf: [{ id: "cemu", os: "linux", version: "2.6", size: 52000000 }, { id: "ryujinx", os: "linux", version: "canary 1.4.14", size: 34000000, ...(mockGuest() && mockMine.emulator !== false && { mine: true, shelfs: "1.3.3" }) }, { id: "dolphin", os: "linux", version: "2609b", size: 100000000 }, { id: "azahar", os: "linux", version: "by hand", size: 135600639 }, { id: "pcsx2", os: "linux", version: "2.9.248", size: 59000000 }, { id: "rpcs3", os: "linux", version: "0.0.18-12817", size: 61236428 }],
      catalog: [
        { id: "dolphin", name: "Dolphin", systems: ["wii", "gc"], extensions: ["iso", "wbfs", "rvz"], page: "https://dolphin-emu.org/download/", builds: ["linux", "windows"], github: ["linux"], preview: [], installed: ["dolphin-emu"], installed_here: false, args: ["-b", "-e", "{rom}"] },
        { id: "cemu", name: "Cemu", systems: ["wiiu"], extensions: ["rpx", "wua"], page: "https://cemu.info/", builds: ["linux", "windows"], github: ["linux", "windows"], preview: [], installed: ["cemu"], installed_here: false, args: ["-f", "-g", "{rom}"] },
        { id: "ryujinx", name: "Ryujinx", systems: ["switch"], extensions: ["nsp", "xci"], page: "https://ryujinx.app/", builds: ["linux", "windows"], github: ["linux", "windows"], preview: [["linux", "canary"], ["windows", "canary"]], installed: ["ryujinx"], installed_here: false, args: ["--fullscreen", "{rom}"] },
        { id: "pcsx2", name: "PCSX2", systems: ["ps2"], extensions: ["iso", "chd"], page: "https://pcsx2.net/downloads", builds: ["linux", "windows"], github: ["linux", "windows"], preview: [], installed: ["pcsx2-qt"], installed_here: false, args: ["-fullscreen", "-batch", "--", "{rom}"] },
        { id: "rpcs3", name: "RPCS3", systems: ["ps3"], extensions: ["iso"], page: "https://rpcs3.net/download", builds: ["linux", "windows"], github: ["linux", "windows"], preview: [], installed: ["rpcs3"], installed_here: false, args: ["--no-gui", "{rom}"] },
      ] };
    case "emulator_use_shelfs": mockMine.emulator = false; return "Ryujinx comes from the shelf again, the next time you play";
    case "emulator_get": case "emulator_add": return 7;
    case "emulator_system": return [
      { emulator: "ryujinx", kind: "keys", label: "Keys", needed: true, addable: true, hint: "prod.keys and title.keys from your Switch: the .keys file, or a zip or folder with them", files: ["prod.keys", "title.keys"], count: 2 },
      { emulator: "ryujinx", kind: "firmware", label: "Firmware", needed: true, addable: true, hint: "the firmware from your Switch: its zip, or the folder of .nca files. Not newer than the keys", files: [], count: 0 },
      { emulator: "pcsx2", kind: "bios", label: "BIOS", needed: true, addable: true, hint: "the BIOS from your PS2: a .bin file of 4 MB, or a zip with it", files: [], count: 0 },
      { emulator: "duckstation", kind: "bios", label: "BIOS", needed: true, addable: true, hint: "the BIOS from your PS1: a .bin file of 512 KB, or a zip with it", files: [], count: 0 },
      { emulator: "rpcs3", kind: "firmware", label: "Firmware", needed: true, addable: true, hint: "Sony's free PS3UPDAT.PUP, from the PS3 system update page on playstation.com. RPCS3 installs it on this PC, and every Linux PC gets it", files: [], count: 0 },
      { emulator: "cemu", kind: "keys", label: "keys.txt", needed: false, addable: true, hint: "only for .wud/.wux dumps; unpacked games (code, content, meta) don't need it", files: [], count: 0 },
      { emulator: "azahar", kind: "keys", label: "aes_keys.txt", needed: false, addable: true, hint: "only for encrypted games; decrypted ones don't need it", files: [], count: 0 },
    ];
    case "emulator_system_add": return 7;
    case "trash_remove": case "trash_restore": case "trash_delete": return 8;
    case "trash_list": {
      const now = Math.floor(Date.now() / 1000), day = 86400;
      return [
        { key: `${now - 2 * day}-Sonic Boll (V 0.5)`, id: "fan:Sonic/Sonic Boll/V 0.5", name: "Sonic Boll (V 0.5)", kind: "Fan", version: "V 0.5", versions: 0, removed: now - 2 * day, until: now + 28 * day, size: 412_000_000, from: "fangames/Sonic/Sonic Boll/V 0.5" },
        { key: `${now - 26 * day}-Old Demo`, id: "fan:Others/Old Demo", name: "Old Demo", kind: "Fan", version: "", versions: 3, removed: now - 26 * day, until: now + 4 * day, size: 2_300_000_000, from: "fangames/Others/Old Demo" },
      ];
    }
    case "emulator_newest": return new Promise((r) => setTimeout(() => r([
      { id: "cemu", os: "linux", have: "2.6", newest: "2.6", newer: false, error: "" },
      { id: "ryujinx", os: "linux", have: "canary 1.4.14", newest: "canary 1.4.17", newer: true, error: "" },
      { id: "dolphin", os: "linux", have: "2609b", newest: "2609b", newer: false, error: "" },
      { id: "rpcs3", os: "linux", have: "0.0.18-12817", newest: "0.0.44-20783", newer: true, error: "" },
      { id: "azahar", os: "linux", have: "2127.1.1", newest: "2127.1.1", newer: false, error: "" },
      { id: "pcsx2", os: "linux", have: "2.9.248", newest: "", newer: null, limited: true, retry_at: Math.floor(Date.now() / 1000) + 300, error: "GitHub's limit of 60 lookups an hour from this internet connection is used up: it lets Steam-Fan ask again in 5 minutes" },
    ]), args.again ? 900 : 100));
    case "place_set": {
      const g = games.find((x) => x.id === args.id), p = args.place;
      if (g) g.soft = p ? { group: g.group, name: g.name, place: { ...p } } : null;
      return null;
    }
    case "place_make_real": return "fan:x";
    case "skins_list": return [{ id: "My Neon", name: "My Neon", author: "you", description: "An exported look" }];
    case "skin_load": return { json: JSON.stringify({ name: "My Neon", theme: { colors: { bg: "#0b0013", panel: "#1a0630", text: "#ffe9ff", accent: "#ff2bd6" }, radius: 2 }, layout: "grid", icon_set: "line" }), css: ".card .title { text-transform: uppercase; letter-spacing: 1px }", base: "art://localhost/skin/My%20Neon" };
    case "skin_install": return "My Neon";
    case "skin_export": return args.name;
    case "skins_folder": return "~/.config/steam-fan/skins";
    case "skin_remove": return null;
    case "theme_save": mockTheme.prev = mockTheme.now; mockTheme.now = args.json; return null;
    case "server_reachable": return true;
    case "server_discover": return ["http://192.168.1.41:8484"];
    case "art_here": return {
      shots: [{ url: "https://picsum.photos/id/1015/1280/720", label: "Final Build" }, { url: "https://picsum.photos/id/1016/1280/720", label: "Final Build" }, { url: "https://picsum.photos/id/1018/1280/720", label: "Demo" }],
      pictures: [{ url: "https://picsum.photos/id/1020/600/900", label: "Cover · Demo" }, { url: "/logo.svg", label: "Logo · Sonic GT" }],
      pages: [["https://sonicfangameshq.com/forums/showcase/sonic-gt.1234/", [{ url: "https://picsum.photos/id/1024/1600/900", show: "https://picsum.photos/id/1024/480/270" }, { url: "https://picsum.photos/id/1025/900/900", show: "https://picsum.photos/id/1025/270/270" }]]],
    };
    case "art_set_url": case "art_set_file": return new Promise((r) => setTimeout(() => r(null), 600));
    case "server_builds": return { state: "older", command: "", server: { version: "0.3.0", stamp: "1a2b3c4d5e6f7a8b", built: 1765900000, features: ["own-shots", "self-update"] }, here: { version: "0.3.0", stamp: "9f8e7d6c5b4a3f2e", built: 1766250000, arch: "x86_64", libc: "musl", features: [] } };
    case "server_update": return new Promise((r) => setTimeout(() => r({ version: "0.3.0", stamp: "9f8e7d6c5b4a3f2e", built: 1766250000, features: ["own-shots", "self-update"] }), 1500));
    default: return null;
  }
}
