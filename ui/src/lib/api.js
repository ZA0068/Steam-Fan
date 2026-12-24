// Every call into the Rust side. Outside the Tauri window (plain browser,
// `npm run dev`), a small demo library is used so the design can be worked on.
import { mock } from "./mock.js";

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
  importPlace: (source, kind, group, name, version = "") => call("import_place", { source, kind, group, name, version }),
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
  pageImages: (url) => call("page_images", { url }),
  screenshotsAddUrls: (id, urls, version = null) => call("screenshots_add_urls", { id, urls, version }),
  settings: () => call("settings"),
  saveSettings: (config) => call("settings_save", { config }),
  setSecret: (name, value) => call("secret_set", { name, value }),
  shelfReachable: (path) => call("shelf_reachable", { path }),
  themeLoad: () => call("theme_load"),
  themeSave: (json) => call("theme_save", { json }),
  emulatorsInfo: () => call("emulators_info"),
  // channel: its line of test builds (Ryujinx's "canary"); null: its releases
  emulatorGet: (id, os, channel = null) => call("emulator_get", { id, os, channel }),
  // newer releases of the emulators on the shelf (looked up at most once a day; again: now)
  emulatorNewest: (again = false) => call("emulator_newest", { again }),
  emulatorAdd: (id, os, path) => call("emulator_add", { id, os, path }),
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
  open: (target) => call("open", { target }),
  play: (id) => call("play", { id }),
};

export async function listen(event, fn) {
  if (!inTauri) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen(event, (e) => fn(e.payload));
}

/** Files dropped onto the window: fn(paths). */
export async function onDrop(fn, onHover) {
  if (!inTauri) return () => {};
  const { getCurrentWebview } = await import("@tauri-apps/api/webview");
  return getCurrentWebview().onDragDropEvent((e) => {
    const t = e.payload.type;
    if (t === "drop") fn(e.payload.paths);
    if (onHover) onHover(t === "enter" || t === "over");
  });
}

export async function pickFile({ images = false, archives = false, folder = false, multiple = false } = {}) {
  if (!inTauri) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const filters = images
    ? [{ name: "Pictures", extensions: ["png", "jpg", "jpeg", "webp", "ico", "bmp", "gif"] }]
    : archives
      ? [{ name: "Games and archives", extensions: ["zip", "7z", "rar", "tar", "gz", "xz", "zst", "exe", "iso", "wbfs", "rvz", "nsp", "xci", "wua", "wux", "appimage"] }]
      : undefined;
  const r = await open({ directory: folder, multiple, filters });
  return r || null;
}

export function human(bytes) {
  if (!bytes) return "";
  const u = ["B", "kB", "MB", "GB", "TB"];
  let i = 0, b = bytes;
  while (b >= 1000 && i < u.length - 1) { b /= 1000; i++; }
  return `${b.toFixed(b >= 100 || i === 0 ? 0 : 1)} ${u[i]}`;
}
