<script>
  // A new Steam-Fan is ready (or has to be fetched by hand): one line above the page.
  // Closed, it goes in at the next start anyway.
  import { api } from "./api.js";

  let { update } = $props();
  let closed = $state(null); // the version it was closed for
  let error = $state("");
  let working = $state(false);
  const ready = $derived(update?.state === "ready");
  const shown = $derived(!!update && (ready || update.state === "by-hand" || (update.state === "found" && !update.auto)) && closed !== update.version);

  async function restart() {
    working = true;
    error = "";
    try {
      await api.appUpdateRestart();
    } catch (e) {
      error = String(e);
      working = false;
    }
  }
</script>

{#if shown}
  <div class="bar" role="status">
    <span class="grow">
      {#if error}{error}
      {:else if ready && !update.version}Another Steam-Fan was installed. Restart to use it.
      {:else if ready}<b>Steam-Fan {update.version}</b> is ready.{#if update.asks} Windows asks for permission once.{/if}
      {:else}<b>Steam-Fan {update.version}</b> is out.{/if}
    </span>
    {#if update.version}<button class="btn small ghost" onclick={() => api.open(update.page)}>{ready ? "What's new" : "Open the download page"}</button>{/if}
    {#if ready}<button class="btn small primary" disabled={working} onclick={restart}>{working ? "Restarting…" : "Restart now"}</button>
    {:else if update.state === "found"}<button class="btn small primary" onclick={() => api.appUpdateLook(true)}>Update</button>{/if}
    <button class="x" onclick={() => (closed = update.version)} aria-label="Later" title={ready && update.auto && !update.asks ? "Later: it goes in at the next start" : "Later"}>✕</button>
  </div>
{/if}

<style>
  .bar { flex: none; display: flex; align-items: center; gap: 10px; padding: 7px 16px; border-bottom: 1px solid var(--line); background: rgba(var(--accent-rgb), .12); font-size: 13px; }
  .grow { flex: 1; min-width: 0; }
  .x { border: 0; background: transparent; color: var(--faint); cursor: pointer; padding: 2px 4px; }
  .x:hover { color: var(--text); }
</style>
