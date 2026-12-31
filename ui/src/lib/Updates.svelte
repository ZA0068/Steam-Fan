<script>
  // Settings: Steam-Fan's own version, and whether it keeps itself up to date.
  import { api } from "./api.js";

  let { update, onauto } = $props();
  let error = $state("");
  let working = $state(false);
  const percent = $derived(update?.fraction != null ? ` ${Math.round(update.fraction * 100)}%` : "");
  const said = $derived(
    {
      looking: "Looking for a newer one…",
      newest: "This is the newest.",
      found: `${update?.version} is out.`,
      soon: `${update?.version} is out, but its file for this PC isn't there yet. It's usually a matter of minutes.`,
      loading: `Getting ${update?.version}…${percent}`,
      ready: update?.version ? `${update.version} is ready${update.auto && !update.asks ? ": it goes in when Steam-Fan starts again" : ""}.` : "Another Steam-Fan was installed. Restart to use it.",
      "by-hand": `${update?.version} is out. It can't be put in from here: ${update?.text}.`,
      failed: update?.version ? `${update.version} didn't go in: ${update?.text}` : `Couldn't look: ${update?.text}`,
    }[update?.state] ?? "",
  );

  async function run(p) {
    working = true;
    error = "";
    try {
      await p;
    } catch (e) {
      error = String(e);
    } finally {
      working = false;
    }
  }
  function auto(e) {
    const on = e.currentTarget.checked;
    onauto?.(on);
    run(api.appUpdateAuto(on));
  }
</script>

{#if update}
  <section>
    <h3>Steam-Fan {update.here}</h3>
    <div class="row">
      <span class="grow" class:warn={update.state === "failed"}>{said}</span>
      {#if update.state === "ready"}
        <button class="btn small primary" disabled={working} onclick={() => run(api.appUpdateRestart())}>Restart now</button>
      {:else if update.state === "found"}
        <button class="btn small primary" disabled={working} onclick={() => run(api.appUpdateLook(true))}>Update</button>
      {:else if update.state !== "loading" && update.state !== "looking"}
        <button class="btn small" disabled={working} onclick={() => run(api.appUpdateLook(update.auto))}>Look now</button>
      {/if}
      {#if update.version && (update.state === "by-hand" || update.state === "failed")}
        <button class="btn small" onclick={() => api.open(update.page)}>Open the download page</button>
      {/if}
    </div>
    <label class="check"><input type="checkbox" checked={update.auto} disabled={working} onchange={auto} />
      <span>Keep Steam-Fan up to date by itself<br /><span class="faint small">New versions are downloaded in the background. They go in when Steam-Fan starts, or while it sits in the tray with nothing to do. Never while a game is being played.</span></span></label>
    {#if error}<p class="note small">{error}</p>{/if}
  </section>
{/if}

<style>
  section { max-width: 920px; background: var(--panel); border: 1px solid var(--line); border-radius: calc(var(--radius) + 2px); padding: 18px 20px; margin-bottom: 16px; }
  h3 { margin: 0 0 6px; font-size: 15px; }
  .row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; margin-bottom: 10px; font-size: 13px; min-height: 28px; }
  .grow { flex: 1; min-width: 0; overflow-wrap: anywhere; user-select: text; }
  .warn { color: var(--warn); }
  .small { font-size: 12.5px; }
  .check { display: flex; gap: 8px; align-items: flex-start; font-size: 13px; }
  .note { margin: 8px 0 0; color: var(--warn); user-select: text; }
</style>
