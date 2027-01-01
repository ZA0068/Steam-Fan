<script>
  import { onMount } from "svelte";
  import { api, listen, onDrop } from "./lib/api.js";
  import Sidebar from "./lib/Sidebar.svelte";
  import Library from "./lib/Library.svelte";
  import Details from "./lib/Details.svelte";
  import Settings from "./lib/Settings.svelte";
  import AddGame from "./lib/AddGame.svelte";
  import Jobs from "./lib/Jobs.svelte";
  import Together from "./lib/Together.svelte";
  import UpdateBar from "./lib/UpdateBar.svelte";
  import * as theme from "./lib/theme.js";
  import { me } from "./lib/me.svelte.js";
  import { drag, whenPut, folderAt } from "./lib/drag.svelte.js";
  import { realFolder, shownFolder, shownPath, foldered, folderName, within } from "./lib/folders.js";

  let lib = $state({ games: [], folders: [], shelf: "", unknown_systems: [], has_sgdb_key: false, configured: true });
  let status = $state({ shelf_online: false, steam_running: false });
  // Where you are, Steam-style: every place you go is a step in the history; ‹ › walk it.
  // page: library | settings; view: a sidebar section; folder/group/filter/search narrow it;
  // selected: an open game, with its tab.
  const home = { page: "library", view: "all", folder: "", group: "", filter: "", search: "", selected: null, tab: "overview" };
  let hist = $state([home]);
  let pos = $state(0);
  const here = $derived(hist[pos]);
  const page = $derived(here.page);
  const view = $derived(here.view);
  const selected = $derived(here.selected);
  const same = (a, b) => Object.keys(home).every((k) => a[k] === b[k]);
  function go(change) {
    const next = { ...here, ...change };
    if (same(next, here)) return;
    hist = [...hist.slice(0, pos + 1), next].slice(-100);
    pos = hist.length - 1;
  }
  /** A section from the sidebar or a tag: a fresh list. */
  const goList = (view, more = {}) => go({ page: "library", view, folder: "", group: "", filter: "", search: "", selected: null, tab: "overview", ...more });
  const back = () => pos > 0 && (pos -= 1);
  const forward = () => pos < hist.length - 1 && (pos += 1);
  /** A game was moved or renamed: its old id is gone everywhere in the history. */
  function renamed(old, id) {
    hist = hist.map((h) => (h.selected === old ? { ...h, selected: id } : h));
  }
  /** A folder was renamed: the history follows it. */
  function folderRenamed(kind, old, now) {
    const swap = (f) => (within(f, old) ? now + f.slice(old.length) : f);
    hist = hist.map((h) => (h.view === kind && h.folder ? { ...h, folder: swap(h.folder) } : h));
    // its games' ids changed too
    hist = hist.map((h) => {
      if (!h.selected || !h.selected.startsWith({ Fan: "fan:", NonSteam: "nonsteam:", Recomp: "recomp:", Rom: "rom:" }[kind])) return h;
      const rel = h.selected.slice(h.selected.indexOf(":") + 1);
      return within(rel, old) ? { ...h, selected: h.selected.replace(":" + old, ":" + now) } : h;
    });
  }
  /** A folder was deleted: what showed it shows the whole kind. */
  function folderDeleted(kind, path) {
    hist = hist.map((h) => (h.view === kind && h.folder && within(h.folder, path) ? { ...h, folder: "" } : h));
  }

  // a short note at the top, maybe with an Undo
  let note = $state(null); // { text, undo }
  let noteTimer;
  function say(text, undo = null) {
    clearTimeout(noteTimer);
    note = { text, undo };
    noteTimer = setTimeout(() => (note = null), undo ? 8000 : 6000);
  }

  /** Move a game into a folder: its folder really moves on the shelf (like Move / Rename). */
  const moveTo = (g, kind, path, name) =>
    (g.versions?.length ?? 0) > 0 ? api.relocateTitle(g.id, kind, path, name) : api.relocate(g.version_id ?? g.id, kind, path, name, g.version_folder ?? "");
  async function putInFolder(g, f) {
    if (!foldered(g.kind) || !foldered(f.kind)) return;
    if ((g.kind === "Rom") !== (f.kind === "Rom")) {
      say(g.kind === "Rom" ? `${g.name} is an emulator game: it goes in a folder of its system` : `${g.name} isn't an emulator game: it can't go among them`);
      return;
    }
    if (g.kind === "Rom" && f.path.split("/")[0] !== g.system) {
      say(`${g.name} is a ${g.system} game: it goes in ${g.system}'s folders, where its emulator is`);
      return;
    }
    // a guest: shown in there on its own PC, no folder moves
    if (me.guest) {
      if (g.kind !== f.kind || g.kind === "Rom") return say(`${g.name} can't be shown in ${shownPath(f.path)}`);
      const was = g.soft?.place ?? null;
      const home = realFolder(g) === f.path;
      if (shownFolder(g) === f.path) return say(`${g.name} is in ${shownPath(f.path)} already`);
      try {
        await api.placeSet(g.id, home && !was?.name ? null : { ...(was ?? { name: "", label: "" }), version_of: "", group: home ? "" : f.path });
        await load();
        say(`${g.name} is shown in ${shownPath(f.path)} now, on this PC`, async () => {
          note = null;
          await api.placeSet(g.id, was).catch((e) => say(String(e)));
          await load();
        });
      } catch (e) {
        say(String(e));
      }
      return;
    }
    if (g.kind === f.kind && realFolder(g) === f.path && !g.soft?.place?.group) {
      say(`${g.name} is in ${shownPath(f.path)} already`);
      return;
    }
    if (!status.shelf_online) {
      say("The shelf is offline: games can't be moved now");
      return;
    }
    const from = { kind: g.kind, path: realFolder(g), place: g.soft?.place ?? null };
    const name = folderName(g);
    say(`Moving ${g.name} to ${shownPath(f.path)}…`);
    try {
      const id = from.path === f.path && from.kind === f.kind ? g.id : await moveTo(g, f.kind, f.path, name);
      // it's shown where it was put, not where it was placed softly
      if (from.place?.group) await api.placeSet(id, from.place.name || from.place.label ? { ...from.place, group: "" } : null);
      await load();
      renamed(g.id, id);
      say(`${g.name} is in ${shownPath(f.path)} now`, async () => {
        note = null;
        try {
          const now = lib.games.find((x) => x.id === id) ?? { ...g, id };
          const back = from.path === f.path && from.kind === f.kind ? id : await moveTo(now, from.kind, from.path, name);
          if (from.place) await api.placeSet(back, from.place);
          await load();
          renamed(id, back);
          say(`${g.name} is back in ${shownPath(from.place?.group || from.path)}`);
        } catch (e) {
          say(String(e));
        }
      });
    } catch (e) {
      say(String(e));
    }
  }
  // a game dropped on another game: versions of one game, or a folder with both
  let together = $state(null); // { host, guest }
  function putOnGame(g, t) {
    const host = lib.games.find((x) => x.id === t.game);
    if (!host || host.id === g.id) return;
    if (!foldered(host.kind)) {
      say(`${host.name} can't hold other games`);
      return;
    }
    if ((g.kind === "Rom") !== (host.kind === "Rom") || (g.kind === "Rom" && g.system !== host.system)) {
      say(`${g.name} and ${host.name} can't go together: ${g.kind === "Rom" || host.kind === "Rom" ? "an emulator game only goes with games of its own system" : "they're different kinds"}`);
      return;
    }
    if (!status.shelf_online) {
      say("The shelf is offline: games can't be moved now");
      return;
    }
    together = { host, guest: g };
  }
  async function togetherDone(r) {
    together = null;
    await load();
    for (const [old, id] of Object.entries(r.ids ?? {})) if (old !== id) renamed(old, id);
    say(r.text);
    if (r.open) go({ selected: r.open, tab: "overview" });
    else if (r.folder) goList(r.folder.kind, { folder: r.folder.path });
  }
  whenPut((g, t) => (t.game ? putOnGame(g, t) : putInFolder(g, t)));
  let adding = $state(null); // null: closed, []: open empty, [paths]: open with these files
  let addingInto = $state(null); // a folder it goes into: { kind, path }
  let osOver = $state(null); // the sidebar folder a download from the file manager is held over
  let jobs = $state([]);
  // Steam-Fan's own update (see Updates in the settings)
  let update = $state(null);
  function updateIs(u) {
    if (u?.was && !update?.was) say(`Steam-Fan was updated: this is ${u.here} (it was ${u.was})`);
    update = u;
  }
  let dragging = $state(false);
  let loaded = $state(false);
  /** Whoever wants dropped files right now (the artwork picker), else Add game. */
  let dropTarget = $state(null);

  async function load() {
    try {
      const l = await api.library();
      me.guest = !!l.guest;
      me.os = l.os ?? "linux";
      lib = l;
    } finally {
      loaded = true;
    }
  }
  // what the sidebar shows; cheap (the shelf isn't asked, what was found out last is used).
  // Not while the window is hidden, and never two at once.
  let polling = false;
  async function poll(always = false) {
    if (polling || (!always && document.hidden)) return;
    polling = true;
    try {
      status = await api.status();
    } catch {
    } finally {
      polling = false;
    }
  }
  async function checkShelf() {
    try {
      status = await api.shelfCheck();
    } catch {}
  }
  const shown = () => !document.hidden && poll(true);

  // (a game only shown in another one's version list has its own page too)
  const game = $derived(lib.games.find((g) => g.id === selected) ?? lib.listed?.find((g) => g.id === selected) ?? null);

  const titles = { all: "Library", pc: "On this PC", tags: "Collections", Fan: "Fan games", NonSteam: "Non-Steam games", Recomp: "Recomps", Rom: "Emulator games", Steam: "Steam archive" };
  // soft groups: every collection name in use
  const allTags = $derived([...new Set(lib.games.flatMap((g) => g.tags ?? []))].sort((a, b) => a.localeCompare(b)));
  const filters = { shelf: "Only on the shelf", windows: "Windows · Proton", linux: "Linux" };
  // the path shown next to the arrows; every part but the last can be clicked
  const crumbs = $derived.by(() => {
    if (page === "settings") return [{ label: "Settings" }];
    // a folder and the one it's in: each part opens its folder
    const parts = (kind, path) => path.split("/").map((p, i, all) => ({ label: p, to: () => goList(kind, { folder: all.slice(0, i + 1).join("/") }) }));
    if (game) {
      const c = [{ label: titles[game.kind], to: () => goList(game.kind) }];
      if (foldered(game.kind) && shownFolder(game)) c.push(...parts(game.kind, shownFolder(game)));
      else if (game.group) c.push({ label: game.group, to: () => goList(game.kind, { group: game.group }) });
      // a game kept in versions: its page's Version menu says which one is shown
      c.push({ label: game.version && !game.versions?.length ? `${game.name} (${game.version})` : game.name });
      return c;
    }
    const c = [{ label: titles[view], to: () => goList(view) }];
    if (here.folder) c.push(...parts(view, here.folder));
    if (here.group) c.push({ label: here.group, to: () => goList(view, { folder: here.folder, group: here.group }) });
    if (here.filter) c.push({ label: filters[here.filter] ?? here.filter });
    if (here.search) c.push({ label: `“${here.search}”` });
    c[c.length - 1].to = null;
    return c;
  });

  // mouse side buttons and Alt+←/→, like Steam and browsers
  // Ctrl+Shift+0 (⌘⇧0 on a Mac): back to the default look, whatever a theme did
  let toast = $state("");
  async function defaultLook() {
    theme.apply(theme.DEFAULT);
    try {
      await theme.save(theme.DEFAULT);
      toast = "Default look restored. Settings › Appearance › Undo last save brings yours back.";
    } catch {
      toast = "Default look for now (it couldn't be saved)";
    }
    window.dispatchEvent(new Event("sf-theme-reset"));
    setTimeout(() => (toast = ""), 6000);
  }

  function onkey(e) {
    if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.code === "Digit0") {
      e.preventDefault();
      defaultLook();
      return;
    }
    if (!e.altKey || e.ctrlKey || e.metaKey) return;
    if (e.key === "ArrowLeft") { e.preventDefault(); back(); }
    if (e.key === "ArrowRight") { e.preventDefault(); forward(); }
  }
  function onmouse(e) {
    if (e.button === 3) { e.preventDefault(); back(); }
    if (e.button === 4) { e.preventDefault(); forward(); }
  }

  onMount(() => {
    load();
    poll(true);
    api.jobs().then((j) => (jobs = j ?? []));
    api.appUpdate().then(updateIs);
    const t = setInterval(poll, 4000);
    document.addEventListener("visibilitychange", shown);
    const un = [
      listen("jobs", (j) => (jobs = j)),
      listen("library-changed", load),
      listen("app-update", updateIs),
      // the shelf went away or came back
      listen("shelf", () => poll(true)),
      onDrop(
        (paths, at) => {
          dragging = false;
          osOver = null;
          if (!paths?.length) return;
          if (dropTarget) return dropTarget(paths);
          if (me.guest) return say("This PC is a guest: games can't be added to the shelf from it");
          // onto a folder in the sidebar: it goes in there
          addingInto = at ? folderAt(at.x, at.y) : null;
          adding = paths;
        },
        (h, at) => {
          dragging = h && !me.guest;
          osOver = h && at && !me.guest && !dropTarget && adding === null ? folderAt(at.x, at.y) : null;
        },
      ),
    ];
    // first start with a reachable shelf: look for changes
    setTimeout(async () => {
      await poll(true);
      if (status.shelf_online && lib.configured) api.refresh(false);
      if (!lib.configured) go({ page: "settings", selected: null });
    }, 300);
    return () => {
      clearInterval(t);
      document.removeEventListener("visibilitychange", shown);
      un.forEach((p) => p.then((f) => f && f()));
    };
  });
</script>

<svelte:window onkeydown={onkey} onmouseup={onmouse} />

<div class="shell">
  <Sidebar
    games={lib.games}
    folders={lib.folders}
    view={game ? "" : view}
    folder={game ? "" : here.folder}
    {page}
    {status}
    shelf={lib.shelf}
    dropOver={osOver}
    onview={(v) => goList(v)}
    onfolder={(kind, path) => goList(kind, { folder: path })}
    onsettings={() => go({ page: "settings", selected: null })}
    onadd={() => { addingInto = null; adding = []; }}
    onaddinto={(kind, path) => { addingInto = { kind, path }; adding = []; }}
    oncheck={checkShelf}
    onchanged={load}
    onrenamed={folderRenamed}
    ondeleted={folderDeleted}
    onsay={(t) => say(t)}
  />
  <main>
    <div class="topnav">
      <button class="arrow" disabled={pos === 0} onclick={back} title="Back (Alt+←, mouse back button)">‹</button>
      <button class="arrow" disabled={pos >= hist.length - 1} onclick={forward} title="Forward (Alt+→)">›</button>
      <nav class="crumbs">
        {#each crumbs as c, i}
          {#if i}<span class="sep">›</span>{/if}
          {#if c.to}<button class="crumb" onclick={c.to}>{c.label}</button>{:else}<span class="crumb here">{c.label}</span>{/if}
        {/each}
      </nav>
    </div>
    <UpdateBar {update} />
    <div class="view">
      {#if page === "settings"}
        <Settings {update} games={lib.games} onsaved={() => { load(); poll(); goList("all"); api.refresh(true); }} />
      {:else if game}
        <Details
          {game}
          {allTags}
          allGames={lib.games}
          onopen={(id) => go({ selected: id, tab: "overview" })}
          {status}
          {jobs}
          tab={here.tab}
          hasKey={lib.has_sgdb_key}
          ontab={(t) => go({ tab: t })}
          onnav={(view, more) => goList(view, more)}
          ondroptarget={(f) => (dropTarget = f)}
          onchanged={load}
          onmoved={async (id) => { const old = game.id; await load(); renamed(old, id); }}
        />
      {:else}
        {#key `${view}|${here.folder}|${here.group}|${here.filter}|${here.search}`}
          <Library
            games={lib.games}
            {view}
            folder={here.folder}
            group={here.group}
            filter={here.filter}
            filterLabel={filters[here.filter] ?? ""}
            initialSearch={here.search}
            {status}
            {jobs}
            {loaded}
            hasKey={lib.has_sgdb_key}
            unknown={lib.unknown_systems}
            folders={lib.folders}
            dropOver={osOver}
            onopen={(id) => go({ selected: id, tab: "overview" })}
            onnav={(more) => go(more)}
            onadd={() => { addingInto = here.folder && foldered(view) ? { kind: view, path: here.folder } : null; adding = []; }}
            onaddinto={(kind, path) => { addingInto = { kind, path }; adding = []; }}
            onfolderschanged={load}
            onfolderrenamed={folderRenamed}
            onfolderdeleted={folderDeleted}
            onsay={(t) => say(t)}
          />
        {/key}
      {/if}
    </div>
  </main>
</div>

{#if together}
  <Together host={together.host} guest={together.guest} games={lib.games} onclose={() => (together = null)} ondone={togetherDone} />
{/if}

{#if adding !== null}
  <AddGame
    paths={adding}
    games={lib.games}
    into={addingInto}
    online={status.shelf_online}
    onclose={() => { adding = null; addingInto = null; dropTarget = null; }}
    ondroptarget={(f) => (dropTarget = f)}
  />
{/if}

{#if dragging && !dropTarget && adding === null}
  <div class="dropping">
    <div>
      <img src="/logo.svg" alt="" />
      {#if osOver}
        <h2>Drop to add a game to {shownPath(osOver.path)}</h2>
      {:else}
        <h2>Drop to add a game to the shelf</h2>
      {/if}
      <p class="muted">A zip, 7z or rar download, a game folder, or a ROM file. Over a folder, it goes in there.</p>
    </div>
  </div>
{/if}

{#if drag.on && drag.game}
  <div class="ghost" style="left:{drag.x + 14}px;top:{drag.y + 10}px">
    {#if drag.game.art?.thumb || drag.game.art?.cover}<img src={drag.game.art.thumb ?? drag.game.art.cover} alt="" />{/if}
    <span>{drag.over ? `Move to ${shownPath(drag.over.path)}` : drag.game.name}</span>
  </div>
{/if}

{#if note}
  <div class="note" role="status">
    <span>{note.text}</span>
    {#if note.undo}<button class="btn small" onclick={note.undo}>Undo</button>{/if}
    <button class="x" onclick={() => (note = null)} aria-label="Close">✕</button>
  </div>
{/if}

<Jobs {jobs} oncancel={(id) => api.cancelJob(id)} />

{#if toast}
  <div style="position:fixed !important;left:50% !important;top:18px !important;transform:translateX(-50%) !important;z-index:2147483647 !important;padding:10px 16px !important;background:#101826 !important;color:#fff !important;border:2px solid #4b93ff !important;border-radius:12px !important;font:14px system-ui,sans-serif !important;display:block !important;visibility:visible !important;opacity:1 !important;">{toast}</div>
{/if}

<style>
  .shell { display: grid; grid-template-columns: var(--sidebar-w, 232px) 1fr; height: 100vh; }
  /* sidebar on the right: same grid, other order */
  :global(html.side-right) .shell { grid-template-columns: 1fr var(--sidebar-w, 232px); }
  :global(html.side-right) .shell > main { order: -1; }
  :global(html.side-icons) { --sidebar-w: 64px; }
  main { display: flex; flex-direction: column; }
  .view { flex: 1; min-height: 0; position: relative; }
  .topnav { display: flex; align-items: center; gap: 4px; height: 42px; padding: 0 16px; border-bottom: 1px solid var(--line); background: rgba(var(--bg-rgb), .6); flex: none; }
  .arrow { width: 30px; height: 30px; border: 0; border-radius: var(--r); background: transparent; color: var(--text); font-size: 22px; line-height: 1; cursor: pointer; display: grid; place-items: center; padding-bottom: 3px; }
  .arrow:hover:not(:disabled) { background: var(--panel); }
  .arrow:disabled { color: var(--faint); opacity: .45; cursor: default; }
  .crumbs { display: flex; align-items: center; gap: 2px; margin-left: 10px; min-width: 0; overflow: hidden; white-space: nowrap; font-size: 13px; }
  .crumb { border: 0; background: none; color: var(--muted); padding: 4px 6px; border-radius: 6px; cursor: pointer; overflow: hidden; text-overflow: ellipsis; }
  button.crumb:hover { color: var(--text); background: var(--panel); }
  .crumb.here { color: var(--text); cursor: default; font-weight: 600; }
  .sep { color: var(--faint); }
  main { min-width: 0; overflow: hidden; position: relative; background: radial-gradient(1200px 600px at 70% -10%, rgba(var(--accent-2-rgb), calc(0.12 * var(--glow))), transparent 60%), var(--bg); }
  .ghost { position: fixed; z-index: 90; pointer-events: none; display: flex; align-items: center; gap: 8px; max-width: 280px; padding: 6px 10px 6px 6px; background: var(--panel); border: 1px solid var(--accent); border-radius: var(--r); box-shadow: 0 8px 24px rgba(0, 0, 0, .45); font-size: 13px; }
  .ghost img { width: 30px; height: 40px; object-fit: cover; border-radius: 4px; }
  .ghost span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  :global(html.dragging-game), :global(html.dragging-game *) { cursor: grabbing !important; user-select: none !important; }
  .note { position: fixed; left: 50%; bottom: 22px; transform: translateX(-50%); z-index: 95; display: flex; align-items: center; gap: 12px; max-width: min(640px, 90vw); padding: 10px 12px 10px 16px; background: var(--panel); color: var(--text); border: 1px solid var(--line); border-left: 3px solid var(--accent); border-radius: var(--r); box-shadow: 0 10px 30px rgba(0, 0, 0, .45); font-size: 13.5px; animation: fade .15s; }
  .note .x { border: 0; background: transparent; color: var(--faint); cursor: pointer; padding: 2px 4px; }
  .note .x:hover { color: var(--text); }
  /* the sidebar stays visible: a download can go onto one of its folders */
  .dropping { left: calc(var(--sidebar-w, 232px) + 10px) !important; }
  :global(html.side-right) .dropping { left: 10px !important; right: calc(var(--sidebar-w, 232px) + 10px) !important; }
  :global(html.side-icons) .dropping { left: 10px !important; right: 10px !important; }
  /* see-through, so the folders under it can be aimed at; the words on a card of their own */
  .dropping { position: fixed; inset: 10px; border: 2px dashed var(--accent); border-radius: calc(var(--radius) + 6px); background: rgba(var(--bg-rgb), 0.3); display: grid; place-items: center; text-align: center; z-index: 60; pointer-events: none; animation: fade .12s; }
  .dropping > div { background: rgba(var(--bg-rgb), 0.94); border: 1px solid var(--line-2); border-radius: var(--radius); padding: 22px 34px; box-shadow: 0 18px 50px rgba(0, 0, 0, .5); max-width: 520px; }
  .dropping img { width: 88px; opacity: .9; }
  .dropping h2 { margin: 14px 0 6px; }
</style>
