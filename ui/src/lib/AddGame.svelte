<script>
  import { onMount } from "svelte";
  import { api, pickFile, human } from "./api.js";

  // paths: the files or folders to add (several at once: each a game, or each a version of one game)
  // into: a folder they go into ({ kind, path }), when dropped on one or added from one
  let { paths = [], games = [], into = null, online, onclose, ondroptarget } = $props();

  // each file or folder: what inspect found, and the name and version it gets
  let items = $state([]);
  let kind = $state("Fan");
  let group = $state("");
  let groups = $state({});
  let error = $state("");
  let sending = $state(false);
  // several files: versions of one game (named `common`), or games of their own
  let together = $state(false);
  let common = $state("");
  let chose = false; // picked by hand: no more guessing
  let decided = false; // kind and group come from the first file found
  let likely = $state([]); // folders it may belong in, the likeliest first
  let placed = $state(""); // the folder that was picked by itself

  const kinds = [
    { id: "Fan", label: "Fan game", key: "fan", help: "Made by fans: Sonic, Mario, Kirby…" },
    { id: "NonSteam", label: "Non-Steam game", key: "nonsteam", help: "Demos, indie and other PC games" },
    { id: "Recomp", label: "Recomp", key: "recomp", help: "A console game made into a PC program" },
    { id: "Rom", label: "Emulator game", key: "rom", help: "A game for Wii, Wii U, Switch…" },
  ];
  const suggestions = $derived.by(() => {
    const all = groups[kinds.find((k) => k.id === kind)?.key] ?? [];
    return kind === ready[0]?.found.kind ? [...new Set([...likely, ...all])] : all;
  });
  // games already in the chosen group (right in it, not in a folder inside it)
  const inGroup = $derived(
    games.filter((g) => {
      if (g.kind !== kind || kind === "Rom") return false;
      const rel = g.id.slice(g.id.indexOf(":") + 1);
      return rel.slice(0, rel.lastIndexOf("/")) === group.trim();
    }),
  );
  const titles = $derived([...new Set(inGroup.map((g) => g.name))].sort((a, b) => a.localeCompare(b)));
  const one = $derived(items.length === 1 ? items[0] : null);
  const ready = $derived(items.filter((i) => i.found));
  const looking = $derived(items.some((i) => i.looking));
  const several = $derived(items.length > 1);
  const asVersions = $derived(several && together && kind !== "Rom");
  const folder = { Fan: "fangames", NonSteam: "nonsteam", Recomp: "recomps", Rom: "roms" };

  const nameOf = (it) => (asVersions ? common : it.name).trim();
  // one file may have a version; several have one only as versions of one game
  const versionOf = (it) => (kind === "Rom" || (several && !asVersions) ? "" : it.version.trim());
  const target = (it) =>
    kind === "Rom" ? `roms/${group.trim() || "…"}/${nameOf(it) || "…"}`
      : [folder[kind], group.trim() || "…", nameOf(it) || "…", versionOf(it)].filter(Boolean).join("/");

  // on the shelf already under this name: its versions' folders, or [""] for a game without versions
  function existing(n) {
    const g = inGroup.find((x) => x.name === n);
    if (!g) return null;
    const vs = (g.versions ?? []).filter((v) => v.folder && !v.soft).map((v) => v.folder);
    return vs.length ? vs : [""];
  }
  // why a file can't be added as it is ("" when it can)
  function problem(it) {
    if (!it.found) return "";
    const n = nameOf(it), v = versionOf(it);
    if (!n) return asVersions ? "" : "give it a name";
    if (asVersions && !v) return "give it a version";
    if (ready.some((o) => o !== it && ready.indexOf(o) < ready.indexOf(it) && nameOf(o) === n && versionOf(o) === v)) return "it's in this list twice";
    const there = existing(n);
    if (!there) return "";
    if (there.includes(v)) return v ? `${n} ${v} is on the shelf already` : `${n} is on the shelf already: give it a version, or another name`;
    if (v && there.includes("")) return `${n} is on the shelf without a version: give it one first (Move / Rename), then add this beside it`;
    return "";
  }
  const problems = $derived(ready.map(problem));
  const canAdd = $derived(online && !sending && !looking && group.trim() && ready.length > 0 && ready.every((it, i) => nameOf(it) && !problems[i]));

  // "Sonic Mugen V2" → Sonic Mugen + V2; "BJUS-1.0.9" → BJUS + 1.0.9
  function split(n) {
    const m = n.match(/^(.+?)[\s._-]+((?:v|ver\.?|version)\s*\d[\w.]*|\d+(?:\.\d+)+\w*)$/i);
    return m ? { base: m[1].trim(), version: m[2] } : { base: n, version: "" };
  }
  // several files whose names say they're versions of one game: added as that
  function guess() {
    if (chose || ready.length < 2 || kind === "Rom") return;
    const s = ready.map((it) => split(it.found.name));
    if (s.every((x) => x.version && x.base.toLowerCase() === s[0].base.toLowerCase())) {
      together = true;
      common = existing(s[0].base) ? s[0].base : (titles.find((t) => t.toLowerCase() === s[0].base.toLowerCase()) ?? s[0].base);
      ready.forEach((it, i) => (it.version ||= s[i].version));
    } else {
      together = false;
    }
  }

  async function inspect(it) {
    try {
      const f = await api.importInspect(it.source);
      it.found = f;
      it.name = f.name;
      if (!decided) {
        decided = true;
        kind = f.kind;
        // where games like it are on the shelf; when that isn't clear it's asked (the likely ones first)
        likely = f.belongs?.likely ?? [];
        group = f.belongs ? (f.belongs.sure ? f.belongs.group : "") : f.kind === "Rom" ? f.system : "";
        placed = group;
        // a game for the folder it was dropped on (an emulator game only to a folder of its own system)
        if (into && f.kind !== "Rom" && into.kind !== "Rom") {
          kind = into.kind;
          group = into.path;
        } else if (into && f.kind === "Rom" && into.kind === "Rom" && (!f.system || into.path.split("/")[0].toLowerCase() === f.system.toLowerCase())) {
          group = into.path;
        }
      }
      guess();
    } catch (e) {
      it.error = String(e);
    } finally {
      it.looking = false;
    }
  }

  async function addPaths(ps) {
    error = "";
    const fresh = (Array.isArray(ps) ? ps : [ps]).filter((p) => p && !items.some((i) => i.source === p));
    for (const p of fresh) items.push({ source: p, found: null, name: "", version: "", password: "", error: "", looking: true });
    // one after another (they may be big), while the window stays usable
    for (const p of fresh) {
      const it = items.find((i) => i.source === p);
      if (it) await inspect(it);
    }
  }
  function leaveOut(it) {
    items.splice(items.indexOf(it), 1);
    if (!items.length) decided = false;
    guess();
  }

  async function add() {
    error = "";
    sending = true;
    try {
      // each its own job: they run side by side, a few at a time; the rest wait in line
      for (const it of ready) await api.importPlace(it.found.source, kind, group.trim(), nameOf(it), versionOf(it), it.password.trim());
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      sending = false;
    }
  }

  onMount(async () => {
    groups = (await api.groups()) ?? {};
    ondroptarget((ps) => addPaths(ps));
    if (paths?.length) addPaths(paths);
    return () => ondroptarget(null);
  });

  const file = (p) => p.split(/[\\/]/).pop();
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && onclose()} />

<div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="modal">
    <header>
      <h2>{into ? `Add ${several ? "games" : "a game"} to ${into.path.replaceAll("/", " › ")}` : several ? `Add ${items.length} ${asVersions ? "versions" : "games"} to the shelf` : "Add a game to the shelf"}</h2>
      <button class="btn ghost" onclick={onclose}>✕</button>
    </header>
    <div class="body">
      {#if !items.length}
        <div class="drop">
          <img src="/logo.svg" alt="" />
          <h3>Drop downloads here</h3>
          <p class="muted">Zip, 7z or rar files, game folders, or ROMs: one or several at once. They're unpacked straight onto the shelf.</p>
          <div class="row">
            <button class="btn primary" onclick={async () => addPaths(await pickFile({ archives: true, multiple: true }))}>Choose files…</button>
            <button class="btn" onclick={async () => addPaths(await pickFile({ folder: true }))}>Choose a folder…</button>
          </div>
        </div>
      {:else if one && !one.found}
        <div class="drop">
          <img src="/logo.svg" alt="" />
          <h3>{one.looking ? "Looking inside…" : "That couldn't be read"}</h3>
          <p class="mono">{one.source}</p>
          {#if one.error}<p class="error">{one.error}</p><button class="btn" onclick={() => leaveOut(one)}>Choose another</button>{/if}
        </div>
      {:else}
        {#if one}
          {@const found = one.found}
          <div class="source">
            <span class="ic">{found.is_archive ? "🗜" : "📁"}</span>
            <div>
              <div class="mono">{found.source}</div>
              <div class="faint">{#if found.files}{found.files} files · {/if}{human(found.size)}{found.packed && !one.password ? " · goes onto the shelf packed" : found.is_archive || found.inner ? " · unpacked onto the shelf" : " · copied onto the shelf"}</div>
              {#if found.inner}<div class="faint">Holds another archive, <span class="mono">{found.inner}</span>: it's unpacked too.</div>{/if}
            </div>
            <button class="btn small ghost" onclick={async () => addPaths(await pickFile({ archives: true, multiple: true }))} title="Add more downloads with this one">＋ More</button>
            <button class="btn small ghost" onclick={() => leaveOut(one)}>Change</button>
          </div>
        {/if}

        <div class="kinds">
          {#each kinds as k}
            <button class="kind" class:on={kind === k.id} onclick={() => { kind = k.id; if (k.id !== ready[0]?.found.kind) group = ""; }}>
              <b>{k.label}</b><span>{k.help}</span>
            </button>
          {/each}
        </div>

        <div class="fields" class:wide={several}>
          <label class="field">
            <span>{kind === "Rom" ? "System" : "Group"}</span>
            <input class="input" list="groups" bind:value={group} placeholder={kind === "Rom" ? "wii, WIIU, Switch" : "Sonic The Hedgehog, Kirby…"} />
            <datalist id="groups">{#each suggestions as s}<option value={s}></option>{/each}</datalist>
          </label>
          {#if one}
            <label class="field">
              <span>Name</span>
              <input class="input" list="titles" bind:value={one.name} />
            </label>
          {/if}
          <datalist id="titles">{#each titles as t}<option value={t}></option>{/each}</datalist>
        </div>
        {#if placed && group === placed}
          <p class="faint small">Steam-Fan picked this folder: games like it are there. Change it if it's wrong.</p>
        {:else if ready.length && !group.trim() && likely.length}
          <p class="warn small">It isn't clear where this belongs: pick a folder, or type a new one.</p>
        {/if}
        {#if suggestions.length}
          <div class="chips">
            {#each suggestions.slice(0, 14) as s}
              <button class="chip" class:on={group === s} onclick={() => (group = s)}>{s}</button>
            {/each}
          </div>
        {/if}

        {#if one}
          {@const found = one.found}
          {#if kind !== "Rom"}
            <label class="field version">
              <span>Version <i class="faint">(optional)</i></span>
              <input class="input" bind:value={one.version} placeholder="e.g. V 0.6: keeps several versions of this game side by side" />
            </label>
            {#if existing(one.name.trim())}
              {@const there = existing(one.name.trim())}
              <p class="faint small">Already on the shelf: {there.map((v) => v || "without a version").join(", ")}{there.includes("") ? ". Give that one a version first (Move / Rename), or use another name." : ""}</p>
            {/if}
          {/if}
          {#if problems[0]}<p class="warn small">{problems[0]}</p>{/if}
          <p class="faint small">Goes to <span class="mono">{target(one)}</span></p>

          {#if found.packed}
            <p class="warn small">{found.locked ? "This archive needs a password." : "This archive can't be opened: it's damaged, or it needs a password."} Without it, it goes onto the shelf as it is: it can be downloaded from there, not played.</p>
            <label class="field">
              <span>Password <i class="faint">(if you have it)</i></span>
              <input class="input" bind:value={one.password} autocomplete="off" />
            </label>
          {/if}
          {#if found.clutter?.length && (!found.packed || one.password)}
            <p class="faint small" title={found.clutter.join("\n")}>Left out, not part of the game: {found.clutter.slice(0, 3).map(file).join(", ")}{found.clutter.length > 3 ? ` and ${found.clutter.length - 3} more` : ""}{found.clutter_size ? ` (${human(found.clutter_size)})` : ""}. Your download stays as it is.</p>
          {/if}
          {#if found.found.length}
            <p class="muted small">{kind === "Rom" ? "Game file" : "Program"} found: <span class="mono">{found.found.join(", ")}</span></p>
          {:else if found.inner}
            <p class="muted small">The program is probably in <span class="mono">{found.inner}</span> (too big to look into first). If it isn't, the game goes on the shelf as it is.</p>
          {:else if !found.packed}
            <p class="warn small">No program or game file found inside. It can still go on the shelf, but won't be playable until there is one.</p>
          {/if}
        {:else}
          {#if kind !== "Rom"}
            <div class="kinds two">
              <button class="kind" class:on={!together} onclick={() => { together = false; chose = true; }}>
                <b>Games of their own</b><span>Each file is a game, named below</span>
              </button>
              <button class="kind" class:on={together} onclick={() => { together = true; chose = true; if (!common) common = split(ready[0]?.found.name ?? "").base; }}>
                <b>Versions of one game</b><span>Side by side under one name: V2, V3…</span>
              </button>
            </div>
            {#if together}
              <label class="field">
                <span>Game</span>
                <input class="input" list="titles" bind:value={common} placeholder="Sonic Mugen" />
              </label>
              {#if existing(common.trim())}
                {@const there = existing(common.trim())}
                <p class="faint small">Already on the shelf: {there.map((v) => v || "without a version").join(", ")}</p>
              {/if}
            {/if}
          {/if}

          <div class="list">
            {#each items as it (it.source)}
              {@const why = it.found ? problems[ready.indexOf(it)] : it.error}
              <div class="item" class:bad={why}>
                <span class="ic">{it.looking ? "…" : it.found?.is_archive ? "🗜" : it.found ? "📁" : "⚠"}</span>
                <div class="what">
                  <div class="mono ell" title={it.source}>{file(it.source)}</div>
                  <div class="faint ell">
                    {#if it.looking}looking inside…{:else if it.found}{human(it.found.size)} · {it.found.files} files{#if it.found.packed} · <span class="warn">stays packed{it.found.locked ? " (password)" : ""}</span>{:else if !it.found.found.length && !it.found.inner} · <span class="warn">no program found</span>{/if}{:else}couldn't be read{/if}
                  </div>
                </div>
                {#if it.found}
                  {#if asVersions}
                    <input class="input ver" bind:value={it.version} placeholder="Version" aria-label="Version of {file(it.source)}" />
                  {:else}
                    <input class="input nm" bind:value={it.name} placeholder="Name" aria-label="Name of {file(it.source)}" />
                  {/if}
                {/if}
                <button class="btn small ghost" onclick={() => leaveOut(it)} title="Leave this one out">✕</button>
              </div>
              {#if why}<div class="why">{why}</div>{/if}
            {/each}
          </div>
          <div class="more">
            <button class="btn small" onclick={async () => addPaths(await pickFile({ archives: true, multiple: true }))}>＋ More files…</button>
            <span class="faint small">They're added side by side, 3 at a time; the rest wait in line. Steam-Fan stays usable meanwhile.</span>
          </div>
        {/if}
      {/if}
      {#if error}<p class="error">{error}</p>{/if}
      {#if !online}<p class="warn small">The shelf isn't reachable right now.</p>{/if}
    </div>
    {#if ready.length}
      <footer>
        <button class="btn" onclick={onclose}>Cancel</button>
        <button class="btn primary" disabled={!canAdd} onclick={add}>
          {one ? "Add to shelf" : looking ? "Looking inside…" : asVersions ? `Add ${ready.length} versions` : `Add ${ready.length} games`}
        </button>
      </footer>
    {/if}
  </div>
</div>

<style>
  .drop { border: 2px dashed var(--line-2); border-radius: calc(var(--radius) + 2px); padding: 34px 20px; text-align: center; background: var(--bg-2); }
  .drop img { width: 70px; }
  .drop h3 { margin: 10px 0 4px; }
  .row { display: flex; gap: 10px; justify-content: center; margin-top: 16px; }
  .source { display: flex; align-items: center; gap: 12px; padding: 12px 14px; border-radius: var(--radius); background: var(--bg-2); border: 1px solid var(--line); }
  .source .ic { font-size: 22px; }
  .source > div { flex: 1; min-width: 0; }
  .source .faint { font-size: 12px; margin-top: 3px; }
  .kinds { display: grid; grid-template-columns: repeat(4, 1fr); gap: 10px; margin: 18px 0; }
  .kinds.two { grid-template-columns: 1fr 1fr; margin: 14px 0 12px; }
  .kind { display: grid; gap: 4px; padding: 12px; text-align: left; border-radius: var(--radius); border: 1px solid var(--line-2); background: var(--bg-2); cursor: pointer; color: var(--text); }
  .kind span { font-size: 12px; color: var(--faint); }
  .kind.on { border-color: var(--accent); background: rgba(var(--accent-rgb), .12); box-shadow: 0 0 0 3px rgba(var(--accent-rgb), .12); }
  .fields { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .fields.wide { grid-template-columns: 1fr; }
  .version { margin-top: 12px; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 10px; }
  .chip { padding: 4px 10px; border-radius: 99px; border: 1px solid var(--line-2); background: var(--bg-2); color: var(--muted); cursor: pointer; font-size: 12px; }
  .chip.on { border-color: var(--accent); color: var(--text); }
  .small { font-size: 12.5px; margin-top: 14px; }
  .warn { color: var(--warn); }
  .error { color: var(--bad); user-select: text; }
  .list { display: grid; gap: 0; margin-top: 14px; border: 1px solid var(--line); border-radius: var(--radius); background: var(--bg-2); max-height: 300px; overflow-y: auto; }
  .item { display: flex; align-items: center; gap: 10px; padding: 8px 10px; border-top: 1px solid var(--line); }
  .item:first-child { border-top: 0; }
  .item .ic { font-size: 18px; width: 22px; text-align: center; }
  .item .what { flex: 1; min-width: 0; }
  .item .faint { font-size: 11.5px; margin-top: 2px; }
  .item .nm { width: 46%; }
  .item .ver { width: 130px; }
  .item.bad { background: rgba(var(--bad-rgb), .06); }
  .why { font-size: 12px; color: var(--warn); padding: 0 10px 8px 42px; }
  .ell { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .more { display: flex; align-items: center; gap: 12px; margin-top: 10px; }
  .more .small { margin-top: 0; }
</style>
