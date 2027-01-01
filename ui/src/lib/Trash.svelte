<script>
  // Settings › Trash: the games removed from the shelf, kept 30 days before they're deleted for good.
  import { onMount } from "svelte";
  import { api } from "./api.js";
  import { me } from "./me.svelte.js";

  let items = $state(null);
  let error = $state("");
  // what's being restored or deleted: its key ("*": emptying all) → the job
  let busy = $state({});
  let sure = $state(null); // the key asked about before Delete now ("*": Empty trash)

  async function load() {
    try {
      items = await api.trashList();
      error = "";
    } catch (e) {
      items = null;
      error = String(e);
    }
  }
  onMount(() => {
    load();
    const t = setInterval(async () => {
      if (!Object.keys(busy).length) return;
      const jobs = (await api.jobs()) ?? [];
      const running = new Set(jobs.filter((j) => !j.done).map((j) => j.id));
      let done = false;
      for (const [k, job] of Object.entries(busy)) {
        if (!running.has(job)) {
          const failed = jobs.find((j) => j.id === job)?.error;
          if (failed) error = failed;
          delete busy[k];
          done = true;
        }
      }
      if (done) load();
    }, 1500);
    return () => clearInterval(t);
  });
  async function act(key, p) {
    sure = null;
    try {
      busy[key] = await p;
    } catch (e) {
      error = String(e);
    }
  }
  const size = (b) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : b >= 1e6 ? `${Math.round(b / 1e6)} MB` : `${Math.max(1, Math.round((b || 0) / 1e3))} KB`);
  const date = (s) => new Date(s * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
  function ago(s) {
    const d = Math.floor((Date.now() / 1000 - s) / 86400);
    return d <= 0 ? "today" : d === 1 ? "yesterday" : `${d} days ago`;
  }
  const total = $derived((items ?? []).reduce((a, e) => a + (e.size || 0), 0));
  const working = $derived(Object.keys(busy).length > 0);
</script>

<section>
  <h3>Trash</h3>
  {#if me.guest}
  <p class="muted">Mods you took out of a game on this PC wait here for 30 days, then they're deleted for good. Restore puts one back in its game.</p>
  {:else}
  <p class="muted">Games removed from the shelf (Remove from shelf, on a game's page), mods and extras taken out of a game, and deleted folders that still held files, wait here for 30 days, then they're deleted for good. Restore puts one back where it was, with its pictures; a game's saves and extras never left the shelf.</p>
  {/if}
  {#if error}<p class="bad small">{error}</p>{/if}
  {#if items === null && !error}
    <p class="faint small">Looking…</p>
  {:else if items && !items.length}
    <p class="faint small">Nothing in the trash.</p>
  {:else if items}
    <div class="trash">
      {#each items as e (e.key)}
        <div class="name">
          <b>{e.name}</b>{#if e.mod_of}<span class="faint"> · a mod of {e.mod_of}</span>{/if}{#if e.extra_of}<span class="faint"> · an extra of {e.extra_of}</span>{/if}{#if e.files_of}<span class="faint"> · {e.replaced ? "replaced files" : "files"} of {e.files_of}</span>{/if}{#if e.folder}<span class="faint"> · a folder without games</span>{/if}{#if e.versions > 1}<span class="faint"> · {e.versions} versions</span>{/if}
          <div class="faint mono">{e.from}</div>
        </div>
        <div class="small">
          removed {ago(e.removed)} · {size(e.size)}
          <div class="faint">deleted for good on {date(e.until)}</div>
        </div>
        <div class="btns">
          {#if busy[e.key]}
            <span class="faint small">Working…</span>
          {:else if sure === e.key}
            <button class="btn small danger sure" onclick={() => act(e.key, api.trashDelete(e.key, e.name))}>Delete for good</button>
            <button class="btn small ghost" onclick={() => (sure = null)}>Cancel</button>
          {:else}
            <button class="btn small" disabled={!!busy["*"]} onclick={() => act(e.key, api.trashRestore(e.key, e.name))}>Restore</button>
            <button class="btn small ghost" disabled={!!busy["*"]} onclick={() => (sure = e.key)} title="Delete it for good now, to free the space">Delete now</button>
          {/if}
        </div>
      {/each}
    </div>
    <div class="all">
      {#if busy["*"]}
        <span class="faint small">Emptying…</span>
      {:else if sure === "*"}
        <span class="small">Delete {items.length === 1 ? items[0].name : `all ${items.length} of them`} for good ({size(total)})? This can't be undone.</span>
        <button class="btn small danger sure" onclick={() => act("*", api.trashDelete())}>Empty trash</button>
        <button class="btn small ghost" onclick={() => (sure = null)}>Cancel</button>
      {:else}
        <button class="btn small" disabled={working} onclick={() => (sure = "*")}>Empty trash ({size(total)})</button>
      {/if}
    </div>
  {/if}
</section>

<style>
  section { max-width: 920px; background: var(--panel); border: 1px solid var(--line); border-radius: calc(var(--radius) + 2px); padding: 18px 20px; margin-bottom: 16px; }
  h3 { margin: 0 0 6px; font-size: 15px; }
  section > p { margin: 0 0 12px; font-size: 13px; }
  .small { font-size: 12px; }
  .bad { color: var(--bad); }
  .trash { display: grid; grid-template-columns: minmax(0, 1fr) auto auto; gap: 10px 18px; align-items: center; border: 1px solid var(--line); border-radius: var(--r); padding: 12px 14px; }
  .name { min-width: 0; font-size: 13px; }
  .btns { display: flex; gap: 6px; justify-content: flex-end; align-items: center; }
  .all { display: flex; gap: 8px; align-items: center; margin-top: 10px; flex-wrap: wrap; }
  .sure { border-color: var(--bad); color: var(--bad); }
</style>
