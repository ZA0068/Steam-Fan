// Folders on the shelf: fan games, non-Steam games and recomps in "Sonic", and inside it "Sonic/Classic";
// emulator games in folders inside their system, "SWITCH/Mario" and "SWITCH/Mario/3D".

/** The folder a game's folder is in on the shelf ("Sonic", "Sonic/Classic"; "SWITCH/Mario"). */
export function realFolder(g) {
  const rel = g.id.slice(g.id.indexOf(":") + 1);
  const i = rel.lastIndexOf("/");
  return i < 0 ? "" : rel.slice(0, i);
}

/** The folder it's shown in: where it's placed softly, else where it is. */
export function shownFolder(g) {
  const p = (g.soft?.place?.group ?? "").trim().replace(/^\/+|\/+$/g, "");
  return p || realFolder(g);
}

/** Is folder `f` the folder `path`, or inside it? */
export const within = (f, path) => f === path || f.startsWith(path + "/");

/** The folder `path` is in ("" at the top). */
export const parentOf = (path) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "");

/** "Sonic › Classic" */
export const shownPath = (p) => p.replaceAll("/", " › ");

/** Kinds of games that are kept in folders. */
export const foldered = (kind) => isProgram(kind) || kind === "Rom";

/** Kinds whose games are programs of their own: not an emulator's, not Steam's. */
export const isProgram = (kind) => kind === "Fan" || kind === "NonSteam" || kind === "Recomp";

/** How many names a folder's path has at most: two folders deep, under the system for emulator games. */
export const maxParts = (kind) => (kind === "Rom" ? 3 : 2);

/** Can a folder be made inside `path`? */
export const roomInside = (kind, path) => path.split("/").filter(Boolean).length < maxParts(kind);

/** An emulator system: it stays as it is (its emulator is set in the settings). */
export const isSystem = (kind, path) => kind === "Rom" && !path.includes("/");

/** Its folder's own name on the shelf (without a program file's type). */
export function folderName(g) {
  const rel = g.id.slice(g.id.indexOf(":") + 1);
  return rel.split("/").at(-1).replace(/\.(exe|x86_64|appimage)$/i, "");
}
