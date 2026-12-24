const mockTheme = { now: "", prev: "" };
// A demo library for working on the design in a plain browser (npm run dev).
const kinds = { fan: "Fan games", nonsteam: "Non-Steam games", rom: "Emulator games", steam: "Steam archive" };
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
  mk("nonsteam", "Demos", "Rog and Roll"),
  mk("rom", "wii", "Super Mario Galaxy [VBKP]"),
  mk("rom", "WIIU", "SUPER MARIO 3D WORLD [ARDP]", { program: "" }),
  mk("steam", "Steam", "Portal 2", { fresh: "up to date", fresh_code: "Same", on_pc: true, size: 12e9, appid: 620 }),
];
export function mock(cmd, args = {}) {
  switch (cmd) {
    case "library": return { games, shelf: "/mnt/nas-games", unknown_systems: ["Nintendo 64"], has_sgdb_key: false, configured: true };
    case "status": case "shelf_check": return { shelf_online: false, steam_running: false, via: "nothing: the server isn't answering and the shelf folder isn't mounted", pending: 2 };
    case "details": {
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
        shelf_path: "/mnt/nas-games/…", local_path: "~/Games/NonSteam/…", saves_path: "/mnt/nas-games/saves/…", rom_command: null, history: [["2026-11-26 07:00", "on this PC"]], art_on_shelf: [],
      };
    }
    case "jobs": return [];
    case "groups": return { fan: ["Kirby", "Sonic The Hedgehog", "Super Mario Bros"], nonsteam: ["Demos"], rom: ["wii", "WIIU", "Switch"] };
    case "settings": return { config: { shelf: "/mnt/nas-games", fan_local: "~/Games/NonSteam", nonsteam_local: "~/Games/NonSteam/Non-Steam Games", rom_local: "~/Games/Emulation", steam_root: "~/.local/share/Steam", proton: "", steam_api_key: "", steam_id: "", emulators: [{ system: "wiiu", uses: "cemu", games_dir: "", extensions: ["rpx", "wua"], command: [], save_dirs: [], skip: [] }, { system: "switch", uses: "ryujinx", games_dir: "Games", extensions: ["nsp", "xci"], command: [], save_dirs: [], skip: [] }], servers: ["http://192.168.1.41:8484"], wine: [], windows_env: [], gamescope: false }, config_path: "~/.config/steam-fan/config.toml", secrets_path: "~/.config/steam-fan/secrets.env", keys: { STEAMGRIDDB_API_KEY: { masked: "", source: "not set" }, STEAM_API_KEY: { masked: "", source: "not set" }, STEAM_ID: { masked: "", source: "not set" } }, paired: false };
    case "server_pair": return [args.url];
    case "theme_load": return { json: mockTheme.now, forced_default: false, path: "~/.config/steam-fan/theme.json", previous: mockTheme.prev };
    case "emulators_info": return {
      os: "linux", server: true,
      on_shelf: [{ id: "cemu", os: "linux", version: "2.6", size: 52000000 }, { id: "ryujinx", os: "linux", version: "canary 1.4.14", size: 34000000 }, { id: "dolphin", os: "linux", version: "2609b", size: 100000000 }, { id: "azahar", os: "linux", version: "by hand", size: 135600639 }, { id: "pcsx2", os: "linux", version: "2.9.248", size: 59000000 }],
      catalog: [
        { id: "dolphin", name: "Dolphin", systems: ["wii", "gc"], extensions: ["iso", "wbfs", "rvz"], page: "https://dolphin-emu.org/download/", builds: ["linux", "windows"], github: ["linux"], preview: [], installed: ["dolphin-emu"], installed_here: false, args: ["-b", "-e", "{rom}"] },
        { id: "cemu", name: "Cemu", systems: ["wiiu"], extensions: ["rpx", "wua"], page: "https://cemu.info/", builds: ["linux", "windows"], github: ["linux", "windows"], preview: [], installed: ["cemu"], installed_here: false, args: ["-f", "-g", "{rom}"] },
        { id: "ryujinx", name: "Ryujinx", systems: ["switch"], extensions: ["nsp", "xci"], page: "https://ryujinx.app/", builds: ["linux", "windows"], github: ["linux", "windows"], preview: [["linux", "canary"], ["windows", "canary"]], installed: ["ryujinx"], installed_here: false, args: ["--fullscreen", "{rom}"] },
        { id: "pcsx2", name: "PCSX2", systems: ["ps2"], extensions: ["iso", "chd"], page: "https://pcsx2.net/downloads", builds: ["linux", "windows"], github: ["linux", "windows"], preview: [], installed: ["pcsx2-qt"], installed_here: false, args: ["-fullscreen", "-batch", "--", "{rom}"] },
      ] };
    case "emulator_get": case "emulator_add": return 7;
    case "emulator_system": return [
      { emulator: "ryujinx", kind: "keys", label: "Keys", needed: true, addable: true, hint: "prod.keys and title.keys from your Switch: the .keys file, or a zip or folder with them", files: ["prod.keys", "title.keys"], count: 2 },
      { emulator: "ryujinx", kind: "firmware", label: "Firmware", needed: true, addable: true, hint: "the firmware from your Switch: its zip, or the folder of .nca files. Not newer than the keys", files: [], count: 0 },
      { emulator: "pcsx2", kind: "bios", label: "BIOS", needed: true, addable: true, hint: "the BIOS from your PS2: a .bin file of 4 MB, or a zip with it", files: [], count: 0 },
      { emulator: "duckstation", kind: "bios", label: "BIOS", needed: true, addable: true, hint: "the BIOS from your PS1: a .bin file of 512 KB, or a zip with it", files: [], count: 0 },
      { emulator: "rpcs3", kind: "firmware", label: "Firmware", needed: true, addable: false, hint: "Sony's free PS3UPDAT.PUP: install it in RPCS3 (File > Install Firmware). Steam-Fan carries it to every Linux PC", files: [], count: 0 },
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
      { id: "azahar", os: "linux", have: "2127.1.1", newest: "2127.1.1", newer: false, error: "" },
      { id: "pcsx2", os: "linux", have: "2.9.248", newest: "", newer: null, limited: true, retry_at: Math.floor(Date.now() / 1000) + 300, error: "GitHub's limit of 60 lookups an hour from this internet connection is used up: it lets Steam-Fan ask again in 5 minutes" },
    ]), args.again ? 900 : 100));
    case "place_set": case "place_make_real": return "fan:x";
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
