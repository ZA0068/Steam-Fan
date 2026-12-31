// Dragging a game's cover onto a folder (in the sidebar or the main panel), or onto another
// game (to make them versions of one game, or a folder with both). Done with pointer events, not the
// browser's drag and drop: the window's own file drop (downloads from the file manager)
// can't get in the way, on any system.
import { foldered } from "./folders.js";
import { me } from "./me.svelte.js";

export const drag = $state({ on: false, game: null, x: 0, y: 0, over: null });

let start = null;
let onput = null;

/** What to do when a game is dropped: fn(game, { kind, path }) on a folder, fn(game, { game: id }) on a game. */
export function whenPut(fn) {
  onput = fn;
}

/** The folder at a point of the window: { kind, path }, or null. */
export function folderAt(x, y) {
  const el = document.elementFromPoint(x, y)?.closest?.("[data-folder]");
  return el ? { kind: el.dataset.kind, path: el.dataset.folder } : null;
}

/** What a dragged game is held over: a folder, another game ({ game: id }), or null. */
function targetAt(x, y, dragged) {
  const el = document.elementFromPoint(x, y)?.closest?.("[data-folder],[data-game]");
  if (!el) return null;
  if (el.dataset.folder !== undefined) return { kind: el.dataset.kind, path: el.dataset.folder };
  // (a guest only shows games in other folders: making versions of them is the shelf's)
  return el.dataset.game === dragged.id || me.guest ? null : { game: el.dataset.game, kind: el.dataset.kind };
}

/** A cover was pressed: a drag starts once the pointer has moved a bit. */
export function press(e, game) {
  if (e.button !== 0 || !foldered(game.kind)) return;
  start = { x: e.clientX, y: e.clientY, game };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  window.addEventListener("keydown", esc);
}

function move(e) {
  if (!start) return;
  if (!drag.on) {
    if (Math.hypot(e.clientX - start.x, e.clientY - start.y) < 8) return;
    drag.on = true;
    drag.game = start.game;
    document.documentElement.classList.add("dragging-game");
  }
  drag.x = e.clientX;
  drag.y = e.clientY;
  drag.over = targetAt(e.clientX, e.clientY, drag.game);
}

function up(e) {
  const g = drag.on ? drag.game : null;
  const f = g ? targetAt(e.clientX, e.clientY, g) : null;
  end();
  if (!g) return;
  // the click that ends a drag doesn't open the game
  const eat = (c) => {
    c.stopPropagation();
    c.preventDefault();
  };
  window.addEventListener("click", eat, { capture: true });
  setTimeout(() => window.removeEventListener("click", eat, { capture: true }), 0);
  if (f) onput?.(g, f);
}

function esc(e) {
  if (e.key === "Escape") end();
}

function end() {
  start = null;
  drag.on = false;
  drag.game = null;
  drag.over = null;
  document.documentElement.classList.remove("dragging-game");
  window.removeEventListener("pointermove", move);
  window.removeEventListener("pointerup", up);
  window.removeEventListener("keydown", esc);
}
