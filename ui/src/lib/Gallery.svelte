<script>
  import { api, pickFile } from "./api.js";
  import PagePictures from "./PagePictures.svelte";
  import { me } from "./me.svelte.js";
  // `version`: a version's id (its own screenshots); `from`: whose they are when it has none
  // of its own (the newest version's label). `offer`: how many screenshots the game itself has
  // from before it was kept in versions (no version shows them; one can take them as its own).
  // Without the shelf, changes are kept on this PC and sent when it's back.
  let { game, shots, page = "", version = null, label = "", from = null, offer = 0, hidden = 0, onchanged } = $props();
  // (a guest's changes are on its own PC; `hidden`: how many of the shelf's it took away here)
  async function showAll() {
    error = "";
    try {
      await api.mineReset(game.id, version, "screenshots");
      onchanged();
    } catch (e) {
      error = String(e);
    }
  }
  const borrowed = $derived(version && from !== null);
  let adopting = $state(false);
  async function adopt() {
    adopting = true;
    error = "";
    try {
      await api.screenshotsAdopt(version);
      onchanged();
    } catch (e) {
      error = String(e);
    } finally {
      adopting = false;
    }
  }
  let fromPage = $state(false);
  let adding = $state(false);
  async function addUrls(urls) {
    adding = true;
    error = "";
    note = "";
    try {
      const r = await api.screenshotsAddUrls(game.id, urls, version);
      fromPage = false;
      onchanged();
      // some pictures may not have come through; the rest are on the shelf
      if (r?.failed?.length) error = `${r.added} added; ${r.failed.length} couldn't be downloaded: ${r.failed.join("; ")}`;
      if (r?.skipped) note = `${r.added} added; ${r.skipped} left out: icons or badges, or pictures this game already has.`;
    } catch (e) {
      error = String(e);
    } finally {
      adding = false;
    }
  }
  // a sideways row, or a grid that scrolls down with the page; remembered for every game
  let layout = $state((() => { try { return localStorage.getItem("shots-layout") || "row"; } catch { return "row"; } })());
  function setLayout(l) {
    layout = l;
    try { localStorage.setItem("shots-layout", l); } catch {}
  }
  let open = $state(-1);
  let error = $state("");
  let note = $state("");
  // the row shows small copies; the full view a window-sized one
  const small = (url) => `${url}${url.includes("?") ? "&" : "?"}size=thumb`;

  async function add(paths) {
    if (!paths?.length) return;
    error = "";
    try {
      await api.screenshotsAdd(game.id, paths, version);
      onchanged();
    } catch (e) {
      error = String(e);
    }
  }
  async function remove(name) {
    error = "";
    try {
      await api.screenshotRemove(game.id, name, version);
    } catch (e) {
      error = String(e);
    }
    open = -1;
    onchanged();
  }
  function key(e) {
    if (open < 0) return;
    if (e.key === "Escape") open = -1;
    if (e.key === "ArrowRight") open = (open + 1) % shots.length;
    if (e.key === "ArrowLeft") open = (open - 1 + shots.length) % shots.length;
  }
</script>

<svelte:window onkeydown={key} />

<div class="box">
  <div class="head">
    <h4>Screenshots{version ? ` of ${label}` : ""}</h4>
    <div class="row">
      {#if shots.length > 1}
        <div class="seg" role="group" aria-label="Show screenshots as">
          <button class:on={layout === "row"} onclick={() => setLayout("row")} title="One row, scrolling sideways">Row</button>
          <button class:on={layout === "grid"} onclick={() => setLayout("grid")} title="All of them, scrolling down with the page">Grid</button>
        </div>
      {/if}
      {#if hidden}<button class="btn small ghost" onclick={showAll} title="You took {hidden === 1 ? 'one' : hidden} of the shelf's away on this PC">Show the shelf's again ({hidden})</button>{/if}
      <button class="btn small" onclick={() => (fromPage = !fromPage)}>🌐 From a web page…</button>
      <button class="btn small" onclick={async () => add(await pickFile({ images: true, multiple: true }))}>＋ Add screenshots…</button>
    </div>
  </div>
  {#if fromPage}
    <div class="from">
      <PagePictures {page} multiple onpick={addUrls} />
      {#if adding}<p class="muted">Downloading and adding…</p>{/if}
    </div>
  {/if}
  {#if borrowed && shots.length}
    <p class="faint small">{label} has none of its own: these are {from}'s (the newest version). Adding one gives {label} its own; {from} keeps its.</p>
  {/if}
  {#if shots.length}
    <div class={layout === "grid" ? "grid" : "strip"}>
      {#each shots as [name, url], i (name)}
        <button class="shot" onclick={() => (open = i)}><img src={small(url)} alt={name} loading="lazy" decoding="async" /></button>
      {/each}
    </div>
  {:else}
    <p class="muted">No screenshots yet. Add some, or drop pictures onto this page.</p>
    {#if version && offer}
      <p class="faint small offer">{game.name} has {offer} screenshot{offer === 1 ? "" : "s"} from before it was kept in versions; no version shows them.
        <button class="btn small" disabled={adopting} onclick={adopt}>{adopting ? "Copying…" : `Use them for ${label}`}</button></p>
    {/if}
  {/if}
  {#if note}<p class="muted">{note}</p>{/if}
  {#if error}<p class="error">{error}</p>{/if}
</div>

{#if open >= 0 && shots[open]}
  <div class="light" role="presentation" onclick={(e) => e.target === e.currentTarget && (open = -1)}>
    <img src={shots[open][1]} alt="" />
    <div class="bar">
      <button class="btn small" onclick={() => (open = (open - 1 + shots.length) % shots.length)}>←</button>
      <span>{open + 1} / {shots.length}</span>
      <button class="btn small" onclick={() => (open = (open + 1) % shots.length)}>→</button>
      {#if !borrowed}<button class="btn small danger" onclick={() => remove(shots[open][0])} title={me.guest ? "Not shown on this PC any more. The shelf keeps its own" : ""}>Remove</button>{/if}
      <button class="btn small" onclick={() => (open = -1)}>Close</button>
    </div>
  </div>
{/if}

<style>
  .box { background: var(--panel); border: 1px solid var(--line); border-radius: var(--radius); padding: 16px 18px; }
  .head { display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: 8px 14px; margin-bottom: 12px; }
  .offer { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; margin-top: 6px; }
  h4 { margin: 0; font-size: 13px; text-transform: uppercase; letter-spacing: .8px; color: var(--muted); }
  .row { display: flex; gap: 8px; }
  .from { margin-bottom: 14px; padding: 12px; border: 1px solid var(--line); border-radius: var(--r); background: var(--bg-2); }
  .strip { display: grid; grid-auto-flow: column; grid-auto-columns: 300px; gap: 12px; overflow-x: auto; padding-bottom: 6px; }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(260px, 1fr)); gap: 12px; }
  .seg { display: inline-flex; border: 1px solid var(--line-2); border-radius: var(--r); overflow: hidden; }
  .seg button { border: 0; background: var(--bg-2); color: var(--muted); padding: 5px 11px; cursor: pointer; font-size: 12.5px; }
  .seg button + button { border-left: 1px solid var(--line-2); }
  .seg button.on { background: rgba(var(--accent-rgb), .18); color: var(--text); }
  .shot { padding: 0; border: 2px solid transparent; border-radius: var(--r); overflow: hidden; cursor: zoom-in; background: var(--bg-2); transition: border-color .12s; }
  .shot:hover { border-color: var(--accent); }
  .shot img { width: 100%; aspect-ratio: 16 / 9; object-fit: cover; display: block; }
  .light { position: fixed; inset: 0; z-index: 80; background: rgba(3, 6, 12, .92); display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 14px; animation: fade .15s; }
  .light img { max-width: 92vw; max-height: 82vh; border-radius: var(--r); box-shadow: var(--shadow); }
  .bar { display: flex; gap: 8px; align-items: center; color: var(--muted); }
  .error { color: var(--bad); }
  .small { font-size: 12.5px; margin: -4px 0 10px; }
</style>
