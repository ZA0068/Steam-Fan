<script>
  // A game's Extras, on its page: files kept with it that it doesn't use as it is now (updates
  // newer than a recomp takes, DLC, patches, the console game it was built from). They're on the
  // shelf only; this PC gets one when it's asked for.
  import { api, human, pickFile } from "./api.js";
  import { me } from "./me.svelte.js";
  import Icon from "./Icon.svelte";

  // a game kept in versions: each has its own. `label`: the version shown
  let { id, label = "", jobs = [], held = false, waitFor = "", online = false, ondroptarget } = $props();

  const PLACES = ["Game files", "Updates", "DLC", "Patches", "Other"];
  let got = $state(null); // { id, st }
  const st = $derived(got?.id === id ? got.st : null);
  let adding = $state(null); // the form: { paths, place }
  let sure = $state(null); // the one asked about before it's removed
  let busy = $state(""); // the one being sorted or removed
  let error = $state("");
  let said = $state("");
  let mine = $state([]); // the jobs started here

  // looked up again when work on them ends
  const working = $derived(jobs.filter((j) => !j.done && j.what === "kept" && j.game === id));
  const count = $derived(working.length);
  async function load(want) {
    try {
      const s = await api.keptList(want);
      if (want === id) got = { id: want, st: s };
    } catch {}
  }
  $effect(() => {
    count;
    load(id);
  });
  let last = null;
  $effect(() => {
    if (last === id) return;
    last = id;
    adding = sure = null;
    busy = error = said = "";
    mine = [];
  });
  const ended = $derived(mine.map((n) => jobs.find((j) => j.id === n)).filter((j) => j?.done).slice(-3));
  const items = $derived(st?.items ?? []);
  const groups = $derived(PLACES.map((p) => ({ name: p, items: items.filter((i) => i.key.startsWith(p + "/")) })).filter((g) => g.items.length));
  const total = $derived(items.reduce((n, i) => n + i.size, 0));
  const fixed = $derived(!st || !!st.why); // can't be changed now

  $effect(() => {
    if (!adding) return;
    ondroptarget((paths) => {
      if (paths?.length && adding) take(paths);
    });
    return () => ondroptarget(null);
  });
  function take(paths) {
    if (paths?.length) adding.paths = Array.isArray(paths) ? [...paths] : [paths];
  }
  const base = (p) => p.split(/[\\/]/).pop();

  async function add() {
    const a = $state.snapshot(adding);
    error = said = "";
    try {
      // several at once: each its own job, in line
      for (const s of a.paths) mine.push(await api.keptAdd(id, s, a.place));
      adding = null;
    } catch (e) {
      error = String(e);
    }
  }
  async function download(i) {
    error = said = "";
    try {
      mine.push(await api.keptGet(id, i.key));
    } catch (e) {
      error = String(e);
    }
  }
  async function change(i, work) {
    const on = id;
    sure = null;
    error = said = "";
    busy = i.key;
    try {
      const s = await work();
      if (on === id) said = s;
    } catch (e) {
      if (on === id) error = String(e);
    }
    busy = "";
    await load(on);
  }
</script>

{#if st && !(me.guest && !items.length)}
  <div class="box">
    <h4>Extras{label ? ` of ${label}` : ""}{items.length ? ` · ${items.length}` : ""}</h4>
    <p class="muted small">{me.guest ? "Files the shelf keeps with this game that it doesn't use right now: later updates, DLC, patches, the original game file. Download copies one to this PC." : "Files you keep with this game that it doesn't use right now: later updates, DLC, patches, the original game file. They stay on the shelf and take no space on this PC. Updating the game never changes them."}</p>
    {#if st.why}<p class="note warn small">{online ? "Can't be shown now" : "The shelf can't be asked now"}: {st.why}</p>{/if}

    {#each groups as g (g.name)}
      <h5>{g.name}</h5>
      <ul>
        {#each g.items as i (i.key)}
          <li>
            <div class="what">
              <b>{i.name}</b>
              <div class="faint">{[human(i.size) || "empty", i.folder ? `folder, ${i.files} file${i.files === 1 ? "" : "s"}` : ""].filter(Boolean).join(" · ")}</div>
            </div>
            {#if !fixed && me.guest}
              <button class="btn small" disabled={held || !!busy} title={held ? waitFor : "Copy it to this PC's Downloads"} onclick={() => download(i)}><Icon name="download" /> Download</button>
            {:else if !fixed}
              {#if sure === i.key}
                <span class="ask small">Move it to the shelf's trash?</span>
                <button class="btn small danger sure" onclick={() => change(i, () => api.keptRemove(id, i.key))}>Remove</button>
                <button class="btn small ghost" onclick={() => (sure = null)}>Cancel</button>
              {:else}
                <select class="input sort" aria-label="What {i.name} is" title="What it is" disabled={held || !!busy} value={g.name} onchange={(e) => { const to = e.currentTarget.value; change(i, () => api.keptSort(id, i.key, to)); }}>
                  {#each PLACES as p}<option value={p}>{p}</option>{/each}
                </select>
                <button class="btn small" disabled={held || !!busy} title={held ? waitFor : "Copy it to this PC's Downloads"} onclick={() => download(i)}><Icon name="download" /> Download</button>
                <button class="btn small ghost" disabled={held || !!busy} title={held ? waitFor : "It waits in the shelf's trash for 30 days"} onclick={() => (sure = i.key)}>{busy === i.key ? "Working…" : "Remove"}</button>
              {/if}
            {/if}
          </li>
        {/each}
      </ul>
    {/each}
    {#if items.length > 1}<p class="faint small">{human(total)} in all</p>{/if}

    {#if adding}
      <div class="form">
        <div class="row">
          <button class="btn small" onclick={async () => take(await pickFile({ multiple: true }))}>Choose files…</button>
          <button class="btn small" onclick={async () => take(await pickFile({ folder: true }))}>Choose a folder…</button>
          <span class="faint small">or drop them here</span>
        </div>
        {#if adding.paths.length}<p class="small mono picked">{adding.paths.map(base).join(", ")}</p>{/if}
        <label class="field"><span>Sort under</span>
          <select class="input" bind:value={adding.place}>
            <option value="">Work it out from the file</option>
            {#each PLACES as p}<option value={p}>{p}</option>{/each}
          </select>
        </label>
        <p class="faint small">They're copied to the shelf; your own files stay where they are.{st.free ? ` ${human(st.free)} free on the shelf.` : ""}</p>
        <div class="row">
          <button class="btn small primary" disabled={!adding.paths.length || held} title={held ? waitFor : ""} onclick={add}>Add{adding.paths.length > 1 ? ` ${adding.paths.length}` : ""}</button>
          <button class="btn small ghost" onclick={() => (adding = null)}>Cancel</button>
        </div>
      </div>
    {:else}
      <div class="row">
        {#if !fixed && !me.guest}<button class="btn small" onclick={() => (adding = { paths: [], place: "" })}><Icon name="add" /> Add extras…</button>{/if}
        {#if st.at}<button class="btn small ghost" onclick={() => api.open(st.at)} title={st.at}>Open the folder on the shelf</button>{/if}
      </div>
    {/if}
    {#each working as j (j.id)}<p class="small note">{j.title}: {j.status || "starting"}…</p>{/each}
    {#each ended as j (j.id)}<p class="small note" class:bad={j.error}>{j.error ?? j.result}</p>{/each}
    {#if said}<p class="small note">{said}</p>{/if}
    {#if error}<p class="small note bad">{error}</p>{/if}
  </div>
{/if}

<style>
  .box { background: var(--panel); border: 1px solid var(--line); border-radius: var(--radius); padding: 16px 18px; }
  h4 { margin: 0 0 12px; font-size: 13px; text-transform: uppercase; letter-spacing: .8px; color: var(--muted); }
  h5 { margin: 12px 0 2px; font-size: 12.5px; font-weight: 600; color: var(--muted); }
  p { margin: 0 0 10px; }
  .small { font-size: 12.5px; }
  .note { margin: 10px 0 0; overflow-wrap: anywhere; user-select: text; }
  .warn { margin: 0 0 10px; padding: 8px 12px; border-radius: var(--r); background: rgba(var(--warn-rgb), .1); border: 1px solid rgba(var(--warn-rgb), .4); }
  .bad { color: var(--bad); }
  ul { list-style: none; margin: 0 0 8px; padding: 0; }
  li { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding: 7px 0; border-top: 1px solid var(--line); font-size: 13px; }
  .what { flex: 1 1 220px; min-width: 0; overflow-wrap: anywhere; }
  .what .faint { font-size: 12px; margin-top: 1px; }
  .sort { width: auto; padding: 4px 8px; font-size: 12px; }
  .sure { border-color: var(--bad); color: var(--bad); }
  .row { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  .form { display: grid; gap: 10px; margin-top: 10px; padding: 12px 14px; border: 1px solid var(--line); border-radius: var(--r); }
  .form p { margin: 0; }
  .field { display: grid; gap: 4px; font-size: 12.5px; }
  .field > span { color: var(--muted); }
  .picked { overflow-wrap: anywhere; }
</style>
