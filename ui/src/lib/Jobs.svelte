<script>
  import { human, timeLeft } from "./api.js";
  import JobsLine from "./JobsLine.svelte";
  import { jobsUi, shownJobs, watchStill } from "./jobsui.svelte.js";
  let { jobs, oncancel } = $props();
  let open = $state(true); // the line's list shown
  const hide = (id) => (jobsUi.hidden = new Set([...jobsUi.hidden, id]));
  // finished jobs show for a few seconds (errors stay until closed)
  $effect(() => {
    for (const j of jobs) {
      if (j.done && !j.error && !jobsUi.hidden.has(j.id)) {
        setTimeout(() => hide(j.id), 7000);
      }
    }
  });
  // what runs (and just finished) as cards; what waits for its turn in one card of its own
  const shown = $derived(shownJobs(jobs));
  const visible = $derived(shown.visible);
  const line = $derived(shown.line);
  const busy = $derived(jobs.some((j) => !j.done && !j.waiting));
  $effect(() => {
    if (!busy) return;
    const t = setInterval(() => watchStill(jobs), 1000);
    return () => {
      clearInterval(t);
      watchStill([]);
    };
  });
  const left = (j) => Math.max(0, j.total_bytes - j.done_bytes);
  // small with a bottom bar on the page: the line is in the bar, nothing floats
  const floating = $derived((visible.length > 0 || line.length > 0) && !(jobsUi.min && jobsUi.docks > 0));
</script>

{#if floating}
<div class="stack" class:min={jobsUi.min}>
  <JobsLine {jobs} />
  {#if !jobsUi.min}
  {#if line.length}
    <div class="toast line">
      <div class="top">
        <span class="wait">⏳</span>
        <b>{line.length} waiting in line</b>
        <span class="faint">3 run at a time</span>
        <button class="x" onclick={() => (open = !open)} aria-expanded={open}>{open ? "Hide" : "Show"}</button>
      </div>
      {#if open}
        <ol>
          {#each line.slice(0, 6) as j (j.id)}
            <li>
              <span class="ell">{j.title}</span>
              <button class="x" onclick={() => oncancel(j.id)} title="Take it out of the line: it won't start">✕</button>
            </li>
          {/each}
        </ol>
        {#if line.length > 6}<div class="sub">and {line.length - 6} more</div>{/if}
      {/if}
    </div>
  {/if}
  {#each visible as j (j.id)}
    <div class="toast" class:err={j.error} class:ok={j.done && !j.error}>
      <div class="top">
        {#if !j.done}<span class="spin"></span>{:else if j.error}<span>⚠</span>{:else}<span>✓</span>{/if}
        <b>{j.title}</b>
        {#if !j.done}
          <button class="x" onclick={() => oncancel(j.id)}>Stop</button>
        {:else}
          <button class="x" onclick={() => hide(j.id)}>✕</button>
        {/if}
      </div>
      {#if !j.done}
        {#if j.fraction != null}
          <div class="bar"><div style="width:{Math.round(j.fraction * 100)}%"></div></div>
          {@const still = jobsUi.still[j.id]}
          <div class="sub far">
            <span>{Math.round(j.fraction * 100)}%{#if j.total_bytes}{" · "}{human(j.done_bytes) || "0 MB"} of {human(j.total_bytes)}{/if}</span>
            {#if j.speed && !still}<b class="speed">{human(j.speed)}/s</b>{/if}
          </div>
          {#if left(j)}
            <div class="sub">
              {human(left(j))} left{#if still}{" · "}<span class="still">nothing moved for {still} s</span>{:else if j.time_left}{" · "}{timeLeft(j.time_left)}{/if}
            </div>
          {/if}
        {/if}
        {#if j.status}<div class="sub ell">{j.status}</div>{/if}
        {#if j.outside}<div class="sub faint">started in the terminal</div>{/if}
      {:else}
        <div class="sub">{j.error ?? j.result}</div>
      {/if}
    </div>
  {/each}
  {/if}
</div>
{/if}

<style>
  /* under windows (they're at 50): a window's buttons are never covered */
  .stack { position: fixed; right: 18px; bottom: 18px; display: flex; flex-direction: column; gap: 10px; z-index: 45; width: 360px; max-height: calc(100vh - 80px); overflow-y: auto; }
  /* small, on a page without a bottom bar: only the line, as wide as it needs */
  .stack.min { width: auto; max-width: 380px; align-items: flex-end; }
  .toast { background: rgba(var(--panel-rgb), .96); border: 1px solid var(--line-2); border-radius: var(--radius); padding: 12px 14px; box-shadow: var(--shadow); animation: rise .2s ease-out; backdrop-filter: blur(8px); flex: none; }
  .toast.ok { border-color: rgba(var(--good-rgb), .45); }
  .toast.err { border-color: rgba(var(--bad-rgb), .5); }
  .top { display: flex; align-items: center; gap: 8px; }
  .top b { flex: 1; font-size: 13px; }
  .top .faint { font-size: 11.5px; }
  .ok .top span { color: var(--good); }
  .err .top span { color: var(--bad); }
  .x { border: 0; background: none; color: var(--muted); cursor: pointer; font-size: 12px; }
  .x:hover { color: var(--text); }
  .line ol { list-style: none; margin: 8px 0 0; padding: 0; display: grid; gap: 2px; }
  .line li { display: flex; align-items: center; gap: 8px; font-size: 12.5px; color: var(--muted); padding: 3px 0; border-top: 1px solid var(--line); }
  .line li .ell { flex: 1; min-width: 0; }
  .bar { height: 6px; border-radius: 6px; background: var(--bg-2); margin: 10px 0 6px; overflow: hidden; }
  .bar div { height: 100%; background: linear-gradient(90deg, var(--accent-2), var(--accent)); border-radius: 6px; transition: width .2s; }
  .sub { font-size: 12px; color: var(--muted); margin-top: 4px; user-select: text; overflow-wrap: anywhere; max-height: 7.5em; overflow: auto; }
  .far { display: flex; justify-content: space-between; gap: 10px; font-variant-numeric: tabular-nums; }
  .speed { color: var(--text); font-weight: 600; white-space: nowrap; }
  .still { color: var(--warn, var(--bad)); }
  .ell { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .spin { width: 12px; height: 12px; border: 2px solid var(--line-2); border-top-color: var(--accent); border-radius: 50%; animation: s .8s linear infinite; }
  @keyframes s { to { transform: rotate(360deg); } }
</style>
