<script>
  // A game's mods, on its page: what it has, adding one (a file, an archive, a folder or a
  // link) and removing one. They're kept with the game on the shelf, in the folder the game or a
  // mod manager loads them from. A guest's go into its own copy of the game.
  import { me } from "./me.svelte.js";
  import { api, human, pickFile } from "./api.js";
  import Icon from "./Icon.svelte";

  // a game kept in versions: each has its own mods. `label`: the version shown; `versions`: the others
  let { id, label = "", versions = [], jobs = [], held = false, waitFor = "", ondroptarget } = $props();

  let got = $state(null); // { id, st }
  const st = $derived(got?.id === id ? got.st : null);
  let adding = $state(null); // the form: { link, paths, name, kind, also: { [version id]: true } }
  let sure = $state(null); // the mod asked about before it's removed
  let find = $state(""); // a long list: only the ones with these words, and of this kind
  let kind = $state("");
  let error = $state("");
  let mine = $state([]); // the jobs started here
  let lately = $state(0); // how many of them the last Add started

  // looked up again when work on its mods (or on the game itself) ends
  const working = $derived(jobs.filter((j) => !j.done && j.game === id && ["mod", "redownload", "trash", "update"].includes(j.what)));
  const count = $derived(working.length);
  $effect(() => {
    const want = id;
    count;
    api.modsList(want).then((s) => {
      if (want === id) got = { id: want, st: s };
    }).catch(() => {});
  });
  let last = null;
  $effect(() => {
    if (last === id) return;
    last = id;
    adding = null;
    sure = null;
    find = kind = "";
    error = said = "";
    mine = [];
  });
  // how the last ones ended: what went wrong, or where it went
  const started = $derived(mine.map((n) => jobs.find((j) => j.id === n)).filter(Boolean));
  const ended = $derived(started.filter((j) => j.done).slice(-Math.max(3, lately)));
  const elsewhere = $derived(started.filter((j) => !j.done && j.game !== id));

  const FEW = 8;
  // broken ones first: they need something done
  const rows = $derived([...(st?.mods ?? [])].sort((a, b) => (b.empty - a.empty) || (b.unusable - a.unusable)));
  const empty = $derived(rows.filter((m) => m.empty).length);
  const long = $derived(rows.length > FEW);
  // how many there are of each kind, the most first
  const kinds = $derived.by(() => {
    const n = new Map();
    for (const m of rows) n.set(m.kind || "other", (n.get(m.kind || "other") ?? 0) + 1);
    return [...n].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  });
  const shown = $derived.by(() => {
    if (!long) return rows;
    const words = find.toLowerCase().replace(/[_\-.]+/g, " ").split(/\s+/).filter(Boolean);
    const hay = (m) => `${m.name} ${m.kind}`.toLowerCase().replace(/[_\-.]+/g, " ");
    const of = kinds.some(([k]) => k === kind) ? kind : "";
    return rows.filter((m) => (!of || (m.kind || "other") === of) && words.every((w) => hay(m).includes(w)));
  });
  const fixed = $derived(!st || !!st.why); // can't be changed now
  const world = $derived(st?.place.world); // a Sonic World: how this version loads them

  $effect(() => {
    if (!adding) return;
    ondroptarget((paths) => {
      if (paths?.length && adding) take(paths);
    });
    return () => ondroptarget(null);
  });
  function take(paths) {
    if (!paths?.length) return;
    adding.paths = Array.isArray(paths) ? [...paths] : [paths];
    adding.link = "";
  }
  const base = (p) => p.split(/[\\/]/).pop();
  const ready = $derived(adding && (adding.link.trim() || adding.paths.length));

  async function add() {
    const a = $state.snapshot(adding);
    error = "";
    const from = a.link.trim() ? [a.link.trim()] : a.paths;
    try {
      // several at once: each its own job, in line. Another version sorts its mods its own way
      const to = [id, ...versions.filter((v) => a.also[v.id]).map((v) => v.id)];
      lately = from.length * to.length;
      for (const v of to) for (const s of from) mine.push(await api.modAdd(v, s, from.length === 1 ? a.name.trim() : "", v === id ? a.kind : ""));
      adding = null;
    } catch (e) {
      error = String(e);
    }
  }
  async function drop(m) {
    sure = null;
    error = "";
    try {
      mine.push(await api.modRemove(id, m.key, m.name));
    } catch (e) {
      error = String(e);
    }
  }
  let said = $state("");
  async function putBack(m) {
    const on = id;
    error = said = "";
    try {
      const s = await api.modBack(on, m.key);
      if (on === id) said = s;
    } catch (e) {
      if (on === id) error = String(e);
    }
    const s = await api.modsList(on).catch(() => null);
    if (s && on === id) got = { id: on, st: s };
  }
  const day = (s) => new Date(s * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
  function from(m) {
    if (!m.source) return "";
    try {
      return new URL(m.source).hostname.replace(/^www\./, "");
    } catch {
      return m.source === m.name ? "" : m.source;
    }
  }
  const about = (m) => [m.size ? human(m.size) : "", m.files > 1 ? `${m.files} files` : "", m.added ? `added ${day(m.added)}` : ""].filter(Boolean).join(" · ");
  const isLink = (s) => /^https?:\/\//.test(s ?? "");
</script>

{#if st}
  <div class="box">
    <h4>Mods{label ? ` of ${label}` : ""}{rows.length ? ` · ${rows.length}` : ""}</h4>
    <p class="muted small">
      {#if st.why && !st.place.folder}
        Its mods can't be shown now: {st.why}
      {:else if me.guest}
        Mods you add go into this PC's copy of the game, in <span class="mono">{st.place.folder}</span>. The shelf doesn't change, and neither do other PCs. The shelf's own mods come with the game.
      {:else if world?.finds}
        Kept with the game on the shelf, in <span class="mono">{st.place.folder}</span>, where this version finds them by itself. If one doesn't show up, turn on mods in the game's options and start it again.
      {:else if world}
        Kept with the game on the shelf, in <span class="mono">{st.place.folder}</span>. This version only loads what its own lists name, so Steam-Fan adds {world.slots ? "each character and stage" : "each stage"} to them, and takes it out again with the mod.
        {#if world.slots === 0}This demo can't load characters.{:else if world.slots <= 6}It takes {world.slots} characters, and its examples (ori1 to ori6) fill those: a new one takes an example's place.{:else}It takes up to {world.slots} characters.{/if}
        If one doesn't show up, turn on mods in the game's options and start it again.
      {:else if st.place.made}
        This game has no mods folder of its own, so Steam-Fan keeps them in <span class="mono">{st.place.folder}</span>, beside the game. The game's own files stay as they are: a mod manager can load mods from there, or you can.
      {:else}
        Kept with the game on the shelf, in <span class="mono">{st.place.folder}</span>, where the game looks for them. Every PC gets them when it plays.
      {/if}
    </p>
    {#if st.why && st.place.folder}<p class="note warn small">Can't be changed now: {st.why}</p>{/if}
    {#if empty}<p class="note warn small">{empty === 1 ? "One is" : `${empty} are`} empty (0 bytes): the download never finished, so the game can't load {empty === 1 ? "it" : "them"}. Download {empty === 1 ? "it" : "them"} again and add {empty === 1 ? "it" : "them"} here; the empty file is replaced.</p>{/if}

    {#if rows.length}
      {#if long}
        <div class="sift">
          <input class="input" type="search" bind:value={find} placeholder="Search {rows.length} mods" aria-label="Search mods" />
          {#if kinds.length > 1}
            <div class="chips">
              {#each kinds as [k, n] (k)}<button class="chip" class:on={kind === k} aria-pressed={kind === k} onclick={() => (kind = kind === k ? "" : k)}>{k} <b>{n}</b></button>{/each}
            </div>
          {/if}
        </div>
      {/if}
      <ul class:long>
        {#each shown as m (m.key)}
          <li title={long ? [m.name, m.kind, about(m), from(m)].filter(Boolean).join(" · ") : null}>
            <div class="what">
              <b>{m.name}</b>
              {#if m.kind}<span class="tagk">{m.kind}</span>{/if}
              {#if m.mine}<span class="tagk">yours</span>{:else if m.off}<span class="tagk">taken out</span>{/if}
              {#if m.empty}<span class="tagk badk">empty</span>{:else if m.unusable}<span class="tagk badk" title="It can load {st.place.loads.filter((l) => l !== 'cfg').map((l) => '.' + l).join(', ')} files. If this is an archive, add it here: it's unpacked.">can't be loaded</span>{/if}
              <span class="faint">
                {long ? (m.size ? human(m.size) : "") : about(m)}{#if from(m)}{" · "}{#if isLink(m.source)}<button class="lnk" onclick={() => api.open(m.source)} title={m.source}>{from(m)}</button>{:else}{from(m)}{/if}{/if}
              </span>
            </div>
            {#if !fixed && m.off}
              <button class="btn small" disabled={held} title={held ? waitFor : "Put the shelf's mod in this PC's copy again"} onclick={() => putBack(m)}>Put back</button>
            {:else if !fixed}
              {#if sure === m.key}
                <span class="ask small">{me.guest ? "Take it out of this PC's copy?" : "Remove it from every PC?"}</span>
                <button class="btn small danger sure" onclick={() => drop(m)}>Remove</button>
                <button class="btn small ghost" onclick={() => (sure = null)}>Cancel</button>
              {:else}
                <button class="btn small ghost" disabled={held} title={held ? waitFor : me.guest && !m.mine && m.key.startsWith("mod:") ? "Take it out of this PC's copy (the shelf keeps it, and you can put it back)" : `Take it out of the game (it waits in ${me.guest ? "the" : "the shelf's"} trash for 30 days)`} onclick={() => (sure = m.key)}>Remove</button>
              {/if}
            {/if}
          </li>
        {:else}
          <li class="faint">No mod here matches that.</li>
        {/each}
      </ul>
    {/if}

    {#if adding}
      <div class="form">
        <label class="field"><span>Link</span><input class="input mono" bind:value={adding.link} oninput={() => (adding.paths = [])} placeholder="https://gamebanana.com/mods/… (or a direct link, GitHub, MEGA)" /></label>
        <div class="row">
          <span class="small muted or">or</span>
          <button class="btn small" onclick={async () => take(await pickFile({ multiple: true }))}>Choose files…</button>
          <button class="btn small" onclick={async () => take(await pickFile({ folder: true }))}>Choose a folder…</button>
          <span class="faint small or">or drop them here: zip, 7z, rar{st.place.loads.length ? `, ${st.place.loads.filter((l) => l !== "cfg").map((l) => "." + l).join(", ")}` : ", or the mod's own files"}</span>
        </div>
        {#if adding.paths.length}<p class="small mono picked">{adding.paths.map(base).join(", ")}</p>{/if}
        {#if st.place.kinds.length}
          <label class="field"><span>Goes in</span>
            <select class="input" bind:value={adding.kind}>
              <option value="">Work it out from the mod</option>
              {#each st.place.kinds as k}<option value={k}>{st.place.folder}/{k}</option>{/each}
              <option value=".">{st.place.folder}</option>
            </select>
          </label>
        {/if}
        {#if adding.paths.length < 2}
          <label class="field"><span>Name (optional)</span><input class="input" bind:value={adding.name} placeholder="the file's name" /></label>
        {/if}
        {#if versions.length}
          <fieldset>
            <legend>Also add {adding.paths.length > 1 ? "them" : "it"} to</legend>
            <div class="also">
              {#each versions as v (v.id)}<label class="small"><input type="checkbox" bind:checked={adding.also[v.id]} /> {v.label}</label>{/each}
            </div>
            {#if world}<p class="faint small">Characters made for Release 7 to 10 work in DX too. DX's own, and its costumes and themes, only work in DX.</p>{/if}
          </fieldset>
        {/if}
        <div class="row">
          <button class="btn small primary" disabled={!ready || held} title={held ? waitFor : ""} onclick={add}>Add{adding.paths.length > 1 ? ` ${adding.paths.length} mods` : ""}</button>
          <button class="btn small ghost" onclick={() => (adding = null)}>Cancel</button>
        </div>
      </div>
    {:else}
      <div class="row">
        {#if !fixed}<button class="btn small" onclick={() => (adding = { link: "", paths: [], name: "", kind: "", also: {} })}><Icon name="add" /> Add mod…</button>{/if}
        {#if st.here}<button class="btn small ghost" onclick={() => api.open(st.here)} title={st.here}>Open the folder on this PC</button>{/if}
      </div>
    {/if}
    {#each working.filter((j) => j.what === "mod") as j (j.id)}<p class="small note">{j.title}: {j.status || "starting"}…</p>{/each}
    {#each elsewhere as j (j.id)}<p class="small note">{j.title}: {j.status || "waiting"}…</p>{/each}
    {#each ended as j (j.id)}<p class="small note" class:bad={j.error}>{j.error && j.game !== id ? `${j.title}: ` : ""}{j.error ?? j.result}</p>{/each}
    {#if said}<p class="small note">{said}</p>{/if}
    {#if error}<p class="small note bad">{error}</p>{/if}
  </div>
{/if}

<style>
  .box { background: var(--panel); border: 1px solid var(--line); border-radius: var(--radius); padding: 16px 18px; }
  h4 { margin: 0 0 12px; font-size: 13px; text-transform: uppercase; letter-spacing: .8px; color: var(--muted); }
  p { margin: 0 0 10px; }
  .small { font-size: 12.5px; }
  .note { margin: 10px 0 0; overflow-wrap: anywhere; user-select: text; }
  .warn { margin: 0 0 10px; padding: 8px 12px; border-radius: var(--r); background: rgba(var(--warn-rgb), .1); border: 1px solid rgba(var(--warn-rgb), .4); }
  .bad { color: var(--bad); }
  ul { list-style: none; margin: 0 0 12px; padding: 0; }
  /* a long list stays this tall and scrolls; rows out of sight aren't drawn, so thousands are fine */
  ul.long { height: min(340px, 50vh); overflow-y: auto; overscroll-behavior: contain; padding: 0 10px; border: 1px solid var(--line); border-radius: var(--r); }
  ul.long li { content-visibility: auto; contain-intrinsic-size: auto 34px; }
  /* one line each: the rest is said when the mouse is on it */
  .long .what { flex-wrap: nowrap; white-space: nowrap; }
  .long .what b { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .long .what .tagk, .long .what .faint { flex: none; }
  li { display: flex; align-items: center; gap: 8px; padding: 3px 0; border-top: 1px solid var(--line); font-size: 13px; min-height: 28px; }
  li:first-child { border-top: 0; }
  .what { flex: 1; min-width: 0; overflow-wrap: anywhere; display: flex; flex-wrap: wrap; align-items: center; gap: 0 6px; }
  .what .faint { font-size: 12px; margin-left: auto; font-variant-numeric: tabular-nums; }
  .sift { display: grid; gap: 8px; margin: 0 0 8px; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; }
  .chip { font: inherit; font-size: 12px; padding: 2px 10px; border-radius: 99px; border: 1px solid var(--line-2); background: none; color: var(--muted); cursor: pointer; }
  .chip:hover { background: var(--hover); }
  .chip b { font-weight: 600; color: var(--text); }
  .chip.on { border-color: var(--accent); background: rgba(var(--accent-rgb), .14); color: var(--text); }
  .tagk { font-size: 11px; padding: 1px 7px; border-radius: 99px; background: var(--panel-2); color: var(--muted); }
  .badk { background: rgba(var(--warn-rgb), .16); color: var(--warn); }
  .lnk { border: 0; background: none; padding: 0; color: var(--accent-text); cursor: pointer; font-size: inherit; }
  .lnk:hover { text-decoration: underline; }
  .sure { border-color: var(--bad); color: var(--bad); }
  .row { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  .form { display: grid; gap: 10px; margin-top: 10px; padding: 12px 14px; border: 1px solid var(--line); border-radius: var(--r); }
  .field { display: grid; gap: 4px; font-size: 12.5px; }
  .field > span { color: var(--muted); }
  .picked { margin: 0; overflow-wrap: anywhere; }
  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 6px; font-size: 12.5px; color: var(--muted); }
  .also { display: flex; flex-wrap: wrap; gap: 6px 16px; }
  .also label { display: inline-flex; align-items: center; gap: 6px; cursor: pointer; }
  fieldset p { margin: 8px 0 0; }
</style>
