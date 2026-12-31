<script>
  // A recomp (a console game made into a PC program), on its page: it's set up once from the
  // player's own game files. What that builds can go to the shelf, so it plays right after a download.
  import { api, human } from "./api.js";
  import { me } from "./me.svelte.js";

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
    api.recompLook(want).then((l) => {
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
  const ended = $derived(mine.map((n) => jobs.find((j) => j.id === n)).filter((j) => j?.done).slice(-1));
  const sending = $derived(working.some((j) => j.what === "recomp"));

  async function send() {
    error = "";
    try {
      mine.push(await api.recompSend(id));
    } catch (e) {
      error = String(e);
    }
  }
</script>

{#if look}
  <div class="box">
    <h4>Recomp</h4>
    <ul>
      <li>
        <span class="where">This PC</span>
        {#if !look.on_pc}<span class="tagk">not here</span>
        {:else if look.finished}<span class="tagk goodk">ready to play</span>
        {:else}<span class="tagk warnk">not set up yet</span>{/if}
      </li>
      <li>
        <span class="where">Shelf</span>
        {#if look.why}<span class="tagk">can't be asked</span>
        {:else if look.shelf.finished}<span class="tagk goodk" title="{human(look.shelf.size)} built from your game">finished game</span>
        {:else}<span class="tagk warnk">only the program</span>{/if}
      </li>
    </ul>
    <p class="muted small">
      {#if look.on_pc && !look.finished}
        Press Play: its own setup opens, where you choose your game files. That's needed once.
      {:else if look.why}
        {look.finished ? "It plays from this PC." : ""}
      {:else if look.shelf.finished}
        The shelf has the finished game: it plays right after it's copied to a PC, without your game files or keys.
      {:else if look.finished && me.guest}
        It's set up on this PC. Removed from it, it has to be set up again.
      {:else if look.finished}
        Put the finished game on the shelf too, and it never has to be set up again: not after removing it from this PC, and not on another one.
      {:else}
        After it's copied to this PC, its setup asks for your game files once.
      {/if}
    </p>
    {#if look.why}<p class="note warn small">{online ? "" : "The shelf isn't reachable: "}{look.why}</p>{/if}
    {#if look.files && !sending && !me.guest}
      <button class="btn small" class:primary={!look.shelf.finished} disabled={held || !online} title={held ? waitFor : "Saves and settings are kept with your saves; logs and what's made for this graphics card stay here"} onclick={send}>
        {look.shelf.finished ? `Send what's new (${human(look.size)})` : `Put the finished game on the shelf (${human(look.size)})`}
      </button>
    {/if}
    {#each working.filter((j) => j.what === "recomp") as j (j.id)}<p class="small note">{j.title}: {j.status || "starting"}…</p>{/each}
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
  .warn { padding: 8px 12px; border-radius: var(--r); background: rgba(var(--warn-rgb), .1); border: 1px solid rgba(var(--warn-rgb), .4); }
  .bad { color: var(--bad); }
  ul { list-style: none; margin: 0 0 10px; padding: 0; }
  li { display: flex; align-items: center; gap: 10px; padding: 7px 0; border-top: 1px solid var(--line); font-size: 13px; }
  li:first-child { border-top: 0; padding-top: 0; }
  .where { flex: 1; }
  .tagk { flex: none; font-size: 11px; padding: 1px 8px; border-radius: 99px; background: var(--panel-2); color: var(--muted); }
  .goodk { background: rgba(var(--good-rgb, 80, 180, 110), .16); color: var(--good, var(--text)); }
  .warnk { background: rgba(var(--warn-rgb), .16); color: var(--warn); }
</style>
