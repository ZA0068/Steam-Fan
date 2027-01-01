<script>
  // What starts a game, on its page: one line for each system it has a program for. Each PC gets its
  // own; the game's files are on the shelf once, for all of them. A recomp is set up once from the
  // player's own game files: what that builds can go to the shelf too.
  import { api, human, pickFile } from "./api.js";
  import { me } from "./me.svelte.js";

  let { id, label = "", program = "", insteam = false, jobs = [], held = false, waitFor = "", online = false, children } = $props();

  const NAMES = { linux: "Linux", windows: "Windows", mac: "Mac" };
  let got = $state(null); // { id, st, look }
  const st = $derived(got?.id === id ? got.st : null);
  const recomp = $derived(got?.id === id ? got.look : null);
  // this PC's first
  const rows = $derived([...(st?.programs ?? [])].sort((a, b) => (b.system === st.here) - (a.system === st.here)));
  let error = $state("");
  let said = $state("");
  let sure = $state(""); // the system asked about before its program is removed
  let busy = $state("");
  let mine = $state([]);

  // looked up again when work on the game ends
  const working = $derived(jobs.filter((j) => !j.done && j.game === id));
  const count = $derived(working.length);
  async function load(want) {
    const [s, l] = await Promise.all([api.programsLook(want).catch(() => null), api.recompLook(want).catch(() => null)]);
    if (want === id) got = { id: want, st: s, look: l };
  }
  $effect(() => {
    count;
    load(id);
  });
  let last = null;
  $effect(() => {
    if (last === id) return;
    last = id;
    error = said = sure = busy = "";
    mine = [];
  });
  const ours = $derived(working.filter((j) => j.what === "programs" || j.what === "recomp"));
  const ended = $derived(mine.map((n) => jobs.find((j) => j.id === n)).filter((j) => j?.done).slice(-1));
  const day = (t) => new Date(t * 1000).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
  const about = (p) => [p.own ? "The game's own program" : "Kept beside the game, for this system only", p.size ? human(p.size) : "", p.built ? `from ${day(p.built)}` : ""].filter(Boolean).join(" · ");
  // on this PC its own setup comes first
  const setup = $derived(!!recomp?.on_pc && !recomp.finished);
  const ready = (p) => p.ready && !(p.system === st.here && setup);
  const unready = (p) => p.system === st.here
    ? "Press Play: its own setup opens, where you choose your game files. That's needed once."
    : `The game code still has to be built for ${NAMES[p.system]}: each ${NAMES[p.system]} PC does that by itself at its first start. To do it once for all, press "Put the finished game on the shelf" on one of them.`;

  async function start(work) {
    error = said = "";
    try {
      mine.push(await work());
    } catch (e) {
      error = String(e);
    }
  }
  async function add(folder) {
    const p = await pickFile(folder ? { folder: true } : { programs: true });
    const source = Array.isArray(p) ? p[0] : p;
    if (source) start(() => api.programsAdd(id, source));
  }
  async function remove(system) {
    const on = id;
    sure = error = said = "";
    busy = system;
    try {
      const s = await api.programsRemove(on, system);
      if (on === id) said = s;
    } catch (e) {
      if (on === id) error = String(e);
    }
    busy = "";
    await load(on);
  }
  const off = $derived(held || !!busy || !online || ours.some((j) => j.what === "programs"));
</script>

<div class="box">
  <h4>Programs{label ? ` · ${label}` : ""}</h4>
  <ul>
    {#each rows as p (p.system)}
      <li>
        <b class="sys">{NAMES[p.system]}</b>
        {#if sure === p.system}
          <span class="what small" title="It waits in the shelf's trash for 30 days">To the trash?</span>
          <button class="btn small danger" onclick={() => remove(p.system)}>Remove</button>
          <button class="btn small ghost" onclick={() => (sure = "")}>Cancel</button>
        {:else}
          <span class="what mono" title={`${p.program}\n${about(p)}`}>{p.program.split("/").pop()}</span>
          {#if ready(p)}<span class="tagk goodk">ready</span>{:else}<span class="tagk warnk" title={unready(p)}>needs setup</span>{/if}
          {#if !me.guest}
            <button class="x" class:hide={p.own} disabled={p.own || off} title={held ? waitFor : `Remove the ${NAMES[p.system]} program (it waits in the trash for 30 days)`} aria-label="Remove the {NAMES[p.system]} program" onclick={() => (sure = p.system)}>{busy === p.system ? "…" : "✕"}</button>
          {/if}
        {/if}
      </li>
    {:else}
      <li><span class="what mono">{program || (st ? "none found" : "…")}</span></li>
    {/each}
    <li><b class="sys">Steam</b><span class="what">{insteam ? "in your library" : "not yet: Update Steam library"}</span></li>
  </ul>
  {#if setup}
    <p class="muted small">{unready({ system: st?.here })}</p>
  {:else if recomp && !recomp.on_pc && !recomp.why && !recomp.shelf.finished}
    <p class="muted small">After it's copied to this PC, its setup asks for your game files once.</p>
  {/if}
  {#if !me.guest}
    <div class="row">
      <button class="btn small" disabled={off} title={held ? waitFor : "An .exe, .AppImage or .dmg, or a zip, 7z or rar with one. Steam-Fan sees which system it's for; the game's own files are kept once, for all of them."} onclick={() => add(false)}>＋ Add program…</button>
      <button class="btn small ghost" disabled={off} title={held ? waitFor : "An unpacked download, or a folder where it was set up"} onclick={() => add(true)}>From a folder…</button>
      {#if recomp?.files && !ours.some((j) => j.what === "recomp")}
        <button class="btn small" class:primary={!recomp.shelf.finished} disabled={held || !online} title={held ? waitFor : "Then it never has to be set up again, on any PC. Saves and settings are kept with your saves"} onclick={() => start(() => api.recompSend(id))}>
          {recomp.shelf.finished ? `Send what's new (${human(recomp.size)})` : `Put the finished game on the shelf (${human(recomp.size)})`}
        </button>
      {/if}
    </div>
  {/if}
  {@render children?.()}
  {#if st?.why}<p class="note small faint">{online ? "" : "The shelf isn't reachable: "}{st.why}</p>{/if}
  {#each ours as j (j.id)}<p class="small note">{j.title}: {j.status || "starting"}…</p>{/each}
  {#each ended as j (j.id)}<p class="small note" class:bad={j.error}>{j.error ?? j.result}</p>{/each}
  {#if said}<p class="small note">{said}</p>{/if}
  {#if error}<p class="small note bad">{error}</p>{/if}
</div>

<style>
  .box { background: var(--panel); border: 1px solid var(--line); border-radius: var(--radius); padding: 16px 18px; }
  h4 { margin: 0 0 12px; font-size: 13px; text-transform: uppercase; letter-spacing: .8px; color: var(--muted); }
  p { margin: 0 0 10px; }
  .small { font-size: 12.5px; }
  .note { margin: 10px 0 0; overflow-wrap: anywhere; user-select: text; }
  .bad { color: var(--bad); }
  ul { list-style: none; margin: 0 0 12px; padding: 0; }
  li { display: flex; align-items: center; gap: 10px; padding: 7px 0; border-top: 1px solid var(--line); font-size: 13px; min-height: 22px; }
  li:first-child { border-top: 0; padding-top: 0; }
  .sys { flex: none; width: 68px; font-weight: 600; color: var(--muted); }
  .what { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; user-select: text; }
  .tagk { flex: none; font-size: 11px; padding: 1px 8px; border-radius: 99px; background: var(--panel-2); color: var(--muted); }
  .goodk { background: rgba(var(--good-rgb, 80, 180, 110), .16); color: var(--good, var(--text)); }
  .warnk { background: rgba(var(--warn-rgb), .16); color: var(--warn); }
  .x { flex: none; width: 22px; height: 22px; padding: 0; border: 0; border-radius: var(--r); background: none; color: var(--faint, var(--muted)); cursor: pointer; }
  .x:hover:not(:disabled) { color: var(--bad); background: var(--panel-2); }
  .hide { visibility: hidden; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
</style>
