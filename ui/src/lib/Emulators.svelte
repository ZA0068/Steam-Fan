<script>
  // Settings > Emulators: which emulator plays each system folder in roms/, and the
  // emulators kept on the shelf (downloaded for you, or added from a file).
  import { onMount } from "svelte";
  import { api, pickFile, human } from "./api.js";
  import { me } from "./me.svelte.js";

  let { c = $bindable(), games = [], onerror } = $props();
  let info = $state(null);
  const OS = [["linux", "Linux"], ["windows", "Windows"], ["macos", "macOS"]];

  async function load() {
    try {
      info = await api.emulatorsInfo();
    } catch (e) {
      onerror(String(e));
    }
  }
  onMount(load);
  // jobs end: look again
  $effect(() => {
    const t = setInterval(load, 8000);
    return () => clearInterval(t);
  });

  // a guest gets emulators for its own PC, so only for its own system
  const mayGet = (os) => !me.guest || os === me.os;
  const there = $derived(me.guest ? "on this PC" : "onto the shelf");
  const shelfOf = (id, os) => info?.on_shelf.find((s) => s.id === id && s.os === os);
  const defOf = (id) => info?.catalog.find((d) => d.id === id);

  // newer releases: looked up at most once a day (the answer is kept), or now with Check
  let newest = $state([]);
  let checking = $state(false);
  let checked = $state("");
  const newestOf = (id, os) => newest.find((n) => n.id === id && n.os === os);
  async function loadNewest(again = false) {
    checking = again;
    try {
      newest = await api.emulatorNewest(again);
      if (again) {
        const limited = newest.find((n) => n.limited);
        checked = newest.some((n) => n.newer && mayGet(n.os))
          ? ""
          : limited
            ? `${limited.error.split(":")[0]} is used up: Steam-Fan checks again at ${clock(limited.retry_at)}.`
            : newest.some((n) => n.error)
              ? "Some couldn't be checked: point at “couldn't check” to see why."
              : me.guest ? "Every emulator is the newest." : "Every emulator on the shelf is the newest.";
      }
    } catch (e) {
      if (again) onerror(String(e));
    } finally {
      checking = false;
    }
  }
  // what the shelf has changed (an update finished): compare again
  let seen = "";
  $effect(() => {
    const now = JSON.stringify(info?.on_shelf ?? null);
    if (info && now !== seen) {
      seen = now;
      loadNewest(false);
    }
  });
  const updates = $derived(newest.filter((n) => n.newer && mayGet(n.os)));
  const clock = (secs) => new Date(secs * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  // a version's line of test builds ("canary 1.4.14" → canary); null: the releases
  const lineOf = (v) => ["canary", "nightly", "preview"].find((c) => v?.startsWith(c + " ")) ?? null;
  const previewOf = (d, os) => d.preview?.find(([o]) => o === os)?.[1] ?? null;

  // "id:os" → the job getting it: its buttons wait until that's done (no second download by a double click)
  let busy = $state({});
  const isBusy = (id, os) => busy[`${id}:${os}`] != null;
  async function getEmu(id, os, channel = null) {
    if (isBusy(id, os)) return;
    try {
      busy[`${id}:${os}`] = await api.emulatorGet(id, os, channel);
    } catch (e) {
      onerror(String(e));
    }
  }
  let said = $state("");
  async function useShelfs(id) {
    said = "";
    try {
      said = await api.emulatorUseShelfs(id);
      load();
    } catch (e) {
      onerror(String(e));
    }
  }
  // jobs end: their buttons come back
  $effect(() => {
    const t = setInterval(async () => {
      if (!Object.keys(busy).length) return;
      const running = new Set(((await api.jobs()) ?? []).filter((j) => !j.done).map((j) => j.id));
      let sysDone = false;
      for (const [k, job] of Object.entries(busy)) {
        if (!running.has(job)) {
          delete busy[k];
          sysDone ||= k.startsWith("sys:");
        }
      }
      if (sysDone) loadSys();
    }, 1500);
    return () => clearInterval(t);
  });

  // keys, firmware and BIOS files: what the shelf has, and adding them from a file you pick
  let sys = $state([]);
  let sysError = $state("");
  async function loadSys() {
    try {
      sys = (await api.emulatorSystem()) ?? [];
      sysError = "";
    } catch (e) {
      sysError = String(e);
    }
  }
  $effect(() => {
    if (info) loadSys();
  });
  async function addSys(h, folder) {
    const k = `sys:${h.emulator}:${h.kind}`;
    if (busy[k] != null) return;
    const p = await pickFile(folder ? { folder: true } : {});
    if (!p) return;
    try {
      busy[k] = await api.emulatorSystemAdd(h.emulator, h.kind, p);
    } catch (e) {
      onerror(String(e));
    }
  }
  // is there a game for it on the shelf? Until then nothing is missing yet
  const has = $derived(new Set(games.filter((g) => g.kind === "Rom").map((g) => (g.system ?? "").toLowerCase())));
  const wanted = (id) =>
    [...(defOf(id)?.systems ?? []), ...(c.emulators ?? []).filter((e) => e.uses === id).map((e) => e.system)].some((s) => has.has(s.toLowerCase()));
  // the ones games need first
  const sysShown = $derived([...sys].sort((a, b) => Number(b.needed) - Number(a.needed)));
  async function addFile(id, os, folder) {
    const p = await pickFile(folder ? { folder: true } : {});
    if (!p) return;
    try {
      await api.emulatorAdd(id, os, p);
    } catch (e) {
      onerror(String(e));
    }
  }
  function addSystem(sys, id) {
    const d = defOf(id);
    c.emulators.push({ system: sys, uses: id, games_dir: "", extensions: d ? [...d.extensions] : [], command: [], save_dirs: [], skip: ["(UPDATE DATA)", "(DLC)", "Tools"] });
  }
  let newSystem = $state("");
  // every system the catalog knows that isn't set up yet
  const missing = $derived(info ? info.catalog.flatMap((d) => d.systems.map((s) => [s, d.id])).filter(([s]) => !c.emulators.some((e) => e.system.toLowerCase() === s)) : []);
</script>

<section>
  <h3>Emulators</h3>
  <p class="muted">
    Emulators are kept on the shelf like games: each PC copies the one for its system when you play, set up to keep everything in its own folder.
    {#if me.guest}You can also get one of your own, or a newer one: it's used on this PC in place of the shelf's. Your <b>saves, save states and settings</b> stay on this PC.
    {:else}Their <b>saves, save states and settings</b> (controller layouts too) go back to the shelf after playing, so every PC continues where you stopped.{/if}
  </p>

  {#if !info}
    <p class="faint">Looking…</p>
  {:else}
    <div class="table">
      <div class="th">Emulator</div><div class="th">Plays</div>
      {#each OS as [, label]}<div class="th">{label}</div>{/each}
      {#each info.catalog as d}
        <div class="name"><b>{d.name}</b>{#if d.installed_here}<span class="faint small"> · installed here</span>{/if}<br /><a class="faint small" href={d.page} onclick={(e) => { e.preventDefault(); api.open(d.page); }}>{d.page.replace(/^https?:\/\//, "").replace(/\/$/, "")}</a></div>
        <div class="faint small">{d.systems.join(", ")}</div>
        {#each OS as [os]}
          {@const s = shelfOf(d.id, os)}
          <div class="cell">
            {#if s}
              {@const n = newestOf(d.id, os)}
              {@const line = lineOf(s.version)}
              {@const test = previewOf(d, os)}
              {@const shown = s.version === "by hand" && n?.have && n.have !== s.version ? n.have : s.version}
              <span class="ok" title="{human(s.size)} {s.mine ? 'on this PC, yours' : 'on the shelf'}{shown !== s.version ? `; added by hand, the same file as the ${shown} release` : ''}">✓ {shown}</span>{#if s.mine}<span class="faint small">yours</span>{/if}
              {#if n?.newer && mayGet(os)}
                <button class="btn small primary" disabled={isBusy(d.id, os)} onclick={() => getEmu(d.id, os, line)} title="Download {d.name} {n.newest} {there} in place of {s.version}. {me.guest ? 'It is' : 'Each PC takes it'} {me.guest ? 'used ' : ''}the next time {me.guest ? 'you play' : 'it plays'}, with its settings and saves.">{isBusy(d.id, os) ? "Updating…" : `Update to ${n.newest.replace(line ? line + " " : "", "")}`}</button>
              {:else if n && n.newer === false}
                <span class="faint small" title="Looked up {n.newest ? 'the newest: ' + n.newest : ''}">newest</span>
              {:else if n?.newest && mayGet(os)}
                <button class="link" onclick={() => getEmu(d.id, os, line)} title="The shelf's has no version in its name. Download {n.newest} in its place">get {n.newest}</button>
              {:else if d.github.includes(os) && mayGet(os)}
                <button class="link" onclick={() => getEmu(d.id, os, line)} title="Download the newest release">update</button>
              {/if}
              {#if n?.limited}<span class="faint small" title={n.error}>checks at {clock(n.retry_at)}</span>{:else if n?.error}<span class="bad small" title={n.error}>couldn't check</span>{/if}
              {#if test && mayGet(os)}
                {#if line === test}
                  <button class="link" onclick={() => getEmu(d.id, os)} title="Use {d.name}'s releases instead of its {test} test builds">use releases</button>
                {:else}
                  <button class="link" onclick={() => getEmu(d.id, os, test)} title="{d.name}'s {test} builds: every change as soon as it's made, newer and less tested than its releases">use {test}</button>
                {/if}
              {/if}
              {#if mayGet(os)}<button class="link" onclick={() => addFile(d.id, os, false)} title="Replace it with a file you downloaded">replace</button>{/if}
              {#if s.mine && s.shelfs}<button class="link" disabled={isBusy(d.id, os)} onclick={() => useShelfs(d.id)} title="The shelf has {s.shelfs}. Your settings and saves stay">use the shelf's</button>{/if}
            {:else if !mayGet(os)}
              <span class="faint small">—</span>
            {:else if d.builds.includes(os)}
              {#if d.github.includes(os)}
                <button class="btn small" disabled={isBusy(d.id, os)} onclick={() => getEmu(d.id, os)} title="Download the newest release {there}">{isBusy(d.id, os) ? "Getting…" : "Get"}</button>
                {#if previewOf(d, os)}
                  <button class="link" onclick={() => getEmu(d.id, os, previewOf(d, os))} title="{d.name}'s {previewOf(d, os)} builds: every change as soon as it's made, newer and less tested than its releases">{previewOf(d, os)}</button>
                {/if}
              {/if}
              <button class="link" onclick={() => addFile(d.id, os, false)} title="An AppImage, zip or 7z you downloaded from {d.page}">file…</button>
              <button class="link" onclick={() => addFile(d.id, os, true)} title="A folder with the emulator in it">folder…</button>
            {:else}
              <span class="faint small">{os === "linux" && d.installed.length ? `package (${d.installed[0]})` : "—"}</span>
            {/if}
          </div>
        {/each}
      {/each}
    </div>
    <div class="row updates">
      {#if updates.length}
        <span class="newer">{updates.length === 1 ? `${defOf(updates[0].id)?.name} has a newer version.` : `${updates.length} emulators have newer versions.`}</span>
      {:else if checked}
        <span class="faint small">{checked}</span>
      {/if}
      {#if said}<span class="faint small">{said}</span>{/if}
      <button class="btn small ghost" disabled={checking} onclick={() => loadNewest(true)}>{checking ? "Checking…" : "Check for updates"}</button>
    </div>
    {#if me.guest}
    <p class="faint small">
      <b>Get</b> downloads the newest release to this PC; Steam-Fan looks for newer ones once a day. Yours is used before the shelf's, with your settings, saves and keys.
      {#if me.os === "windows"}Dolphin for Windows has no download Steam-Fan knows: download it from its page and use <b>file…</b>.{/if}
    </p>
    {:else}
    <p class="faint small">
      <b>Get</b> downloads the newest release onto the shelf{info.server ? " (the server does it)" : ""}; Steam-Fan looks for newer ones once a day. An update reaches each PC the next time it plays, with its settings, saves and keys.
      Dolphin for Windows has no download Steam-Fan knows: download it from its page and use <b>file…</b>.
      On Linux an emulator installed as a package is used when the shelf has none{#if info.os === "linux"}; Dolphin then keeps its data in Steam-Fan's folder too{/if}.
    </p>
    {/if}

    <h4>System files</h4>
    <p class="faint small">
      {#if me.guest}Some emulators need these before games start. What the shelf has comes with the emulator the next time you play. You can add your own too, from a file, a zip or a folder: they're for this PC, and used before the shelf's.
      {:else}Some emulators need files from your own console before games start. Pick the file, a zip or a folder: Steam-Fan takes out what's needed, checks it, and puts it where the emulator looks, in its folder on the shelf.
      Every PC gets it the next time it plays.{/if}
    </p>
    {#if sysError}<p class="bad small">{sysError}</p>{/if}
    <div class="sys">
      {#each sysShown as h (h.emulator + h.kind)}
        {@const d = defOf(h.emulator)}
        {@const k = `sys:${h.emulator}:${h.kind}`}
        <div class="sysname"><b>{d?.name ?? h.emulator}</b> <span class="faint small">{h.label}{h.needed ? "" : " · optional"}</span></div>
        <div class="small sysstate">
          {#if h.count}<span class="ok">✓ {h.files.length ? h.files.join(", ") : h.addable ? `${h.count} parts` : "installed"}</span>
          {:else if h.needed && wanted(h.emulator)}<span class="bad">missing</span>
          {:else if h.needed}<span class="faint">not needed yet: no {defOf(h.emulator)?.systems[0] ?? ""} games on the shelf</span>
          {:else}<span class="faint">none</span>{/if}
          <div class="faint">{h.hint}</div>
        </div>
        <div class="sysbtns">
          {#if h.addable}
            <button class="btn small" disabled={busy[k] != null} onclick={() => addSys(h, false)} title="A file, or a zip with it">{busy[k] != null ? "Adding…" : h.count ? "Replace…" : "Add…"}</button>
            <button class="link" disabled={busy[k] != null} onclick={() => addSys(h, true)} title="A folder with it">folder…</button>
          {/if}
        </div>
      {/each}
    </div>

    <h4>Systems</h4>
    <p class="faint small">One per system folder in <span class="mono">roms/</span>.</p>
    {#each c.emulators as e, i}
      {@const d = defOf(e.uses)}
      <div class="emu">
        <div class="grid4">
          <label class="field"><span>System folder</span><input class="input" bind:value={e.system} /></label>
          <label class="field"><span>Emulator</span>
            <select class="input" bind:value={e.uses}>
              {#each info.catalog.filter((x) => x.systems.includes(e.system.toLowerCase())) as x}<option value={x.id}>{x.name}</option>{/each}
              {#each info.catalog.filter((x) => !x.systems.includes(e.system.toLowerCase())) as x}<option value={x.id}>{x.name}</option>{/each}
              <option value="">My own command…</option>
            </select>
          </label>
          <label class="field"><span>Games subfolder</span><input class="input" bind:value={e.games_dir} placeholder="empty: the system folder" /></label>
          <label class="field"><span>File types</span><input class="input" value={e.extensions.join(", ")} oninput={(ev) => (e.extensions = ev.target.value.split(",").map((x) => x.trim()).filter(Boolean))} /></label>
        </div>
        {#if !e.uses}
          <label class="field"><span>Command (<span class="mono">{"{rom}"}</span>: the game file, <span class="mono">{"{dir}"}</span>: its folder)</span><input class="input mono" value={(e.command ?? []).join(" ")} oninput={(ev) => (e.command = ev.target.value.split(" ").filter(Boolean))} /></label>
          <label class="field"><span>Save folders to back up (one per line)</span><textarea class="input mono" rows="2" value={(e.save_dirs ?? []).join("\n")} oninput={(ev) => (e.save_dirs = ev.target.value.split("\n").map((x) => x.trim()).filter(Boolean))}></textarea></label>
        {:else if d}
          <p class="faint small">{d.name} starts games with <span class="mono">{d.args.join(" ")}</span>.</p>
        {/if}
        <button class="btn small ghost danger" onclick={() => c.emulators.splice(i, 1)}>Remove {e.system}</button>
      </div>
    {/each}
    <div class="row">
      {#if missing.length}
        <select class="input sel" bind:value={newSystem}>
          <option value="">Add a system…</option>
          {#each missing as [s, id]}<option value="{s}|{id}">{s} ({defOf(id)?.name})</option>{/each}
        </select>
        <button class="btn small" disabled={!newSystem} onclick={() => { const [s, id] = newSystem.split("|"); addSystem(s, id); newSystem = ""; }}>Add</button>
      {/if}
      <button class="btn small ghost" onclick={() => c.emulators.push({ system: "new", uses: "", games_dir: "", extensions: [], command: [], save_dirs: [], skip: [] })}>＋ Other system</button>
    </div>
    <p class="faint small">Press <b>Save settings</b> below after changing systems. Then <b>Read shelf</b> in the library finds their games.</p>
  {/if}
</section>

<style>
  section { max-width: 920px; background: var(--panel); border: 1px solid var(--line); border-radius: calc(var(--radius) + 2px); padding: 18px 20px; margin-bottom: 16px; }
  h3 { margin: 0 0 6px; font-size: 15px; }
  h4 { margin: 18px 0 4px; font-size: 13px; color: var(--muted); text-transform: uppercase; letter-spacing: .6px; }
  section > p { margin: 0 0 12px; font-size: 13px; }
  .table { display: grid; grid-template-columns: 1.3fr 1fr repeat(3, 1.2fr); border: 1px solid var(--line); border-radius: var(--r); overflow: hidden; font-size: 13px; }
  .table > div { padding: 8px 10px; border-top: 1px solid var(--line); display: flex; flex-wrap: wrap; gap: 6px; align-items: center; }
  .table > .name { display: block; }
  .th { background: var(--bg-2); color: var(--muted); font-size: 11.5px; text-transform: uppercase; letter-spacing: .5px; border-top: 0 !important; }
  .ok { color: var(--good); font-weight: 600; font-size: 12.5px; }
  .link { border: 0; background: none; color: var(--accent-text); cursor: pointer; font-size: 12px; padding: 0; text-decoration: underline; }
  .small { font-size: 12px; }
  .emu { display: grid; gap: 10px; padding: 14px; border: 1px solid var(--line); border-radius: var(--radius); margin: 10px 0; background: var(--bg-2); }
  .emu .btn { justify-self: start; }
  .grid4 { display: grid; grid-template-columns: 1fr 1.2fr 1fr 1.6fr; gap: 10px; }
  .row { display: flex; gap: 8px; align-items: center; margin: 10px 0; }
  .sel { width: 260px; }
  .updates { justify-content: flex-end; margin-top: 10px; }
  .newer { color: var(--accent-text); font-weight: 600; font-size: 13px; margin-right: auto; }
  .bad { color: var(--bad); }
  .sys { display: grid; grid-template-columns: 170px 1fr auto; border: 1px solid var(--line); border-radius: var(--r); overflow: hidden; font-size: 13px; }
  .sys > div { padding: 8px 10px; border-top: 1px solid var(--line); display: flex; flex-wrap: wrap; gap: 6px; align-items: center; }
  .sys > div:nth-child(-n + 3) { border-top: 0; }
  .sysname, .sysstate { display: block !important; }
  .sysstate .faint { margin-top: 2px; }
  .sysbtns { justify-content: flex-end; white-space: nowrap; flex-wrap: nowrap !important; }
  .btn.small.primary { padding: 3px 10px; }
  a { text-decoration: none; }
</style>
