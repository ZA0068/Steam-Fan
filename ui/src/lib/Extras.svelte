<script>
  // An emulator game's updates and DLC, on its page: what the shelf and this PC have, and which
  // of them the emulator uses. They're files (or folders) of their own on the shelf, found by
  // their ids; this PC gets them with the game, or before the next Play.
  import { me } from "./me.svelte.js";
  import { api, human } from "./api.js";

  let { id, jobs = [], held = false, waitFor = "", online = false } = $props();

  let got = $state(null); // { id, look }
  const look = $derived(got?.id === id ? got.look : null);
  let error = $state("");
  let mine = $state([]);

  // looked up again when work on the game ends
  const working = $derived(jobs.filter((j) => !j.done && j.game === id));
  const count = $derived(working.length);
  $effect(() => {
    const want = id;
    count;
    api.extrasLook(want).then((l) => {
      if (want === id) got = { id: want, look: l };
    }).catch(() => {});
  });
  let last = null;
  $effect(() => {
    if (last === id) return;
    last = id;
    error = "";
    mine = [];
  });
  const ended = $derived(mine.map((n) => jobs.find((j) => j.id === n)).filter((j) => j?.done).slice(-2));

  const emu = $derived(look?.emulator || "the emulator");
  const rows = $derived(look?.rows ?? []);
  // the shelf has them, this PC doesn't yet, and they'd be used
  const waiting = $derived(look?.on_pc ? rows.filter((r) => !r.here && r.state === "used") : []);

  const title = (r) => {
    const v = r.version ? ` ${r.version}` : "";
    if (r.what === "dlc") return `DLC${v === " v0" ? "" : v}`;
    return r.what === "update" ? `Update${v}` : `Update${v}${r.titles > 1 ? " and DLC" : ""}, in the game's file`;
  };
  function says(r) {
    if (r.state === "broken") return { text: "not whole", bad: true, why: `${r.missing} of its files are missing, so ${emu} doesn't open it. Get it again and put the whole folder on the shelf.` };
    if (r.state === "older") return { text: "older", why: "A newer one is used" };
    if (r.state === "other") return { text: "not chosen", why: `Another update is chosen in ${emu}` };
    if (r.state === "off") return { text: "turned off", why: `Turned off in ${emu}` };
    if (r.state === "opens" && look.on_pc) return { text: "open Ryujinx once", why: `${emu} finds the DLC in the game's own file itself, when it's opened by itself (not with a game)` };
    if (!look.on_pc) return { text: "comes with the game", why: "Copied to this PC together with the game" };
    if (!r.here) return { text: "comes before the next Play", why: "It was put on the shelf after this PC got the game" };
    return { text: "used", good: true, why: `${emu} uses it` };
  }
  const where = (r) => (r.on_shelf && r.here ? "on the shelf and this PC" : r.on_shelf ? "on the shelf" : "only on this PC");

  async function getNow() {
    error = "";
    try {
      mine.push(await api.extrasGet(id));
    } catch (e) {
      error = String(e);
    }
  }
</script>

{#if look}
  <div class="box">
    <h4>Updates and DLC{rows.length ? ` · ${rows.length}` : ""}</h4>
    {#if rows.length}
      <ul>
        {#each rows as r (r.path + r.what + r.on_shelf)}
          {@const s = says(r)}
          <li>
            <div class="what">
              <b>{title(r)}</b>
              <div class="faint">{r.name}</div>
              <div class="faint">{[r.what !== "inside" && r.size ? human(r.size) : "", where(r)].filter(Boolean).join(" · ")}</div>
              {#if r.state === "broken"}<div class="faint warnt">{s.why}</div>{/if}
            </div>
            <span class="tagk" class:goodk={s.good} class:badk={s.bad} title={s.why}>{s.text}</span>
          </li>
        {/each}
      </ul>
    {:else if !look.why}
      <p class="muted small">{look.id || look.form === "file" ? "None found for this game." : "This game's file doesn't show its id, so updates can't be matched to it."}</p>
    {/if}
    {#if look.why}<p class="note warn small">{online ? "The shelf's updates and DLC can't be shown" : "The shelf can't be asked now"}: {look.why}</p>{/if}
    <p class="muted small">
      {#if !me.guest && look.form === "folder"}
        To add one, put its folder on the shelf beside the games, whatever it's called: Steam-Fan knows it by the id inside it.
      {:else if !me.guest}
        To add one, put its .nsp in the game's folder on the shelf.
      {/if}
      {me.guest ? "They come before the next Play" : "Every PC gets it before the next Play"}, and {emu} uses the newest.
    </p>
    <div class="row">
      {#if waiting.length}<button class="btn small" disabled={held || !online} title={held ? waitFor : "Otherwise it comes when you press Play"} onclick={getNow}>Get {waiting.length === 1 ? "it" : "them"} now ({human(waiting.reduce((n, r) => n + r.size, 0))})</button>{/if}
      {#if online && !me.guest}<button class="btn small ghost" onclick={() => api.open(look.place)} title={look.place}>Open the folder on the shelf</button>{/if}
    </div>
    {#each working.filter((j) => j.what === "extras") as j (j.id)}<p class="small note">{j.title}: {j.status || "starting"}…</p>{/each}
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
  .warn { margin: 0 0 10px; padding: 8px 12px; border-radius: var(--r); background: rgba(var(--warn-rgb), .1); border: 1px solid rgba(var(--warn-rgb), .4); }
  .bad { color: var(--bad); }
  ul { list-style: none; margin: 0 0 10px; padding: 0; max-height: 420px; overflow-y: auto; }
  li { display: flex; align-items: flex-start; gap: 10px; padding: 8px 0; border-top: 1px solid var(--line); font-size: 13px; }
  li:first-child { border-top: 0; }
  .what { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .what .faint { font-size: 12px; margin-top: 1px; }
  .what .warnt { color: var(--warn); }
  .tagk { flex: none; font-size: 11px; padding: 1px 8px; border-radius: 99px; background: var(--panel-2); color: var(--muted); }
  .goodk { background: rgba(var(--good-rgb, 80, 180, 110), .16); color: var(--good, var(--text)); }
  .badk { background: rgba(var(--warn-rgb), .16); color: var(--warn); }
  .row { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
</style>
