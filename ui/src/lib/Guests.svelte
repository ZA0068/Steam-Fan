<script>
  // Settings: the guest code, and the PCs that came in with it. Only on a PC that can do everything.
  import { onMount } from "svelte";
  import { api } from "./api.js";

  let { servers = [] } = $props();
  let st = $state(null); // { code, steam, pcs }
  let error = $state("");
  let working = $state(false);
  let copied = $state(false);
  let sure = $state(null); // the PC to remove

  async function load() {
    try {
      st = await api.guests();
      error = "";
    } catch (e) {
      st = null;
      error = String(e);
    }
  }
  onMount(load);
  async function change(what) {
    working = true;
    error = "";
    sure = null;
    try {
      st = await api.guestsChange(what);
    } catch (e) {
      error = String(e);
    } finally {
      working = false;
    }
  }
  const spaced = (c) => `${c.slice(0, 3)} ${c.slice(3)}`;
  async function copy() {
    try {
      await navigator.clipboard.writeText(st.code);
      copied = true;
      setTimeout(() => (copied = false), 1500);
    } catch {
      // it can be marked and copied by hand
    }
  }
  const day = (t) => new Date(t * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
</script>

<section>
  <h3>Share with other PCs</h3>
  <p class="muted">A PC paired with the guest code can download your games and play them. What it changes (pictures, names, texts, mods, emulators) is on that PC only: it can't add, rename, move or delete anything on the shelf, and its saves stay there too.</p>
  {#if st}
    {#if st.code}
      <div class="row">
        <span class="code mono" title="The guest code">{spaced(st.code)}</span>
        <button class="btn small" onclick={copy}>{copied ? "Copied" : "Copy"}</button>
        <button class="btn small ghost" disabled={working} onclick={() => change("new-code")} title="The old code stops working. PCs that are paired already stay paired.">New code</button>
        <button class="btn small ghost" disabled={working} onclick={() => change("no-code")} title="No other PC can pair as a guest. PCs that are paired already stay paired.">Turn off</button>
      </div>
      <p class="faint small">On the other PC: Steam-Fan › Settings › Find on my network, then type this code. It stays the same until you change it.{#if servers.length > 1} Away from home, the address is one of <span class="mono">{servers.join(", ")}</span>.{/if}</p>
    {:else}
      <div class="row"><button class="btn" disabled={working} onclick={() => change("new-code")}>Make a guest code</button></div>
    {/if}
    <label class="check"><input type="checkbox" checked={st.steam} disabled={working} onchange={(e) => change({ steam: e.currentTarget.checked })} />
      <span>Guests see the Steam games too<br /><span class="faint small">Off, because Steam shares those itself (Steam Families). Turned on, they're only listed: guests can't download them from here.</span></span></label>
    {#if st.pcs.length}
      <ul>
        {#each st.pcs as p (p.name)}
          <li>
            <div class="grow"><b>{p.name}</b> <span class="faint small">paired {day(p.paired)} · last here {day(p.last_seen)}</span></div>
            {#if sure === p.name}
              <span class="small">It can't get games any more. What it has stays there.</span>
              <button class="btn small danger" disabled={working} onclick={() => change({ remove: p.name })}>Remove</button>
              <button class="btn small ghost" onclick={() => (sure = null)}>Cancel</button>
            {:else}
              <button class="btn small ghost" disabled={working} onclick={() => (sure = p.name)}>Remove</button>
            {/if}
          </li>
        {/each}
      </ul>
    {:else if st.code}
      <p class="faint small">No guests yet.</p>
    {/if}
  {/if}
  {#if error}<p class="note small">{error}</p>{/if}
</section>

<style>
  section { max-width: 920px; background: var(--panel); border: 1px solid var(--line); border-radius: calc(var(--radius) + 2px); padding: 18px 20px; margin-bottom: 16px; }
  h3 { margin: 0 0 6px; font-size: 15px; }
  p { margin: 0 0 12px; font-size: 13px; }
  .row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; margin-bottom: 10px; }
  .code { font-size: 24px; letter-spacing: 3px; padding: 6px 14px; margin-right: 4px; border: 1px solid var(--line); border-radius: var(--r); background: var(--bg-2); user-select: text; }
  .small { font-size: 12.5px; }
  .check { display: flex; gap: 8px; align-items: flex-start; font-size: 13px; margin: 4px 0 8px; }
  ul { list-style: none; margin: 10px 0 0; padding: 0; }
  li { display: flex; align-items: center; gap: 8px; padding: 8px 0; border-top: 1px solid var(--line); font-size: 13px; }
  .grow { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .note { margin: 8px 0 0; color: var(--warn); user-select: text; }
</style>
