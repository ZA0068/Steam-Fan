<script>
  // A game's earlier saves, on its page: Steam-Fan keeps the ones there were before each time it
  // was played, to go back to when a save is broken or played over.
  import { api, human } from "./api.js";
  import { me } from "./me.svelte.js";

  // a game kept in versions: each has its own. `label`: the version shown
  let { id, label = "", jobs = [], online = false, held = false, waitFor = "" } = $props();

  let got = $state(null); // { id, st }
  const st = $derived(got?.id === id ? got.st : null);
  let sure = $state(null); // the one asked about before going back
  let all = $state(false);
  let error = $state("");
  let mine = $state([]); // the jobs started here

  // looked up again when work on the game ends, and when the window comes back (after playing)
  const working = $derived(jobs.filter((j) => !j.done && j.game === id));
  const count = $derived(working.length);
  async function load(want) {
    try {
      const s = await api.saveList(want);
      if (want === id) got = { id: want, st: s };
    } catch {}
  }
  $effect(() => {
    count;
    online;
    load(id);
  });
  let last = null;
  $effect(() => {
    if (last === id) return;
    last = id;
    sure = null;
    all = false;
    error = "";
    mine = [];
  });
  const ended = $derived(mine.map((n) => jobs.find((j) => j.id === n)).filter((j) => j?.done).slice(-1));
  const going = $derived(working.filter((j) => j.what === "saves"));
  // (the one gone back to is the save now)
  const items = $derived((st?.items ?? []).filter((i) => !i.now));
  const shown = $derived(all ? items : items.slice(0, 4));

  const when = (s) => new Date(s * 1000).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });
  const what = (i) => [i.part, human(i.size), i.files === 1 ? "1 file" : `${i.files} files`].filter(Boolean).join(" · ");

  async function back(i) {
    error = "";
    sure = null;
    try {
      mine.push(await api.saveBack(id, i.key));
    } catch (e) {
      error = String(e);
    }
  }
</script>

<svelte:window onfocus={() => load(id)} />

{#if st}
  <div class="box">
    <h4>Earlier saves{label ? ` · ${label}` : ""}</h4>
    {#if st.why}
      <p class="muted small">{st.why}</p>
    {:else}
      <p class="muted small">
        If a save is broken or was played over, go back to an earlier one. Steam-Fan keeps the last {st.keep}, each from a time you played{me.guest ? ", on this PC" : ""}. Settings stay as they are.
      </p>
      {#if st.now}
        <ul>
          <li>
            <div class="what"><b>{when(st.now.at)}</b><div class="faint">{what(st.now)}</div></div>
            <span class="tagk goodk">the save now</span>
          </li>
          {#each shown as i (i.key)}
            <li>
              <div class="what">{when(i.at)}<div class="faint">{what(i)}</div></div>
              {#if sure === i.key}
                <span class="small">Go back? The save you have now is kept too.</span>
                <button class="btn small primary" onclick={() => back(i)}>Yes, go back</button>
                <button class="btn small ghost" onclick={() => (sure = null)}>No</button>
              {:else}
                <button class="btn small" disabled={held || (!online && !me.guest)} title={held ? waitFor : ""} onclick={() => (sure = i.key)}>Go back to this save</button>
              {/if}
            </li>
          {/each}
        </ul>
        {#if items.length > shown.length}<button class="btn small ghost" onclick={() => (all = true)}>Show all {items.length}</button>{/if}
        {#if !items.length}<p class="small note">No earlier saves yet. The first one is kept the next time you play and save.</p>{/if}
      {:else}
        <p class="small note">{me.guest ? "No saves yet. They're kept here, on this PC, after you play." : "No saves on the shelf yet. They go there after you play."}</p>
      {/if}
    {/if}
    {#each going as j (j.id)}<p class="small note">{j.title}…</p>{/each}
    {#each ended as j (j.id)}<p class="small note" class:bad={j.error}>{j.error ?? j.result}</p>{/each}
    {#if error}<p class="small note bad">{error}</p>{/if}
  </div>
{/if}

<style>
  .box { background: var(--panel); border: 1px solid var(--line); border-radius: var(--radius); padding: 16px 18px; }
  h4 { margin: 0 0 12px; font-size: 13px; text-transform: uppercase; letter-spacing: .8px; color: var(--muted); }
  p { margin: 0 0 10px; }
  .small { font-size: 12.5px; }
  .note { margin: 10px 0 0; overflow-wrap: anywhere; user-select: text; }
  .bad { color: var(--bad); }
  ul { list-style: none; margin: 0 0 8px; padding: 0; }
  li { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding: 7px 0; border-top: 1px solid var(--line); font-size: 13px; }
  .what { flex: 1 1 220px; min-width: 0; overflow-wrap: anywhere; }
  .what .faint { font-size: 12px; margin-top: 1px; }
  .tagk { flex: none; font-size: 11px; padding: 1px 8px; border-radius: 99px; }
  .goodk { background: rgba(var(--good-rgb, 80, 180, 110), .16); color: var(--good, var(--text)); }
</style>
