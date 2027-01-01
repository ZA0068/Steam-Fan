<script>
  import { api, human } from "./api.js";
  import Cover from "./Cover.svelte";
  import Icon from "./Icon.svelte";
  import DeleteFolder from "./DeleteFolder.svelte";
  import JobsLine from "./JobsLine.svelte";
  import { jobsUi, dock } from "./jobsui.svelte.js";
  import { onMount } from "svelte";
  import { look } from "./look.svelte.js";
  import { me } from "./me.svelte.js";
  import { drag, press } from "./drag.svelte.js";
  import { shownFolder, realFolder, within, foldered, parentOf, roomInside, isSystem, shownPath, maxParts } from "./folders.js";

  let {
    games: given, folders = [], dropOver = null, view, group = "", folder = "", filter = "", filterLabel = "", initialSearch = "", status, jobs = [], loaded, hasKey, unknown,
    onopen, onnav, onadd, onaddinto, onfolderschanged, onfolderrenamed, onfolderdeleted, onsay,
  } = $props();
  // a game whose version list has ones with their own folder shows the one played last
  const games = $derived(given.map((g) => (g.tile ? { ...g, version: g.tile.label, on_pc: g.on_pc || g.tile.on_pc, art: { ...g.art, ...Object.fromEntries(Object.entries(g.tile.art).filter(([, v]) => v)) } } : g)));
  // this page's bottom bar holds the jobs line while the panel is small
  onMount(() => dock());
  // a job of this kind runs (or waits) already: its button waits, everything else stays usable
  const running = (what) => jobs.some((j) => !j.done && j.what === what);
  // svelte-ignore state_referenced_locally
  let search = $state(initialSearch);
  const keep = {
    shelf: (g) => !g.on_pc,
    windows: (g) => g.kind !== "Steam" && g.kind !== "Rom" && g.platform !== "Linux",
    linux: (g) => g.platform === "Linux",
  };
  let askRestart = $state(false);
  // cover size and layout: what you picked here, else what the skin says
  const stored = (k) => { try { return localStorage.getItem(k); } catch { return null; } };
  let zoomPicked = $state(Number(stored("zoom")) || 0);
  const zoom = $derived(zoomPicked || look.cover || 160);
  function setZoom(v) {
    zoomPicked = +v;
    try { localStorage.setItem("zoom", String(zoomPicked)); } catch {}
  }
  let layoutPicked = $state(stored("layout") ?? "");
  const layout = $derived(["grid", "list", "shelves"].includes(layoutPicked) ? layoutPicked : look.layout);
  function setLayout(l) {
    layoutPicked = l;
    try { localStorage.setItem("layout", l); } catch {}
  }
  // shelves: the game in the spotlight (hovered or focused)
  let spot = $state(null);
  const spotGame = $derived(spot ? games.find((g) => g.id === spot) : shown[0]);
  /** Arrow keys walk the shelves like a TV remote: ←→ along a row, ↑↓ between rows. */
  function shelfKeys(e) {
    const card = e.target.closest?.(".scard");
    if (!card) return;
    const row = card.parentElement;
    const cards = [...row.children];
    const i = cards.indexOf(card);
    let next = null;
    if (e.key === "ArrowRight") next = cards[i + 1];
    else if (e.key === "ArrowLeft") next = cards[i - 1];
    else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const rows = [...e.currentTarget.querySelectorAll(".shelf")];
      const r = rows[rows.indexOf(row) + (e.key === "ArrowDown" ? 1 : -1)];
      if (r) next = r.children[Math.min(i, r.children.length - 1)];
    } else return;
    e.preventDefault();
    if (next) {
      next.focus();
      next.scrollIntoView({ block: "nearest", inline: "center", behavior: "smooth" });
    }
  }

  const titles = { all: "Library", pc: "On this PC", tags: "Collections", Fan: "Fan games", NonSteam: "Non-Steam games", Recomp: "Recomps", Rom: "Emulator games", Steam: "Steam archive" };
  const order = ["Fan", "NonSteam", "Recomp", "Rom", "Steam"];

  const shown = $derived.by(() => {
    const q = search.trim().toLowerCase();
    return games.filter((g) =>
      (view === "all" || (view === "pc" ? g.on_pc : view === "tags" ? g.tags?.length : g.kind === view)) &&
      (!group || (view === "tags" ? g.tags?.includes(group) : g.group === group)) &&
      (!folder || (foldered(g.kind) && within(shownFolder(g), folder))) &&
      (!filter || (keep[filter] ?? (() => true))(g)) &&
      (!q || g.name.toLowerCase().includes(q) || g.group.toLowerCase().includes(q) || (g.tags ?? []).some((t) => t.toLowerCase().includes(q)) || !!versionHit(g, q)));
  });

  /** How many versions are in its list (0: it has none). */
  const count = (g) => (g.versions?.length > 1 ? g.versions.length : 0);
  /** What a click on it opens: the version played last, when that one has a page of its own. */
  const opens = (g) => g.tile?.id ?? g.id;

  /** A version whose name, folder or program has the search words: the game is found through it. */
  function versionHit(g, q) {
    if (!q || !g.versions?.length) return null;
    const hay = (v) => `${v.label} ${v.folder} ${v.program ?? ""}`.toLowerCase().replace(/[_\-.]+/g, " ");
    const words = q.replace(/[_\-.]+/g, " ").split(/\s+/).filter(Boolean);
    return g.versions.find((v) => words.every((w) => hay(v).includes(w) || hay(v).replace(/\s+/g, "").includes(w))) ?? null;
  }

  // ---------------------------------------------------------------- folders
  // A kind's page without a search or filter: a row for each folder (Sonic, Kirby; a system for
  // emulator games) with its games, and the folders inside it as tiles. Inside a folder: one row.
  const foldering = $derived(foldered(view) && !search.trim() && !filter && !group);
  const byName = (a, b) => a.localeCompare(b, undefined, { sensitivity: "base", numeric: true });
  const byGame = (a, b) => a.name.localeCompare(b.name) || (a.version ?? "").localeCompare(b.version ?? "", undefined, { numeric: true });
  /** `path` and the folders above it, as deep as folders go. */
  function addAll(set, path) {
    const parts = path.split("/").filter(Boolean);
    for (let i = 1; i <= Math.min(parts.length, maxParts(view)); i++) set.add(parts.slice(0, i).join("/"));
  }
  // the folders on the shelf (empty ones too), and the ones games are only placed in softly
  const realPaths = $derived.by(() => {
    const set = new Set();
    for (const f of folders ?? []) if (f.kind === view) set.add(f.path);
    for (const g of games) if (g.kind === view) addAll(set, realFolder(g));
    return set;
  });
  const allPaths = $derived.by(() => {
    const set = new Set(realPaths);
    for (const g of shown) addAll(set, shownFolder(g));
    return set;
  });
  /** A folder's tile: its name, how many games it shows, a few of their covers. */
  function tile(path) {
    const inIt = shown.filter((g) => within(shownFolder(g), path));
    return {
      path,
      name: path.split("/").at(-1),
      n: inIt.length,
      real: games.filter((g) => g.kind === view && within(realFolder(g), path)).length,
      // only shown there softly: no folder on the shelf to drop on, rename or delete
      virtual: !realPaths.has(path),
      // games with a picture first; the others get their name tile
      covers: [...inIt.filter((g) => g.art?.cover), ...inIt.filter((g) => !g.art?.cover)].slice(0, 4),
    };
  }
  const rows = $derived.by(() => {
    const tops = folder ? [folder] : [...allPaths].filter((p) => !p.includes("/")).sort(byName);
    const out = tops.map((p) => ({
      title: folder ? p.split("/").at(-1) : p,
      path: p,
      games: shown.filter((g) => shownFolder(g) === p).sort(byGame),
      tiles: [...allPaths].filter((x) => parentOf(x) === p).sort(byName).map(tile),
    }));
    const loose = folder ? [] : shown.filter((g) => !shownFolder(g));
    if (loose.length) out.push({ title: "Other", path: "", games: loose.sort(byGame), tiles: [] });
    return out;
  });
  // a game, or a download from the file manager, held over a folder
  const isOver = (path) => {
    const o = drag.on ? drag.over : dropOver;
    return o?.path === path && o?.kind === view;
  };

  // a folder's menu, and naming one (new, or a new name)
  const online = $derived(status.shelf_online);
  let menu = $state(null); // { x, y, t: a tile }
  let naming = $state(null); // { parent, path (null: a new folder), value }
  let working = $state(false);
  function openMenu(e, t) {
    e.preventDefault();
    e.stopPropagation();
    if (me.guest) return;
    menu = { x: Math.min(e.clientX, innerWidth - 240), y: Math.min(e.clientY, innerHeight - 210), t };
  }
  function newFolder(parent) {
    menu = null;
    naming = { parent, path: null, value: "" };
  }
  function renameFolder(t) {
    menu = null;
    naming = { parent: parentOf(t.path), path: t.path, value: t.name };
  }
  async function saveName() {
    const n = naming;
    const name = n?.value.trim();
    if (!n || working) return;
    if (!name || (n.path !== null && name === n.path.split("/").at(-1))) {
      naming = null;
      return;
    }
    working = true;
    try {
      if (n.path === null) {
        const p = await api.folderMake(view, n.parent ? `${n.parent}/${name}` : name);
        naming = null;
        await onfolderschanged?.();
        onsay?.(`Made the folder ${shownPath(p)}. Drag games onto it to put them there.`);
      } else {
        const p = await api.folderRename(view, n.path, name);
        naming = null;
        await onfolderschanged?.();
        onfolderrenamed?.(view, n.path, p);
        onsay?.(`Renamed ${shownPath(n.path)} to ${shownPath(p)}`);
      }
    } catch (e) {
      onsay?.(String(e));
    } finally {
      working = false;
    }
  }
  let deleting = $state(null); // { kind, path }
  function removeFolder(t) {
    menu = null;
    deleting = { kind: view, path: t.path };
  }
  async function deleted(kind, path) {
    await onfolderschanged?.();
    onfolderdeleted?.(kind, path);
  }
  // a folder on the shelf without games (nor any that a search or a filter hides, or shown there softly)
  const hollow = (path) => !me.guest && realPaths.has(path) && !games.some((g) => g.kind === view && (within(realFolder(g), path) || within(shownFolder(g), path)));
  function focus(node) {
    node.focus();
    node.select();
  }

  // sections: by kind on the overview pages, by group (Sonic, Kirby, wii...) inside a kind;
  // a kind's own page goes by its folders (above)
  const sections = $derived.by(() => {
    if (foldering) return rows;
    const byKind = view === "all" || view === "pc";
    const map = new Map();
    for (const g of shown) {
      // a collection page: a game shows under each collection it's in
      const keys = view === "tags" ? (group ? [group] : g.tags) : [byKind ? g.kind_label : g.group || "Other"];
      for (const key of keys) {
        if (!map.has(key)) map.set(key, []);
        map.get(key).push(g);
      }
    }
    const keys = [...map.keys()];
    if (byKind) keys.sort((a, b) => order.indexOf(map.get(a)[0].kind) - order.indexOf(map.get(b)[0].kind));
    else keys.sort((a, b) => a.localeCompare(b));
    return keys.map((k) => ({ title: k, games: map.get(k).sort((a, b) => a.name.localeCompare(b.name) || (a.version ?? "").localeCompare(b.version ?? "", undefined, { numeric: true })) }));
  });

  const tileTitle = (t) =>
    `${shownPath(t.path)}: ${t.n} game${t.n === 1 ? "" : "s"}. ${me.guest ? (t.virtual ? "" : "Drop games here to show them in it, on this PC.") : t.virtual ? "Placed here softly." : "Drop games here to put them in; right-click for more."}`;

  function badge(g) {
    if (g.kind === "Steam") {
      const c = g.fresh_code;
      return { cls: c === "Same" ? "good" : c === "ShelfNewer" || c === "PcNewer" ? "warn" : "", text: g.fresh };
    }
    if (g.packed) return { cls: "warn", text: g.on_pc ? "packed, on PC" : "packed" };
    if (!g.playable) return { cls: "bad", text: g.kind === "Rom" ? "no game file" : g.program ? "only for Linux" : "no program" };
    if (g.on_pc) return { cls: "good", text: "on PC" };
    return null;
  }
</script>

<div class="page">
  <header>
    <h1>{group || folder.split("/").at(-1) || titles[view]}</h1>
    {#if group || filter || folder}
      <div class="chips">
        {#if folder}<button class="chip" onclick={() => onnav({ folder: "" })} title="Show all of {titles[view]}">{folder.replaceAll("/", " › ")} ✕</button>{/if}
        {#if group}<button class="chip" onclick={() => onnav({ group: "" })} title="Show all of {titles[view]}">{group} ✕</button>{/if}
        {#if filter}<button class="chip" onclick={() => onnav({ filter: "" })}>{filterLabel} ✕</button>{/if}
      </div>
    {/if}
    <div class="search">
      <span><Icon name="search" /></span>
      <input class="input" placeholder="Search games or groups" bind:value={search} />
    </div>
    <div class="actions">
      {#if !me.guest && foldered(view) && (folder ? roomInside(view, folder) : view !== "Rom")}
        <button class="btn" disabled={!online} onclick={() => newFolder(folder)}
          title={online ? (folder ? `A folder inside ${shownPath(folder)}` : "A folder on the shelf to keep games in") : "The shelf is offline"}><Icon name="folder" /> New folder</button>
      {/if}
      <button class="btn" disabled={running("read") || !status.shelf_online} onclick={() => api.refresh(false)} title="Look for new or changed games on the shelf"><Icon name="refresh" /> Read shelf</button>
      <button class="btn" disabled={running("art") || !status.shelf_online} onclick={() => api.refreshArt(false)} title="Copy artwork from the shelf and find missing covers on SteamGridDB"><Icon name="artwork" /> Artwork</button>
      {#if status.steam_running}
        <button class="btn primary" disabled={running("steam") || !status.shelf_online}
          onclick={() => (askRestart = true)}
          title="Steam rewrites its library when it quits, so it has to be closed while the library is updated. This quits Steam, updates, and starts it again.">
          <Icon name="update" /> Restart Steam &amp; update
        </button>
      {:else}
        <button class="btn primary" disabled={running("steam") || !status.shelf_online} onclick={() => api.syncSteam()}
          title="Add new shelf games to Steam, update changed ones, remove ones that left the shelf">
          <Icon name="update" /> Update Steam library
        </button>
      {/if}
    </div>
  </header>

  {#if !hasKey && !me.guest && (view === "all" || view !== "Steam")}
    <div class="hint">Covers for fan and non-Steam games come from SteamGridDB. Add your API key in <b>Settings</b>, or open a game and upload pictures yourself.</div>
  {/if}
  {#if unknown?.length && (view === "all" || view === "Rom")}
    <div class="hint">No emulator set for <b>{unknown.join(", ")}</b>: those folders are skipped (Settings → Emulators).</div>
  {/if}

  {#if layout === "shelves" && spotGame}
    <div class="spotlight">
      {#if spotGame.art.hero}<img class="sbg" src={spotGame.art.hero} alt="" />{:else if spotGame.art.cover}<img class="sbg blur" src={spotGame.art.cover} alt="" />{/if}
      <div class="sshade"></div>
      <div class="sbody">
        {#if spotGame.art.logo}<img class="slogo" src={spotGame.art.logo} alt={spotGame.name} />{:else}<h2>{spotGame.name}</h2>{/if}
        <div class="smeta">
          <span>{spotGame.kind_label}</span>{#if spotGame.group}<span>{spotGame.group}</span>{/if}
          {#if count(spotGame)}<span>{count(spotGame)} versions{spotGame.version ? ` · ${spotGame.version}` : ""}</span>{:else if spotGame.version}<span>{spotGame.version}</span>{/if}
          {#if spotGame.on_pc}<span class="good">On this PC</span>{/if}
        </div>
        <button class="btn primary" onclick={() => onopen(opens(spotGame))}>Open</button>
      </div>
    </div>
  {/if}

  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="scroll" class:shelves={layout === "shelves"} onkeydown={layout === "shelves" ? shelfKeys : undefined}>
    {#if loaded && games.length === 0}
      <div class="empty">
        <img src="/logo.svg" alt="" />
        <h2>Your shelf looks empty</h2>
        {#if me.guest}
          <p class="muted">Press <b>Read shelf</b> to look at it.</p>
        {:else}
          <p class="muted">Press <b>Read shelf</b> to look at it, or add your first game.</p>
          <button class="btn primary" onclick={onadd}>＋ Add game</button>
        {/if}
      </div>
    {:else if shown.length === 0 && loaded && view === "tags" && !group}
      <div class="empty">
        <h2>No collections yet</h2>
        <p class="muted">A collection groups games by name only: nothing moves on the shelf, and a game can be in several.
          Open a game and press <b>＋ Collection</b> under its name.{#if !me.guest} To move folders together instead, use <b>Move / Rename</b>.{/if}</p>
      </div>
    {:else if shown.length === 0 && loaded && !(foldering && rows.length)}
      <p class="muted none">No games match.</p>
    {/if}

    {#each sections as s (s.path ?? s.title)}
      {@const isRow = !!s.tiles && !!s.path}
      <section>
        <h3 data-folder={isRow ? s.path : undefined} data-kind={view} class:over={isRow && isOver(s.path)}
          oncontextmenu={isRow ? (e) => openMenu(e, tile(s.path)) : undefined}>
          {#if isRow && !folder}
            <button class="sect" onclick={() => onnav({ folder: s.path })} title="Open {s.title}{me.guest ? '. Drop games here to show them in it, on this PC' : '. Drop games here to put them in; right-click for more'}">{s.title}</button>
          {:else if !s.tiles && !group && view !== "all" && view !== "pc"}
            <button class="sect" onclick={() => onnav({ group: s.title })} title="Only {s.title}">{s.title}</button>
          {:else}{s.title}{/if}
          <span>{s.games.length + (s.tiles ?? []).reduce((n, t) => n + t.n, 0)}</span>
          {#if isRow && !me.guest && roomInside(view, s.path)}
            <button class="hnew" disabled={!online} onclick={() => newFolder(s.path)} title={online ? `A new folder in ${shownPath(s.path)}` : "The shelf is offline"}>＋ New folder</button>
          {/if}
          {#if isRow && hollow(s.path)}
            <button class="hnew hdel" disabled={!online} onclick={() => removeFolder({ path: s.path })}
              title={online ? `${shownPath(s.path)} has no games: take its folder off the shelf` : "The shelf is offline"}><Icon name="remove" /> Delete folder</button>
          {/if}
        </h3>
        {#if isRow && !s.games.length && !s.tiles.length}
          <p class="faint emptyrow">Nothing in it yet{#if !me.guest}: drag games onto it, or drop a download here{/if}.</p>
        {/if}
        {#if layout === "list"}
          <div class="list" class:bare={!s.games.length && !s.tiles?.length}>
            {#each s.tiles ?? [] as t (t.path)}
              <button class="row frow" class:over={isOver(t.path)} data-folder={t.virtual ? undefined : t.path} data-kind={view}
                onclick={() => onnav({ folder: t.path })} oncontextmenu={(e) => openMenu(e, t)} title={tileTitle(t)}>
                <span class="thumb fic"><Icon name="folder" /></span>
                <span class="rname">{t.name}</span>
                <span class="rcol">{t.n} game{t.n === 1 ? "" : "s"}</span>
                <span class="rcol"></span><span class="rcol"></span><span class="rcol num"></span><span class="rcol"></span>
              </button>
            {/each}
            {#each s.games as g (g.id)}
              {@const b = badge(g)}
              <button class="row" class:over={drag.on && drag.over?.game === g.id} data-game={g.id} data-kind={g.kind}
                onclick={() => onopen(opens(g))} onpointerdown={(e) => press(e, g)} ondragstart={(e) => e.preventDefault()}>
                <span class="thumb">{#if g.art.icon}<img src={g.art.icon} alt="" loading="lazy" />{:else if g.art.cover}<img src={g.art.thumb ?? g.art.cover} alt="" loading="lazy" />{/if}</span>
                <span class="rname">{g.name}{#if g.version}<span class="rver">{g.version}{count(g) ? ` · ${count(g)}` : ""}</span>{/if}</span>
                <span class="rcol">{g.group}</span>
                <span class="rcol">{g.kind_label}</span>
                <span class="rcol">{(g.tags ?? []).join(", ")}</span>
                <span class="rcol num">{g.size ? human(g.size) : ""}</span>
                <span class="rcol">{#if b}<span class="rbadge {b.cls}">{b.text}</span>{/if}</span>
              </button>
            {/each}
          </div>
        {:else if layout === "shelves"}
          <div class="shelf" class:bare={!s.games.length && !s.tiles?.length} style="--w:{zoom}px">
            {#each s.tiles ?? [] as t (t.path)}
              <button class="scard ftile" class:over={isOver(t.path)} data-folder={t.virtual ? undefined : t.path} data-kind={view}
                onclick={() => onnav({ folder: t.path })} oncontextmenu={(e) => openMenu(e, t)} title={tileTitle(t)}>
                <div class="art">{@render mosaic(t)}</div>
              </button>
            {/each}
            {#each s.games as g (g.id)}
              {@const b = badge(g)}
              <button class="scard" class:over={drag.on && drag.over?.game === g.id} data-game={g.id} data-kind={g.kind}
                onclick={() => onopen(opens(g))} onpointerdown={(e) => press(e, g)} ondragstart={(e) => e.preventDefault()} onmouseenter={() => (spot = g.id)} onfocus={() => (spot = g.id)} title={g.name}>
                <div class="art"><Cover game={g} />{#if b}<span class="badge {b.cls}">{b.text}</span>{/if}</div>
              </button>
            {/each}
          </div>
        {:else}
        <div class="grid" class:bare={!s.games.length && !s.tiles?.length} style="--w:{zoom}px">
            {#each s.tiles ?? [] as t (t.path)}
              <button class="card ftile" class:over={isOver(t.path)} data-folder={t.virtual ? undefined : t.path} data-kind={view}
                onclick={() => onnav({ folder: t.path })} oncontextmenu={(e) => openMenu(e, t)} title={tileTitle(t)}>
                <div class="art">{@render mosaic(t)}</div>
                <div class="title"><span class="fic"><Icon name="folder" /></span>{t.name}</div>
              </button>
            {/each}
            {#each s.games as g (g.id)}
              {@const b = badge(g)}
              <button class="card" class:soft={g.soft} class:over={drag.on && drag.over?.game === g.id} data-game={g.id} data-kind={g.kind} onclick={() => onopen(opens(g))} onpointerdown={(e) => press(e, g)} ondragstart={(e) => e.preventDefault()} title={g.soft ? `${g.name}: placed here softly, its folder is ${g.soft.group}/${g.soft.name}` : count(g) ? `${g.name}: ${count(g)} versions${g.version ? `, Play uses ${g.version}` : ""}` : g.name}>
                <div class="art">
                  <Cover game={g} />
                  {#if b}<span class="badge {b.cls}">{b.text}</span>{/if}
                  {#if count(g)}<span class="ver">{#if g.version}{g.version} <b>· {count(g)}</b>{:else}<b>{count(g)}</b> versions{/if}</span>{:else if g.version}<span class="ver">{g.version}</span>{/if}
                </div>
                <div class="title">{#if g.soft}<span class="softmark" title="Placed here softly">↗ </span>{/if}{g.name}</div>
                {#if search.trim() && !g.name.toLowerCase().includes(search.trim().toLowerCase())}
                  {@const hit = versionHit(g, search.trim().toLowerCase())}
                  {#if hit}<div class="hit" title="Found inside {g.name}: one of its versions">↳ {hit.label}</div>{/if}
                {/if}
              </button>
            {/each}
          </div>
        {/if}
      </section>
    {/each}
  </div>

  {#snippet mosaic(t)}
    <div class="mosaic">
      {#each [0, 1, 2, 3] as i}<span>{#if t.covers[i]}<Cover game={t.covers[i]} size="mini" />{/if}</span>{/each}
    </div>
    <span class="fcount"><Icon name="folder" /> {t.n}</span>
  {/snippet}


  <footer>
    <div class="footl">
      <span class="faint">{shown.length} games</span>
      <!-- the jobs panel made small: its line lives here, in the bar -->
      {#if jobsUi.min}<JobsLine {jobs} docked />{/if}
    </div>
    <div class="layouts" role="group" aria-label="Layout">
      {#each [["grid", "Grid"], ["list", "List"], ["shelves", "Shelves"]] as [id, label]}
        <button class:on={layout === id} onclick={() => setLayout(id)} title="{label} layout"><Icon name={id} /></button>
      {/each}
    </div>
    {#if layout !== "list"}
      <label class="zoom"><span>−</span><input type="range" min="100" max="300" value={zoom} oninput={(e) => setZoom(e.currentTarget.value)} /><span>+</span></label>
    {:else}<span></span>{/if}
  </footer>
</div>

<svelte:window onkeydown={(e) => { if (e.key === "Escape" && menu) menu = null; }} />

{#if menu}
  {@const m = menu}
  <div class="menuback" role="presentation" onclick={() => (menu = null)} oncontextmenu={(e) => { e.preventDefault(); menu = null; }}></div>
  <div class="fmenu" style="left:{m.x}px;top:{m.y}px">
    <button onclick={() => { menu = null; onnav({ folder: m.t.path }); }}>Open</button>
    {#if !m.t.virtual}
      <button disabled={!online} onclick={() => { menu = null; onaddinto?.(view, m.t.path); }}>Add a game here…</button>
      {#if roomInside(view, m.t.path)}<button disabled={!online} onclick={() => newFolder(m.t.path)}>New folder inside</button>{/if}
      {#if !isSystem(view, m.t.path)}
        <button disabled={!online} onclick={() => renameFolder(m.t)}>Rename…</button>
      {/if}
      <button class="del" disabled={!online || m.t.real > 0} onclick={() => removeFolder(m.t)}
        title={m.t.real > 0 ? "Move its games out first" : "Only a folder without games can be deleted"}>Delete{m.t.real > 0 ? ` (holds ${m.t.real})` : ""}</button>
      {#if isSystem(view, m.t.path)}
        <div class="mnote">A system's emulator is set in Settings › Emulators</div>
      {/if}
    {:else}
      <div class="mnote">Its games are only placed here softly</div>
    {/if}
    {#if !online}<div class="mnote">The shelf is offline</div>{/if}
  </div>
{/if}

{#if deleting}
  {#key deleting}<DeleteFolder {...deleting} onclose={() => (deleting = null)} ondone={deleted} onsay={(t) => onsay?.(t)} />{/key}
{/if}

{#if naming}
  <div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && !working && (naming = null)}>
    <div class="modal small">
      <header><h2>{naming.path === null ? (naming.parent ? `New folder in ${shownPath(naming.parent)}` : "New folder") : `Rename ${shownPath(naming.path)}`}</h2></header>
      <div class="body">
        <input class="input" use:focus bind:value={naming.value} placeholder="Folder name" disabled={working}
          onkeydown={(e) => { e.stopPropagation(); if (e.key === "Enter") saveName(); if (e.key === "Escape") naming = null; }} />
        {#if naming.path !== null}<p class="faint tip">Its games go along, with their saves, pictures, copies on this PC and Steam entries.</p>{/if}
      </div>
      <footer>
        <button class="btn" disabled={working} onclick={() => (naming = null)}>Cancel</button>
        <button class="btn primary" disabled={working || !naming.value.trim()} onclick={saveName}>{working ? "Saving…" : naming.path === null ? "Make it" : "Rename"}</button>
      </footer>
    </div>
  </div>
{/if}

{#if askRestart}
  <div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && (askRestart = false)}>
    <div class="modal small">
      <header><h2>Restart Steam?</h2></header>
      <div class="body">
        <p>Steam rewrites its library when it quits, so it has to be closed while the library is updated.</p>
        <p class="muted">Steam-Fan quits Steam, updates the library, and starts Steam again. A game that's running in Steam is closed too.</p>
      </div>
      <footer>
        <button class="btn" onclick={() => (askRestart = false)}>Cancel</button>
        <button class="btn primary" onclick={() => { askRestart = false; api.syncSteamRestart(); }}>Restart Steam &amp; update</button>
      </footer>
    </div>
  </div>
{/if}

<style>
  .small { width: min(480px, calc(100vw - 48px)); }
  .page { display: flex; flex-direction: column; height: 100%; }
  header { display: flex; align-items: center; gap: 16px; padding: 18px 28px 14px; }
  h1 { margin: 0; font-size: 22px; font-weight: 700; min-width: 150px; }
  .search { position: relative; flex: 1; max-width: 420px; }
  .search span { position: absolute; left: 12px; top: 50%; transform: translateY(-50%); color: var(--faint); font-size: 16px; }
  .search .input { padding-left: 34px; border-radius: 99px; }
  .actions { display: flex; gap: 8px; margin-left: auto; }
  .hint { margin: 0 28px 10px; padding: 9px 14px; border-radius: var(--r); background: rgba(var(--accent-rgb), .08); border: 1px solid rgba(var(--accent-rgb), .2); color: var(--muted); font-size: 13px; }
  .scroll { flex: 1; overflow: auto; padding: 4px 28px 30px; }
  section { margin-bottom: 26px; animation: rise .25s ease-out; }
  h3 { margin: 6px 0 12px; font-size: 13px; text-transform: uppercase; letter-spacing: 1px; color: var(--muted); font-weight: 600; }
  h3 span { color: var(--faint); margin-left: 6px; }
  .sect { all: unset; cursor: pointer; }
  .sect:hover { color: var(--text); text-decoration: underline; text-underline-offset: 3px; }
  .chips { display: flex; gap: 6px; }
  .chip { border: 1px solid rgba(var(--accent-rgb), .5); background: rgba(var(--accent-rgb), .12); color: var(--accent-text); border-radius: 99px; padding: 4px 10px; font-size: 12.5px; cursor: pointer; white-space: nowrap; flex-shrink: 0; }
  .chip:hover { background: rgba(var(--accent-rgb), .25); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, var(--w)); gap: 22px 20px; }
  /* cards out of view aren't drawn at all, which keeps scrolling smooth with hundreds of games */
  .card { content-visibility: auto; contain-intrinsic-size: auto var(--w) calc(var(--w) * 1.5 + 30px); }
  .card { display: flex; flex-direction: column; gap: 8px; padding: 0; border: 0; background: none; cursor: pointer; text-align: left; color: inherit; }
  .art { position: relative; border-radius: var(--r); transition: transform .18s ease, box-shadow .18s ease; box-shadow: 0 6px 16px rgba(0, 0, 0, .35); }
  .card:hover .art { transform: translateY(-4px) scale(1.02); box-shadow: 0 14px 30px rgba(0, 0, 0, .5), 0 0 0 2px var(--accent); }
  .card:focus-visible { outline: none; }
  .card:focus-visible .art { box-shadow: 0 0 0 3px var(--accent); }
  .title { font-size: 13px; font-weight: 500; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; color: var(--text); }
  .badge { position: absolute; top: 8px; left: 8px; font-size: 11px; font-weight: 600; padding: 3px 8px; border-radius: 99px; background: rgba(var(--bg-rgb), .82); backdrop-filter: blur(4px); border: 1px solid var(--line-2); color: var(--muted); }
  .ver { position: absolute; bottom: 8px; right: 8px; font-size: 11px; font-weight: 700; padding: 3px 8px; border-radius: 6px; background: rgba(var(--accent-rgb), .9); color: white; box-shadow: 0 2px 8px rgba(0,0,0,.4); }
  .badge.good { color: var(--good); border-color: rgba(var(--good-rgb), .4); }
  .badge.warn { color: var(--warn); border-color: rgba(var(--warn-rgb), .4); }
  .badge.bad { color: var(--bad); border-color: rgba(var(--bad-rgb), .4); }
  .empty { text-align: center; margin-top: 12vh; }
  .empty img { width: 110px; opacity: .9; }
  .none { padding: 20px 0; }
  footer { display: flex; align-items: center; justify-content: space-between; padding: 8px 28px; border-top: 1px solid var(--line); font-size: 12px; }
  .footl { display: flex; align-items: center; gap: 14px; min-width: 0; }
  .card.soft :global(.art) { outline: 2px dashed rgba(var(--accent-rgb), .55); outline-offset: 3px; }
  .softmark { color: var(--accent-text); }
  .hit { font-size: 11.5px; color: var(--accent-text); margin-top: 2px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .layouts { display: inline-flex; gap: 2px; margin-left: auto; margin-right: 14px; }
  .layouts button { border: 0; background: none; color: var(--faint); padding: 4px 7px; border-radius: 6px; cursor: pointer; font-size: 14px; }
  .layouts button:hover { color: var(--text); background: var(--panel); }
  .layouts button.on { color: var(--accent); background: rgba(var(--accent-rgb), .14); }
  /* list */
  .list { display: grid; border: 1px solid var(--line); border-radius: var(--r); overflow: hidden; }
  .row { display: grid; grid-template-columns: 34px minmax(200px, 2.2fr) 1.2fr 1fr 1fr 80px 110px; align-items: center; gap: 12px; padding: 6px 12px; border: 0; border-top: 1px solid var(--line); background: var(--panel); color: var(--text); cursor: pointer; text-align: left; font-size: 13px; content-visibility: auto; contain-intrinsic-size: auto 42px; }
  .row:first-child { border-top: 0; }
  .row:nth-child(even) { background: var(--bg-2); }
  .row:hover, .row:focus-visible { background: rgba(var(--accent-rgb), .14); outline: none; }
  .thumb { width: 28px; height: 28px; display: grid; place-items: center; }
  .thumb img { max-width: 28px; max-height: 28px; border-radius: 4px; object-fit: cover; }
  .rname { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .rver { margin-left: 8px; font-size: 11px; font-weight: 600; color: var(--accent-text); background: rgba(var(--accent-rgb), .15); padding: 1px 6px; border-radius: 5px; }
  .rcol { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .rcol.num { text-align: right; font-variant-numeric: tabular-nums; }
  .rbadge { font-size: 11.5px; font-weight: 600; }
  .rbadge.good { color: var(--good); } .rbadge.warn { color: var(--warn); } .rbadge.bad { color: var(--bad); }
  /* shelves */
  .spotlight { position: relative; height: 30vh; min-height: 180px; max-height: 340px; margin: 0 28px 14px; border-radius: var(--radius); overflow: hidden; background: var(--panel); flex: none; }
  .sbg { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  .sbg.blur { filter: blur(28px) saturate(1.3); transform: scale(1.2); opacity: .7; }
  .sshade { position: absolute; inset: 0; background: linear-gradient(90deg, rgba(var(--bg-rgb), .92) 0%, rgba(var(--bg-rgb), .55) 45%, transparent 80%); }
  .sbody { position: relative; height: 100%; display: flex; flex-direction: column; justify-content: flex-end; gap: 12px; padding: 24px 28px; max-width: 560px; }
  .sbody h2 { margin: 0; font-size: 30px; }
  .slogo { max-width: 340px; max-height: 120px; object-fit: contain; object-position: left bottom; filter: drop-shadow(0 4px 14px rgba(0,0,0,.6)); }
  .smeta { display: flex; flex-wrap: wrap; gap: 6px 14px; color: var(--muted); font-size: 13px; }
  .smeta .good { color: var(--good); }
  .sbody .btn { justify-self: start; width: max-content; }
  .shelf { display: flex; gap: 16px; overflow-x: auto; overflow-y: hidden; padding: 14px 10px 20px; scroll-snap-type: x proximity; scrollbar-width: thin; }
  .scard { flex: none; width: var(--w); padding: 0; border: 0; background: none; cursor: pointer; scroll-snap-align: start; content-visibility: auto; contain-intrinsic-size: var(--w) calc(var(--w) * 1.5); }
  .scard .art { transition: transform .18s ease, box-shadow .18s ease; }
  .scard:hover .art, .scard:focus-visible .art { transform: scale(1.05); box-shadow: 0 14px 30px rgba(0, 0, 0, .55), 0 0 0 3px var(--accent); }
  .scard:focus-visible { outline: none; }
  .zoom { display: flex; align-items: center; gap: 8px; color: var(--faint); }
  /* folders */
  .mosaic { display: grid; grid-template-columns: 1fr 1fr; grid-template-rows: 1fr 1fr; gap: 4px; aspect-ratio: 2 / 3; padding: 7px; border-radius: var(--r); background: linear-gradient(160deg, var(--panel), var(--bg-2)); border: 1px solid var(--line-2); box-sizing: border-box; }
  .mosaic span { border-radius: 5px; overflow: hidden; background: rgba(var(--accent-rgb), .06); min-height: 0; }
  .mosaic :global(.mini) { height: 100%; border-radius: 0; }
  .fcount { position: absolute; bottom: 8px; right: 8px; display: inline-flex; gap: 5px; align-items: center; font-size: 11.5px; font-weight: 700; padding: 3px 8px; border-radius: 6px; background: rgba(var(--bg-rgb), .85); border: 1px solid var(--line-2); color: var(--text); }
  .fic { color: var(--accent-text); margin-right: 5px; }
  .ftile .title { font-weight: 600; }
  .card.over .art, .scard.over .art { transform: scale(1.04); box-shadow: 0 0 0 3px var(--accent), 0 14px 30px rgba(0, 0, 0, .5); }
  .row.over, .frow.over { background: rgba(var(--accent-rgb), .3); outline: 2px dashed var(--accent); outline-offset: -2px; }
  h3.over { color: var(--text); outline: 2px dashed var(--accent); outline-offset: 4px; border-radius: 6px; }
  .hnew { all: unset; margin-left: 6px; font-size: 11px; letter-spacing: .3px; text-transform: none; color: var(--faint); padding: 2px 8px; border-radius: 6px; border: 1px dashed transparent; cursor: pointer; opacity: .7; }
  h3:hover .hnew { opacity: 1; border-color: var(--line-2); }
  .hnew:hover:not(:disabled) { color: var(--accent-text); border-color: var(--accent); }
  .hdel { opacity: 1; border: 1px solid var(--line-2); color: var(--muted); }
  .hdel:hover:not(:disabled) { color: var(--bad); border-color: var(--bad); }
  .hnew:disabled { opacity: .35; cursor: default; }
  .emptyrow { margin: -4px 0 10px; font-size: 12.5px; }
  .list.bare, .shelf.bare, .grid.bare { display: none; }
  .menuback { position: fixed; inset: 0; z-index: 70; }
  .fmenu { position: fixed; z-index: 71; min-width: 210px; padding: 5px; border-radius: var(--r); background: var(--panel); border: 1px solid var(--line-2); box-shadow: 0 12px 34px rgba(0, 0, 0, .5); display: flex; flex-direction: column; }
  .fmenu button { all: unset; padding: 7px 12px; border-radius: 6px; cursor: pointer; font-size: 13px; color: var(--text); }
  .fmenu button:hover:not(:disabled) { background: rgba(var(--accent-rgb), .18); }
  .fmenu button:disabled { opacity: .45; cursor: default; }
  .fmenu .del { color: var(--bad); }
  .mnote { padding: 6px 12px; font-size: 11.5px; color: var(--faint); }
  .tip { font-size: 12px; margin-top: 10px; }
  .zoom input { accent-color: var(--accent); width: 140px; }
</style>
