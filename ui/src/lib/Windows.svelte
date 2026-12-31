<script>
  // The Windows version of a Linux recomp or game, on its page. It's kept beside the game on the
  // shelf; the game's own files are there once, for both. Windows PCs (guests too) get it then.
  import { api, human, pickFile } from "./api.js";

  let { id, label = "", jobs = [], held = false, waitFor = "", online = false } = $props();

  let got = $state(null); // { id, st }
  const st = $derived(got?.id === id ? got.st : null);
  const v = $derived(st?.version);
  let error = $state("");
  let said = $state("");
  let sure = $state(false);
  let busy = $state(false);
  let mine = $state([]);

  // looked up again when work on it ends
  const working = $derived(jobs.filter((j) => !j.done && j.game === id && ["windows", "recomp"].includes(j.what)));
  const count = $derived(working.length);
  async function load(want) {
    try {
      const s = await api.windowsLook(want);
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
    error = said = "";
    sure = busy = false;
    mine = [];
  });
  const adding = $derived(working.filter((j) => j.what === "windows"));
  const ended = $derived(mine.map((n) => jobs.find((j) => j.id === n)).filter((j) => j?.done).slice(-1));
  const day = (t) => new Date(t * 1000).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });

  async function add(folder) {
    error = said = "";
    const p = await pickFile(folder ? { folder: true } : {});
    const source = Array.isArray(p) ? p[0] : p;
    if (!source) return;
    try {
      mine.push(await api.windowsAdd(id, source));
    } catch (e) {
      error = String(e);
    }
  }
  async function remove() {
    const on = id;
    sure = false;
    busy = true;
    error = said = "";
    try {
      const s = await api.windowsRemove(on);
      if (on === id) said = s;
    } catch (e) {
      if (on === id) error = String(e);
    }
    busy = false;
    await load(on);
  }
</script>

{#if st}
  <div class="box">
    <h4>Windows version{label ? ` of ${label}` : ""}</h4>
    {#if st.why}
      <p class="note warn small">{online ? "" : "The shelf isn't reachable: "}{st.why}</p>
    {:else}
      {#if v}
        <ul>
          <li>
            <div class="what">
              <b>{v.program}</b>
              <div class="faint">{[human(v.size), v.built ? `from ${day(v.built)}` : ""].filter(Boolean).join(" · ")}</div>
            </div>
            {#if v.ready}<span class="tagk goodk" title="It plays right after it's copied to a Windows PC">ready to play</span>
            {:else}<span class="tagk warnk">not set up yet</span>{/if}
          </li>
        </ul>
        <p class="muted small">
          {#if v.ready}
            Windows PCs get this with the game, guests too. The game's own files are on the shelf once, for both versions.
          {:else}
            The game code still has to be built for Windows. Until it is, each Windows PC does that itself the first time the game is started, a guest's too: its setup opens. To do it once for all of them, start it on one that's paired with a 6-digit code and press "Put the finished game on the shelf" there.
          {/if}
        </p>
      {:else}
        <p class="muted small">The shelf has only the Linux version, so Windows PCs can't play this game yet. Add the project's download for Windows: only its program is kept, the game's own files are used by both.</p>
      {/if}
      <div class="row">
        {#if sure}
          <span class="small">Move it to the shelf's trash? The Linux version stays.</span>
          <button class="btn small danger" onclick={remove}>Remove</button>
          <button class="btn small ghost" onclick={() => (sure = false)}>Cancel</button>
        {:else}
          <button class="btn small" disabled={held || busy || !online || !!adding.length} title={held ? waitFor : "A zip, 7z or rar, or the .exe itself"} onclick={() => add(false)}>{v ? "Replace with a file…" : "Add a file…"}</button>
          <button class="btn small" disabled={held || busy || !online || !!adding.length} title={held ? waitFor : "An unpacked download, or a folder where it was set up"} onclick={() => add(true)}>{v ? "Replace with a folder…" : "Add a folder…"}</button>
          {#if v}<button class="btn small ghost" disabled={held || busy || !online || !!adding.length} title={held ? waitFor : "It waits in the shelf's trash for 30 days"} onclick={() => (sure = true)}>{busy ? "Working…" : "Remove"}</button>{/if}
        {/if}
      </div>
    {/if}
    {#each adding as j (j.id)}<p class="small note">{j.title}: {j.status || "starting"}…</p>{/each}
    {#each ended as j (j.id)}<p class="small note" class:bad={j.error}>{j.error ?? j.result}</p>{/each}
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
  .warn { padding: 8px 12px; border-radius: var(--r); background: rgba(var(--warn-rgb), .1); border: 1px solid rgba(var(--warn-rgb), .4); }
  .bad { color: var(--bad); }
  ul { list-style: none; margin: 0 0 10px; padding: 0; }
  li { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; }
  .what { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .what .faint { font-size: 12px; margin-top: 1px; }
  .tagk { flex: none; font-size: 11px; padding: 1px 8px; border-radius: 99px; background: var(--panel-2); color: var(--muted); }
  .goodk { background: rgba(var(--good-rgb, 80, 180, 110), .16); color: var(--good, var(--text)); }
  .warnk { background: rgba(var(--warn-rgb), .16); color: var(--warn); }
  .row { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
</style>
