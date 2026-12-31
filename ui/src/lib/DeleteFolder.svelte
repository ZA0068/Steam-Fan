<script>
  // Deleting a folder without games. An empty one goes at once. One that still holds other files
  // (tools, keys, an old emulator) is asked about first, and goes into the shelf's trash with them.
  import { onMount } from "svelte";
  import { api, human } from "./api.js";
  import { shownPath, isSystem } from "./folders.js";

  let { kind, path, onclose, ondone, onsay } = $props();
  let left = $state(null); // what's in it: { names, files, size }
  let slow = $state(false);
  let working = $state(false);
  let error = $state("");

  onMount(() => {
    const t = setTimeout(() => (slow = true), 600);
    look();
    return () => clearTimeout(t);
  });
  async function look() {
    try {
      const l = await api.folderLeft(kind, path);
      if (l.names.length) left = l;
      else await go(false);
    } catch (e) {
      error = String(e);
    }
  }
  async function go(all) {
    working = true;
    error = "";
    try {
      await api.folderDelete(kind, path, all);
      await ondone(kind, path);
      onsay(all ? `${shownPath(path)} is in the shelf's trash for 30 days (Settings › Trash puts it back)` : `Deleted the folder ${shownPath(path)}`);
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      working = false;
    }
  }
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && !working && onclose()} />

{#if error || left || slow}
  <div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && !working && onclose()}>
    <div class="modal del" role="dialog" aria-label="Delete {shownPath(path)}">
      <header><h2>Delete {shownPath(path)}?</h2></header>
      <div class="body">
        {#if left}
          <p>It has no games, but it still holds {left.files === 1 ? "another file" : `${left.files.toLocaleString()} other files`} ({human(left.size)}):</p>
          <ul>{#each left.names.slice(0, 8) as n}<li>{n}</li>{/each}{#if left.names.length > 8}<li class="faint">and {left.names.length - 8} more</li>{/if}</ul>
          <p class="muted">All of it goes into the shelf's trash. You can put it back for 30 days (Settings › Trash), then it's deleted for good.{isSystem(kind, path) ? " Saves and emulators stay." : " Saves stay."}</p>
        {:else if !error}
          <p class="muted">{working ? "Deleting…" : "Looking what's in it…"}</p>
        {/if}
        {#if error}<p class="bad">{error}</p>{/if}
      </div>
      <footer>
        <button class="btn" disabled={working} onclick={onclose}>{left ? "Cancel" : "Close"}</button>
        {#if left}<button class="btn danger" disabled={working} onclick={() => go(true)}>{working ? "Moving…" : "Move to trash"}</button>{/if}
      </footer>
    </div>
  </div>
{/if}

<style>
  .del { width: min(480px, calc(100vw - 48px)); }
  p { margin: 0 0 10px; }
  ul { margin: 0 0 12px; padding: 8px 12px 8px 28px; border: 1px solid var(--line); border-radius: var(--r); font-size: 13px; overflow-wrap: anywhere; }
  .bad { color: var(--bad); user-select: text; }
</style>
