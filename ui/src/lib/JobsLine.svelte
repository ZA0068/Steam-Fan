<script>
  // The jobs in one line: what's going on and how far. A click makes the panel small or opens it.
  import { human } from "./api.js";
  import { jobsUi, toggleJobs, shownJobs } from "./jobsui.svelte.js";
  let { jobs, docked = false } = $props();

  const shown = $derived(shownJobs(jobs));
  const running = $derived(jobs.filter((j) => !j.done && !j.waiting));
  const failed = $derived(shown.visible.filter((j) => j.done && j.error));
  const finished = $derived(shown.visible.filter((j) => j.done && !j.error));
  // how far the running ones are, together
  const pct = $derived.by(() => {
    const f = running.filter((j) => j.fraction != null);
    return f.length ? Math.round((100 * f.reduce((a, j) => a + j.fraction, 0)) / f.length) : null;
  });
  // and how many bytes of how many
  const bytes = $derived.by(() => {
    const b = running.filter((j) => j.total_bytes);
    const sum = (k) => b.reduce((a, j) => a + j[k], 0);
    return b.length ? `${human(sum("done_bytes")) || "0 MB"} of ${human(sum("total_bytes"))}` : "";
  });
  const speed = $derived(running.reduce((a, j) => a + (jobsUi.still[j.id] ? 0 : (j.speed ?? 0)), 0));
  const summary = $derived.by(() => {
    const line = shown.line;
    if (running.length === 1 && !line.length && !failed.length) return running[0].title;
    const parts = [];
    if (running.length) parts.push(`${running.length} running`);
    if (line.length) parts.push(`${line.length} waiting`);
    if (failed.length) parts.push(`${failed.length} failed`);
    if (!parts.length && finished.length) parts.push(finished.length === 1 ? finished[0].title : `${finished.length} done`);
    return parts.join(" · ");
  });
</script>

{#if shown.visible.length || shown.line.length}
  <button class="head" class:docked class:small={jobsUi.min} class:err={failed.length} onclick={toggleJobs} aria-expanded={!jobsUi.min}
    title={jobsUi.min ? "Show the jobs" : "Make it small: one line, in the bottom bar"}>
    {#if running.length}<span class="spin"></span>{:else if failed.length}<span class="bad">⚠</span>{:else}<span class="good">✓</span>{/if}
    <span class="sum">{summary}</span>
    {#if pct != null}<span class="pct">{pct}%{#if bytes}{" · "}{bytes}{/if}{#if speed}{" · "}{human(speed)}/s{/if}</span>{/if}
    <span class="chev" aria-hidden="true">{jobsUi.min ? "▴" : "▾"}</span>
    {#if jobsUi.min && pct != null}<span class="thin" style="width:{pct}%"></span>{/if}
  </button>
{/if}

<style>
  .head { position: relative; display: flex; align-items: center; gap: 8px; width: 100%; padding: 7px 12px; border: 1px solid var(--line-2); border-radius: var(--radius); background: rgba(var(--panel-rgb), .96); color: var(--text); font: inherit; font-size: 12.5px; text-align: left; cursor: pointer; box-shadow: var(--shadow); backdrop-filter: blur(8px); overflow: hidden; flex: none; }
  .head:hover { border-color: var(--accent); }
  .head.err { border-color: rgba(var(--bad-rgb), .5); }
  .sum { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .pct { color: var(--muted); white-space: nowrap; font-variant-numeric: tabular-nums; }
  .chev { color: var(--muted); font-size: 11px; }
  .bad { color: var(--bad); }
  .good { color: var(--good); }
  .thin { position: absolute; left: 0; bottom: 0; height: 2px; background: linear-gradient(90deg, var(--accent-2), var(--accent)); transition: width .2s; }
  /* small, floating (a page without a bottom bar): a pill as wide as it needs */
  .head.small { width: auto; max-width: 380px; border-radius: 99px; padding: 6px 14px; }
  /* small, in the bottom bar: part of the bar */
  .head.docked { width: auto; max-width: min(460px, 50vw); padding: 3px 12px; border-radius: 99px; background: var(--bg-2); box-shadow: none; backdrop-filter: none; font-size: 12px; }
  .spin { width: 11px; height: 11px; border: 2px solid var(--line-2); border-top-color: var(--accent); border-radius: 50%; animation: s .8s linear infinite; flex: none; }
  @keyframes s { to { transform: rotate(360deg); } }
</style>
