// Every call into the Rust side. Outside the Tauri window (plain browser,
// `npm run dev`), a small demo library is used so the design can be worked on.
import { mock, mockListen } from "./mock.js";

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// Where the window loads Steam-Fan's pictures from (Windows' web view only takes custom schemes as http://<scheme>.localhost)
export const ART = typeof navigator !== "undefined" && navigator.userAgent.includes("Windows") ? "http://art.localhost" : "art://localhost";
// A picture from a web page, shown through Steam-Fan: fetched once and kept, so using it later doesn't fetch it again
export const pagePicture = (url) => `${ART}/page-picture?url=${encodeURIComponent(url)}`;
// A picture file on this PC, shown as it is
export const localPicture = (path) => `${ART}/local-file?path=${encodeURIComponent(path)}`;

async function call(cmd, args = {}) {
  if (!inTauri) return mock(cmd, args);
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke(cmd, args);
}

export const api = {
  library: () => call("library"),
  status: () => call("status"),
  shelfCheck: () => call("shelf_check"),
  details: (id, version = null) => call("details", { id, version }),
  storeLook: (id) => call("store_look", { id }),
  jobs: () => call("jobs"),
  cancelJob: (id) => call("job_cancel", { id }),
  refresh: (full = false) => call("refresh", { full }),
  syncSteam: () => call("sync_steam"),
  install: (id) => call("install", { id }),
  remove: (id) => call("remove", { id }),
  // the shelf's trash. version: one version's id (null: the game with all its versions)
  trashRemove: (id, version = null) => call("trash_remove", { id, version }),
  trashList: () => call("trash_list"),
  trashRestore: (key, name) => call("trash_restore", { key, name }),
  trashDelete: (key = null, name = null) => call("trash_delete", { key, name }),
  archiveUpload: (id) => call("archive_upload", { id }),
  refreshArt: (again = false) => call("refresh_art", { again }),
  artSearch: (id, term) => call("art_search", { id, term }),
  artOptions: (sgdbId, art) => call("art_options", { sgdbId, art }),
  // version: a version's id, for a picture of its own (null: the game's). url: a web address, or
  // an art:// one of a picture already here. crop: the part to use, as fractions ({x, y, w, h}; null: all of it)
  artSetUrl: (id, art, url, sgdbId, version = null, crop = null) => call("art_set_url", { id, art, url, sgdbId, version, crop }),
  artSetFile: (id, art, path, version = null, crop = null) => call("art_set_file", { id, art, path, version, crop }),
  artHere: (id) => call("art_here", { id }),
  artRemove: (id, art, version = null) => call("art_remove", { id, art, version }),
  importInspect: (path) => call("import_inspect", { path }),
  importPlace: (source, kind, group, name, version = "", password = "") => call("import_place", { source, kind, group, name, version, password }),
  groups: () => call("groups"),
  infoSave: (id, info, version = null) => call("info_save", { id, info, version }),
  tagsSet: (id, tags) => call("tags_set", { id, tags }),
  detailedLogSet: (id, on) => call("detailed_log_set", { id, on }),
  addVersion: (id, version, current, source, url) => call("add_version", { id, version, current, source, url }),
  screenshotsAdd: (id, paths, version = null) => call("screenshots_add", { id, paths, version }),
  screenshotRemove: (id, name, version = null) => call("screenshot_remove", { id, name, version }),
  screenshotsAdopt: (version) => call("screenshots_adopt", { version }),
  relocate: (id, kind, group, name, version = "") => call("relocate", { id, kind, group, name, version }),
  relocateTitle: (id, kind, group, name) => call("relocate_title", { id, kind, group, name }),
  rename: (id, title, folder, versions = []) => call("rename", { id, title, folder, versions }),
  // two games become one game in versions, in host's place
  makeVersions: (host, guest, name, hostLabel, guestLabel) => call("make_versions", { host, guest, name, hostLabel, guestLabel }),
  // folders of fan and non-Steam games: path "Sonic", or "Sonic/Classic" inside it
  folderMake: (kind, path) => call("folder_make", { kind, path }),
  folderRename: (kind, path, name) => call("folder_rename", { kind, path, name }),
  // what a folder without games still holds: { names, files, size }
  folderLeft: (kind, path) => call("folder_left", { kind, path }),
  // all: with the other files in it, into the shelf's trash
  folderDelete: (kind, path, all = false) => call("folder_delete", { kind, path, all }),
  // soft placement: shown somewhere else, the folder stays (place null: back to where the folder is)
  placeSet: (id, place) => call("place_set", { id, place }),
  placeMakeReal: (id) => call("place_make_real", { id }),
  setVersion: (id, version) => call("set_version", { id, version }),
  setNewest: (id, version) => call("set_newest", { id, version }),
  setSeparate: (id, separate) => call("set_separate", { id, separate }),
  syncSteamRestart: () => call("sync_steam_restart"),
  verify: (id) => call("verify", { id }),
  redownload: (id, version = null, file = null) => call("redownload", { id, version, file }),
  checkUpdate: (id) => call("check_update", { id }),
  // a game that updates itself (it has its own updater)
  ownUpdater: (id) => call("own_updater", { id }),
  ownUpdateCheck: (id) => call("own_update_check", { id }),
  ownUpdate: (id) => call("own_update", { id }),
  ownUpdateUndo: (id) => call("own_update_undo", { id }),
  // mods: kept with the game on the shelf. source: a path or a link; kind: which of its folders for mods
  modsList: (id) => call("mods_list", { id }),
  modAdd: (id, source, name = "", kind = "") => call("mod_add", { id, source, name, kind }),
  modRemove: (id, key, name) => call("mod_remove", { id, key, name }),
  // a guest: one of the shelf's mods it had taken out, in its copy again
  modBack: (id, key) => call("mod_back", { id, key }),
  // a guest: the shelf's again ("text": its About, "screenshots": the ones taken away here)
  mineReset: (id, version, what) => call("mine_reset", { id, version, what }),
  // earlier saves of a game, to go back to (null: it has none, a Steam game)
  saveList: (id) => call("save_list", { id }),
  saveBack: (id, key) => call("save_back", { id, key }),
  // extras: files kept with a game that it doesn't use. place: "Updates", "DLC", … ("": worked out)
  keptList: (id) => call("kept_list", { id }),
  keptAdd: (id, source, place = "") => call("kept_add", { id, source, place }),
  keptGet: (id, key) => call("kept_get", { id, key }),
  keptSort: (id, key, place) => call("kept_sort", { id, key, place }),
  keptRemove: (id, key) => call("kept_remove", { id, key }),
  // updates and DLC of an emulator game: what's there and what's used; bring what this PC lacks
  extrasLook: (id) => call("extras_look", { id }),
  extrasGet: (id) => call("extras_get", { id }),
  recompLook: (id) => call("recomp_look", { id }),
  recompSend: (id) => call("recomp_send", { id }),
  // a game's programs, one for each system (null: it's no game with programs)
  programsLook: (id) => call("programs_look", { id }),
  programsAdd: (id, source) => call("programs_add", { id, source }),
  programsRemove: (id, system) => call("programs_remove", { id, system }),
  pageImages: (url) => call("page_images", { url }),
  screenshotsAddUrls: (id, urls, version = null) => call("screenshots_add_urls", { id, urls, version }),
  settings: () => call("settings"),
  saveSettings: (config) => call("settings_save", { config }),
  setSecret: (name, value) => call("secret_set", { name, value }),
  // how many games the account of this PC's Steam key has
  steamKeyCheck: () => call("steam_key_check"),
  shelfReachable: (path) => call("shelf_reachable", { path }),
  themeLoad: () => call("theme_load"),
  themeSave: (json) => call("theme_save", { json }),
  emulatorsInfo: () => call("emulators_info"),
  // channel: its line of test builds (Ryujinx's "canary"); null: its releases
  emulatorGet: (id, os, channel = null) => call("emulator_get", { id, os, channel }),
  // newer releases of the emulators on the shelf (looked up at most once a day; again: now)
  emulatorNewest: (again = false) => call("emulator_newest", { again }),
  emulatorAdd: (id, os, path) => call("emulator_add", { id, os, path }),
  // a guest: the shelf's again, in place of its own
  emulatorUseShelfs: (id) => call("emulator_use_shelfs", { id }),
  emulatorSystem: () => call("emulator_system"),
  emulatorSystemAdd: (id, kind, path) => call("emulator_system_add", { id, kind, path }),
  skinsList: () => call("skins_list"),
  skinLoad: (id) => call("skin_load", { id }),
  skinInstall: (path) => call("skin_install", { path }),
  skinExport: (name, json, css) => call("skin_export", { name, json, css }),
  skinsFolder: () => call("skins_folder"),
  skinRemove: (id) => call("skin_remove", { id }),
  serverPair: (url, code) => call("server_pair", { url, code }),
  serverReachable: (url) => call("server_reachable", { url }),
  serverDiscover: () => call("server_discover"),
  serverBuilds: () => call("server_builds"),
  serverUpdate: () => call("server_update"),
  // the guest code and the PCs that came in with it: { code, steam, pcs }
  guests: () => call("guests"),
  // "new-code", "no-code", { steam: true } or { remove: a PC's name }
  guestsChange: (change) => call("guests_change", { change }),
  // Steam-Fan's own updates: { here, state, version, page, fraction, text, was, asks, auto }
  appUpdate: () => call("app_update"),
  // get: what's found is downloaded too
  appUpdateLook: (get) => call("app_update_look", { get }),
  appUpdateRestart: () => call("app_update_restart"),
  appUpdateAuto: (on) => call("app_update_auto", { on }),
  open: (target) => call("open", { target }),
  // false: Steam doesn't have it yet, playAdding puts it there and starts it. Without Steam on
  // this PC (or with direct) the game is started by itself
  play: (id, direct = false) => call("play", { id, direct }),
  playAdding: (id) => call("play_adding", { id }),
};

export async function listen(event, fn) {
  if (!inTauri) return mockListen(event, fn);
  const { listen } = await import("@tauri-apps/api/event");
  return listen(event, (e) => fn(e.payload));
}

/** Files dropped onto the window: fn(paths). */
export async function onDrop(fn, onHover) {
  if (!inTauri) return () => {};
  const { getCurrentWebview } = await import("@tauri-apps/api/webview");
  return getCurrentWebview().onDragDropEvent((e) => {
    const t = e.payload.type;
    // where it is, in the page's own pixels (it comes in the screen's)
    const r = window.devicePixelRatio || 1;
    const at = e.payload.position ? { x: e.payload.position.x / r, y: e.payload.position.y / r } : null;
    if (t === "drop") fn(e.payload.paths, at);
    if (onHover) onHover(t === "enter" || t === "over", at);
  });
}

export async function pickFile({ images = false, archives = false, programs = false, folder = false, multiple = false } = {}) {
  // the demo (plain browser): made-up downloads, to try adding several at once
  // (localStorage "mock-pick": another name for them)
  const other = !inTauri && globalThis.localStorage?.getItem("mock-pick");
  if (other && !images) return multiple ? [other] : other;
  if (!inTauri && programs) return "/home/you/Downloads/Game-macOS.dmg";
  if (!inTauri) return images ? null : folder ? "/home/you/Downloads/Sonic Docs" : multiple ? ["/home/you/Downloads/Sonic Mugen V3.7z", "/home/you/Downloads/Sonic Mugen V4.7z"] : "/home/you/Downloads/Sonic Mugen V3.7z";
  const { open } = await import("@tauri-apps/plugin-dialog");
  const filters = images
    ? [{ name: "Pictures", extensions: ["png", "jpg", "jpeg", "webp", "ico", "bmp", "gif"] }]
    : archives
      ? [{ name: "Games and archives", extensions: ["zip", "7z", "rar", "tar", "gz", "xz", "zst", "exe", "iso", "wbfs", "rvz", "nsp", "xci", "wua", "wux", "appimage"] }]
      : programs
        ? [{ name: "Programs and archives", extensions: ["exe", "appimage", "AppImage", "x86_64", "dmg", "zip", "7z", "rar", "tar", "gz", "xz", "zst"] }, { name: "All files", extensions: ["*"] }]
        : undefined;
  const r = await open({ directory: folder, multiple, filters });
  return r || null;
}

/** Seconds left, in words (as the Rust side says it). */
export function timeLeft(secs) {
  const m = Math.ceil(secs / 60);
  if (m <= 1) return "under a minute";
  if (m < 60) return `about ${m} min`;
  return `about ${Math.floor(m / 60)} h${m % 60 ? ` ${m % 60} min` : ""}`;
}
export function human(bytes) {
  if (!bytes) return "";
  const u = ["B", "kB", "MB", "GB", "TB"];
  let i = 0, b = bytes;
  while (b >= 1000 && i < u.length - 1) { b /= 1000; i++; }
  return `${b.toFixed(b >= 100 || i === 0 ? 0 : 1)} ${u[i]}`;
}
