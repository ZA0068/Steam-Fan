<script>
  import Icon from "./Icon.svelte";
  import DeleteFolder from "./DeleteFolder.svelte";
  import { api } from "./api.js";
  import { me } from "./me.svelte.js";
  import { drag } from "./drag.svelte.js";
  import { realFolder, shownFolder, shownPath, foldered, maxParts, parentOf, roomInside, isSystem } from "./folders.js";
  let {
    games, folders = [], view, folder = "", page, status, shelf, dropOver = null,
    onview, onfolder, onsettings, onadd, onaddinto, oncheck, onchanged, onrenamed, ondeleted, onsay,
  } = $props();
  // "Check now": the shelf is asked right away instead of at its next time
  let checking = $state(false);
  async function check() {
    checking = true;
    try {
      await oncheck();
    } finally {
      checking = false;
    }
  }

  const count = (f) => games.filter(f).length;
  const items = $derived([
    { id: "all", label: "Library", icon: "library", n: games.length },
    { id: "pc", label: "On this PC", icon: "pc", n: count((g) => g.on_pc) },
    { id: "tags", label: "Collections", icon: "tags", n: count((g) => g.tags?.length) },
    null,
    { id: "Fan", label: "Fan games", icon: "fan", n: count((g) => g.kind === "Fan") },
    { id: "NonSteam", label: "Non-Steam games", icon: "nonsteam", n: count((g) => g.kind === "NonSteam") },
    { id: "Recomp", label: "Recomps", icon: "recomp", n: count((g) => g.kind === "Recomp") },
    { id: "Rom", label: "Emulator games", icon: "rom", n: count((g) => g.kind === "Rom") },
    { id: "Steam", label: "Steam archive", icon: "steam", n: count((g) => g.kind === "Steam") },
    // (guests don't see Steam games, unless that's turned on)
  ].filter((it) => !(me.guest && it?.id === "Steam" && !it.n)));

  // ---------------------------------------------------------------- folders
  // which parts of the tree are open ("Fan", "Fan|Sonic"), kept on this PC
  let open = $state(new Set((() => { try { return JSON.parse(localStorage.getItem("folders-open")) ?? ["Fan"]; } catch { return ["Fan"]; } })()));
  function setOpen(key, on) {
    if (open.has(key) === on) return;
    const s = new Set(open);
    on ? s.add(key) : s.delete(key);
    open = s;
    try { localStorage.setItem("folders-open", JSON.stringify([...s])); } catch {}
  }
  const toggle = (key) => setOpen(key, !open.has(key));

  // every folder by kind, the ones inside it, how many games each shows, and how many are really in it
  // (emulator games: the systems, and the folders inside them)
  const tree = $derived.by(() => {
    const paths = { Fan: new Set(), NonSteam: new Set(), Recomp: new Set(), Rom: new Set() };
    for (const f of folders ?? []) paths[f.kind]?.add(f.path);
    const shown = new Map(), real = new Map();
    const tally = (m, kind, f) => {
      const parts = f.split("/");
      for (let i = 1; i <= Math.min(parts.length, maxParts(kind)); i++) {
        const k = `${kind}|${parts.slice(0, i).join("/")}`;
        m.set(k, (m.get(k) ?? 0) + 1);
      }
    };
    for (const g of games) {
      if (!foldered(g.kind)) continue;
      const r = realFolder(g);
      if (r) {
        const parts = r.split("/");
        for (let i = 1; i <= Math.min(parts.length, maxParts(g.kind)); i++) paths[g.kind].add(parts.slice(0, i).join("/"));
        tally(real, g.kind, r);
      }
      if (shownFolder(g)) tally(shown, g.kind, shownFolder(g));
    }
    const byName = (a, b) => a.localeCompare(b, undefined, { sensitivity: "base", numeric: true });
    const build = (kind, path) => ({
      path,
      name: path.split("/").at(-1),
      n: shown.get(`${kind}|${path}`) ?? 0,
      real: real.get(`${kind}|${path}`) ?? 0,
      subs: [...paths[kind]].filter((x) => parentOf(x) === path).sort(byName).map((x) => build(kind, x)),
    });
    const out = {};
    for (const kind of ["Fan", "NonSteam", "Recomp", "Rom"]) {
      out[kind] = [...paths[kind]].filter((p) => !p.includes("/")).sort(byName).map((p) => build(kind, p));
    }
    return out;
  });

  // a game or a download held over the sidebar: the folder under it
  const over = $derived(drag.on ? drag.over : dropOver);
  const dropping = $derived(drag.on || !!dropOver);
  const shows = (kind) => open.has(kind) || dropping || edit?.kind === kind;
  // held over a closed folder for a moment: it opens
  $effect(() => {
    const o = over;
    if (!o?.path) return;
    const key = `${o.kind}|${o.path}`;
    const t = setTimeout(() => setOpen(key, true), 700);
    return () => clearTimeout(t);
  });

  const online = $derived(status.shelf_online);
  let menu = $state(null); // { x, y, kind, f (null: the kind itself) }
  let edit = $state(null); // { kind, parent, path (null: a new folder), value }
  let working = $state(false);

  function openMenu(e, kind, f) {
    e.preventDefault();
    if (me.guest) return;
    menu = { x: Math.min(e.clientX, innerWidth - 220), y: Math.min(e.clientY, innerHeight - 170), kind, f };
  }
  function startNew(kind, parent = "") {
    menu = null;
    setOpen(kind, true);
    if (parent) setOpen(`${kind}|${parent}`, true);
    edit = { kind, parent, path: null, value: "" };
  }
  function startRename(kind, f) {
    menu = null;
    edit = { kind, parent: f.path.includes("/") ? f.path.slice(0, f.path.lastIndexOf("/")) : "", path: f.path, value: f.name };
  }
  async function save() {
    const e = edit;
    if (!e || working) return;
    const name = e.value.trim();
    if (!name || (e.path !== null && name === e.path.split("/").at(-1))) {
      edit = null;
      return;
    }
    working = true;
    try {
      if (e.path === null) {
        const p = await api.folderMake(e.kind, e.parent ? `${e.parent}/${name}` : name);
        edit = null;
        await onchanged();
        onsay(`Made the folder ${shownPath(p)}. Drag games onto it to put them there.`);
      } else {
        const p = await api.folderRename(e.kind, e.path, name);
        edit = null;
        await onchanged();
        onrenamed(e.kind, e.path, p);
        onsay(`Renamed ${shownPath(e.path)} to ${shownPath(p)}`);
      }
    } catch (err) {
      onsay(String(err));
    } finally {
      working = false;
    }
  }
  function keys(e) {
    e.stopPropagation();
    if (e.key === "Enter") save();
    if (e.key === "Escape") edit = null;
  }
  let deleting = $state(null); // { kind, path }
  function remove(kind, f) {
    menu = null;
    deleting = { kind, path: f.path };
  }
  async function deleted(kind, path) {
    await onchanged();
    ondeleted(kind, path);
  }
  function focus(node) {
    node.focus();
    node.select();
  }
</script>

<svelte:window onkeydown={(e) => { if (e.key === "Escape" && menu) menu = null; }} />

<aside>
  <div class="brand">
    <img src="/logo.svg" alt="" />
    <div>
      <strong>Steam-Fan</strong>
      <small>{me.guest ? "guest of this shelf" : "shelf · box · Steam"}</small>
    </div>
  </div>

  {#if !me.guest}<button class="btn primary add" onclick={onadd} title="Add game"><Icon name="add" /><span class="addLabel">Add game</span></button>{/if}

  <nav>
    {#each items as it}
      {#if it}
        {@const tk = foldered(it.id) ? it.id : null}
        <div class="krow">
          <button class="item" class:on={page === "library" && view === it.id && !(tk && folder)} onclick={() => onview(it.id)}
            oncontextmenu={tk && tk !== "Rom" ? (e) => openMenu(e, tk, null) : undefined} title="{it.label} ({it.n}){tk && tk !== 'Rom' && !me.guest ? '. Right-click: new folder' : ''}">
            <span class="ic"><Icon name={it.icon} /></span>
            <span class="label">{it.label}</span>
            <span class="n">{it.n}</span>
          </button>
          {#if tk && tree[tk].length}
            <button class="tw ktw" onclick={() => toggle(tk)} title={open.has(tk) ? "Hide its folders" : "Show its folders"}>{shows(tk) ? "▾" : "▸"}</button>
          {/if}
        </div>
        {#if tk && shows(tk)}
          <div class="tree">
            {#each tree[tk] as f (f.path)}{@render branch(tk, f, 1)}{/each}
            {#if edit && edit.kind === tk && edit.path === null && !edit.parent}{@render newRow(1)}{/if}
            {#if !dropping && tk !== "Rom" && !me.guest}
              <button class="fold d1 newf" disabled={!online} onclick={() => startNew(tk)} title={online ? "A folder on the shelf to keep games in" : "The shelf is offline"}>＋ New folder</button>
            {/if}
          </div>
        {/if}
      {:else}
        <div class="sep"></div>
      {/if}
    {/each}
  </nav>

  {#snippet branch(kind, f, depth)}
    {@render node(kind, f, depth)}
    {#if open.has(`${kind}|${f.path}`) || (edit?.kind === kind && edit.parent === f.path)}
      {#each f.subs as x (x.path)}{@render branch(kind, x, depth + 1)}{/each}
      {#if edit && edit.kind === kind && edit.path === null && edit.parent === f.path}{@render newRow(depth + 1)}{/if}
    {/if}
  {/snippet}

  {#snippet node(kind, f, depth)}
    {#if edit && edit.kind === kind && edit.path === f.path}
      <div class="fold d{depth}"><span class="tw"></span><input class="input fin" use:focus bind:value={edit.value} onkeydown={keys} onblur={save} disabled={working} /></div>
    {:else}
      <div class="fold d{depth}" class:on={page === "library" && view === kind && folder === f.path} class:over={over && over.kind === kind && over.path === f.path} data-folder={f.path} data-kind={kind}>
        {#if f.subs?.length}
          <button class="tw" onclick={() => toggle(`${kind}|${f.path}`)} title={open.has(`${kind}|${f.path}`) ? "Hide the folders inside" : "Show the folders inside"}>{open.has(`${kind}|${f.path}`) ? "▾" : "▸"}</button>
        {:else}<span class="tw"></span>{/if}
        <button class="fname" onclick={() => onfolder(kind, f.path)} oncontextmenu={(e) => openMenu(e, kind, f)}
          title="{shownPath(f.path)}: {f.n} game{f.n === 1 ? '' : 's'}{me.guest ? '. Drop a game here to show it in there, on this PC' : '. Drop a game or a download here to put it in; right-click for more'}">
          <span class="fic"><Icon name="folder" /></span><span class="label">{f.name}</span><span class="n">{f.n}</span>
        </button>
      </div>
    {/if}
  {/snippet}

  {#snippet newRow(depth)}
    <div class="fold d{depth}"><span class="tw"></span><input class="input fin" use:focus bind:value={edit.value} onkeydown={keys} onblur={save} disabled={working} placeholder="Folder name" /></div>
  {/snippet}

  {#if menu}
    <div class="menuback" role="presentation" onclick={() => (menu = null)} oncontextmenu={(e) => { e.preventDefault(); menu = null; }}></div>
    <div class="menu" style="left:{menu.x}px;top:{menu.y}px">
      {#if !menu.f}
        <button disabled={!online} onclick={() => startNew(menu.kind)}>New folder</button>
      {:else}
        {@const m = menu}
        <button disabled={!online} onclick={() => { const { kind, f } = m; menu = null; onaddinto(kind, f.path); }}>Add a game here…</button>
        {#if roomInside(m.kind, m.f.path)}<button disabled={!online} onclick={() => startNew(m.kind, m.f.path)}>New folder inside</button>{/if}
        {#if !isSystem(m.kind, m.f.path)}
          <button disabled={!online} onclick={() => startRename(m.kind, m.f)}>Rename</button>
        {/if}
        <button class="del" disabled={!online || m.f.real > 0} onclick={() => remove(m.kind, m.f)}
          title={m.f.real > 0 ? "Move its games out first" : "Only a folder without games can be deleted"}>Delete{m.f.real > 0 ? ` (holds ${m.f.real})` : ""}</button>
        {#if isSystem(m.kind, m.f.path)}
          <div class="mnote">A system's emulator is set in Settings › Emulators</div>
        {/if}
      {/if}
      {#if !online}<div class="mnote">The shelf is offline</div>{/if}
    </div>
  {/if}

  {#if deleting}
    {#key deleting}<DeleteFolder {...deleting} onclose={() => (deleting = null)} ondone={deleted} {onsay} />{/key}
  {/if}

  <div class="foot">
    <div class="state" title="Shelf {status.shelf_online ? 'online' : 'offline'}: {status.via ?? shelf}.{status.shelf_online ? '' : ' Steam-Fan looks again now and then (less often the longer it is away); changes made meanwhile are kept on this PC and sent when it is back.'}">
      <span class="dot" class:good={status.shelf_online} class:bad={!status.shelf_online}></span>
      <span>Shelf {status.shelf_online ? "online" : "offline"}</span>
      {#if !status.shelf_online}<button class="check" disabled={checking} onclick={check} title="Look for the shelf now">{checking ? "Looking…" : "Check now"}</button>{/if}
    </div>
    {#if status.pending}
      <div class="state" title="Changed on this PC while the shelf was away (text, pictures, screenshots, the version Play uses). They go to the shelf when it's back.">
        <span class="dot warn"></span>
        <span>{status.pending} change{status.pending === 1 ? "" : "s"} wait for the shelf</span>
      </div>
    {/if}
    <div class="state" title="Steam {status.steam_running ? 'running' : 'closed'}">
      <span class="dot" class:blue={status.steam_running}></span>
      <span>Steam {status.steam_running ? "running" : "closed"}</span>
    </div>
    <button class="item" class:on={page === "settings"} onclick={onsettings} title="Settings">
      <span class="ic"><Icon name="settings" /></span><span class="label">Settings</span>
    </button>
  </div>
</aside>

<style>
  aside { display: flex; flex-direction: column; gap: 14px; padding: 18px 12px 14px; background: linear-gradient(180deg, var(--sidebar), var(--bg)); border-right: 1px solid var(--line); min-height: 0; }
  .brand { display: flex; align-items: center; gap: 10px; padding: 2px 8px 6px; }
  .brand img { width: 40px; height: 40px; }
  .brand strong { display: block; font-size: 16px; letter-spacing: .2px; }
  .brand small { color: var(--faint); font-size: 11.5px; }
  .add { justify-content: center; margin: 0 4px; }
  nav { display: flex; flex-direction: column; gap: 2px; overflow: auto; flex: 1; }
  .item { display: flex; align-items: center; gap: 10px; width: 100%; padding: 9px 10px; border: 0; border-radius: var(--r); background: transparent; color: var(--muted); cursor: pointer; text-align: left; transition: background .12s, color .12s; }
  .item:hover { background: var(--panel); color: var(--text); }
  .item.on { background: linear-gradient(90deg, rgba(var(--accent-rgb), .22), rgba(var(--accent-rgb), .06)); color: var(--text); box-shadow: inset 2px 0 0 var(--accent); }
  .ic { width: 18px; text-align: center; opacity: .85; }
  .label { flex: 1; }
  .n { font-size: 12px; color: var(--faint); background: var(--bg-2); padding: 1px 7px; border-radius: 99px; }
  .on .n { color: var(--text); background: rgba(var(--accent-rgb), .25); }
  .sep { height: 1px; background: var(--line); margin: 8px 6px; }
  /* folders */
  .krow { display: flex; align-items: center; }
  .krow .item { flex: 1; min-width: 0; }
  .ktw { width: 22px; align-self: stretch; border-radius: var(--r); }
  .ktw:hover { background: var(--panel); }
  .tree { display: flex; flex-direction: column; gap: 1px; margin: 1px 0 4px; }
  .fold { display: flex; align-items: center; border-radius: var(--r); min-width: 0; }
  .fold.d1 { padding-left: 14px; }
  .fold.d2 { padding-left: 30px; }
  .fold.d3 { padding-left: 46px; }
  .tw { width: 16px; flex: none; border: 0; background: transparent; color: var(--faint); font-size: 10px; padding: 0; cursor: pointer; line-height: 1; }
  .tw:hover { color: var(--text); }
  span.tw { cursor: default; }
  .fname { display: flex; align-items: center; gap: 8px; flex: 1; min-width: 0; padding: 5px 8px; border: 0; border-radius: var(--r); background: transparent; color: var(--muted); cursor: pointer; text-align: left; font-size: 13px; }
  .fname .label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .fname:hover { background: var(--panel); color: var(--text); }
  .fic { opacity: .7; font-size: 12px; display: inline-flex; }
  .fold.on .fname { background: linear-gradient(90deg, rgba(var(--accent-rgb), .22), rgba(var(--accent-rgb), .06)); color: var(--text); box-shadow: inset 2px 0 0 var(--accent); }
  .fold.on .n { color: var(--text); background: rgba(var(--accent-rgb), .25); }
  .fold.over .fname { background: rgba(var(--accent-rgb), .3); color: var(--text); outline: 2px dashed var(--accent); outline-offset: -2px; }
  .newf { border: 0; background: transparent; color: var(--faint); font-size: 12.5px; padding: 5px 8px 5px 30px; cursor: pointer; text-align: left; border-radius: var(--r); }
  .newf:hover:not(:disabled) { color: var(--text); background: var(--panel); }
  .newf:disabled { opacity: .5; cursor: default; }
  .fin { flex: 1; min-width: 0; padding: 4px 8px; font-size: 13px; }
  .menuback { position: fixed; inset: 0; z-index: 80; }
  .menu { position: fixed; z-index: 81; min-width: 200px; padding: 5px; display: flex; flex-direction: column; background: var(--panel); border: 1px solid var(--line); border-radius: var(--r); box-shadow: 0 10px 30px rgba(0, 0, 0, .45); }
  .menu button { border: 0; background: transparent; color: var(--text); text-align: left; padding: 7px 10px; border-radius: calc(var(--r) - 2px); cursor: pointer; font-size: 13px; }
  .menu button:hover:not(:disabled) { background: rgba(var(--accent-rgb), .18); }
  .menu button:disabled { color: var(--faint); cursor: default; }
  .menu .del:not(:disabled) { color: var(--bad, #ff6b6b); }
  .mnote { font-size: 11.5px; color: var(--faint); padding: 4px 10px 2px; }
  .foot { display: flex; flex-direction: column; gap: 6px; border-top: 1px solid var(--line); padding-top: 12px; }
  .state { display: flex; align-items: center; gap: 8px; font-size: 12.5px; color: var(--muted); padding: 2px 10px; }
  .check { margin-left: auto; padding: 1px 8px; border: 1px solid var(--line); border-radius: 99px; background: transparent; color: var(--muted); font-size: 11.5px; cursor: pointer; }
  .check:hover:not(:disabled) { color: var(--text); background: var(--panel); }
  .check:disabled { opacity: .7; cursor: default; }
  :global(html.side-right) aside { border-right: 0; border-left: 1px solid var(--line); }
  :global(html.side-right) .item.on { box-shadow: inset -2px 0 0 var(--accent); }
  /* icons only */
  :global(html.side-icons) aside { padding: 18px 8px 14px; align-items: stretch; }
  :global(html.side-icons) .check { display: none; }
  :global(html.side-icons) .brand > div, :global(html.side-icons) .label, :global(html.side-icons) .n, :global(html.side-icons) .state span:not(.dot) { display: none; }
  :global(html.side-icons) .brand { justify-content: center; padding: 2px 0 6px; }
  :global(html.side-icons) .brand img { width: 34px; height: 34px; }
  :global(html.side-icons) .item { justify-content: center; padding: 10px 0; }
  :global(html.side-icons) .ic { width: auto; font-size: 17px; }
  :global(html.side-icons) .state { justify-content: center; padding: 4px 0; }
  :global(html.side-icons) .add { padding: 9px 0; margin: 0; font-size: 16px; }
  :global(html.side-icons) .addLabel { display: none; }
  :global(html.side-icons) .tree, :global(html.side-icons) .ktw { display: none; }
  :global(html.side-right) .fold.on .fname { box-shadow: inset -2px 0 0 var(--accent); }
</style>
