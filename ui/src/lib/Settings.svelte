<script>
  import { onMount } from "svelte";
  import { api, pickFile } from "./api.js";
  import Appearance from "./Appearance.svelte";
  import Emulators from "./Emulators.svelte";
  import Trash from "./Trash.svelte";
  import Guests from "./Guests.svelte";
  import Updates from "./Updates.svelte";

  let { games = [], update = null, onsaved } = $props();
  let s = $state(null);
  let c = $state(null);
  let keys = $state({ STEAMGRIDDB_API_KEY: "", STEAM_API_KEY: "", STEAM_ID: "" });
  let reachable = $state(null);
  let error = $state("");
  let saved = $state("");

  async function load() {
    const r = await api.settings();
    c = JSON.parse(JSON.stringify(r.config));
    s = r;
    if (r.config.servers.length && !r.guest) loadBuilds();
    // a PC that isn't paired yet: its server is most likely on the same network
    if (!r.config.servers.length && !r.paired && found === null) {
      await find();
      if (!newServer && found?.length === 1) newServer = found[0];
    }
  }

  // the code the server runs, and the server program this PC can send it
  let builds = $state(null);
  let updating = $state(false);
  let updated = $state("");
  async function loadBuilds() {
    builds = null;
    try {
      builds = await api.serverBuilds();
    } catch (e) {
      builds = { state: "away" };
    }
  }
  async function updateServer() {
    updating = true;
    updated = error = "";
    try {
      const b = await api.serverUpdate();
      updated = `Updated: the server now runs this PC's code (built ${when(b.built)}).`;
      await loadBuilds();
    } catch (e) {
      error = String(e);
    } finally {
      updating = false;
    }
  }
  const when = (t) => (t ? new Date(t * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : "an unknown day");
  onMount(load);

  // Steam-Fan-Server
  let newServer = $state("");
  let code = $state("");
  let pairing = $state(false);
  const canPair = $derived(!!newServer.trim() && code.replace(/[^a-z0-9]/gi, "").length >= 6 && !pairing);
  let up = $state({});
  $effect(() => {
    if (!c) return;
    for (const u of c.servers) if (!(u in up)) { up[u] = null; api.serverReachable(u).then((r) => (up[u] = r)).catch(() => (up[u] = false)); }
  });
  async function pair() {
    error = "";
    pairing = true;
    try {
      c.servers = await api.serverPair(newServer, code);
      newServer = code = "";
      await load();
      // nothing here yet: straight to the library
      if (!games.length || s.guest) return onsaved();
      saved = "Paired with the server";
      setTimeout(() => (saved = ""), 2500);
    } catch (e) {
      error = String(e);
    } finally {
      pairing = false;
    }
  }
  let finding = $state(false);
  let found = $state(null);
  async function find() {
    finding = true;
    found = null;
    try {
      found = await api.serverDiscover();
    } catch (e) {
      error = String(e);
    } finally {
      finding = false;
    }
  }
  function addServer() {
    const u = newServer.trim().replace(/\/+$/, "");
    if (u && !c.servers.includes(u)) c.servers.push(u);
    newServer = "";
  }

  $effect(() => {
    if (!c) return;
    const p = c.shelf;
    api.shelfReachable(p).then((r) => (reachable = r));
  });

  async function browse(field) {
    const p = await pickFile({ folder: true });
    if (p) c[field] = p;
  }
  async function saveKey(name) {
    error = "";
    try {
      await api.setSecret(name, keys[name]);
      keys[name] = "";
      await load();
      saved = "Saved";
      if (name !== "STEAMGRIDDB_API_KEY" && s.keys.STEAM_API_KEY.masked) await tryKey();
      else setTimeout(() => (saved = ""), 2500);
    } catch (e) {
      error = String(e);
    }
  }
  // does Steam take this PC's own key?
  async function tryKey() {
    saved = "Asking Steam…";
    try {
      const n = await api.steamKeyCheck();
      saved = n ? `The key works: ${n} games in this Steam account.` : "Steam takes the key, but shows no games for this Steam id. Is it the same account's?";
    } catch (e) {
      saved = "";
      error = String(e);
    }
  }
  async function save() {
    error = "";
    try {
      await api.saveSettings($state.snapshot(c));
      api.shelfReachable(c.shelf).then((r) => (reachable = r));
      onsaved();
    } catch (e) {
      error = String(e);
    }
  }
  const words = (a) => a.map((w) => (w.includes(" ") ? `"${w}"` : w)).join(" ");
  const split = (t) => (t.match(/"[^"]*"|\S+/g) ?? []).map((w) => w.replace(/^"|"$/g, ""));
  const steamKeys = $derived([
    { name: "STEAM_API_KEY", label: "Steam Web API key", help: "Of the Steam account used on this PC.", link: "https://steamcommunity.com/dev/apikey" },
    { name: "STEAM_ID", label: "Steam id (64-bit)", help: s?.steam.id ? `Leave it empty: this PC's account (${s.steam.id}) is used.` : "Of the same account as the key." },
  ]);
  const gridKey = $derived({
    name: "STEAMGRIDDB_API_KEY", label: "SteamGridDB API key", link: "https://www.steamgriddb.com/profile/preferences/api",
    help: s?.guest ? "To look for other covers, banners, logos and icons for this PC. The shelf's pictures come without it." : "Covers, banners, logos and icons.",
  });
  const keyInfo = $derived(s?.guest ? [...steamKeys, gridKey] : [gridKey, ...steamKeys]);
</script>

<div class="page">
  <header><h1>Settings</h1></header>
  {#if c}
    <div class="scroll">
      <section>
        <h3>Steam-Fan-Server</h3>
        {#if s.guest}
          <p class="muted"><span class="dot good"></span> This PC is a <b>guest</b> of this shelf: you can download its games, play them, and change how they look here: pictures, names, texts, collections, mods and emulators. All of that, and your saves, stays on this PC. The shelf can't be changed from here.</p>
        {:else}
          <p class="muted">With a server, the shelf is on it: games, pictures and saves come over the network, and the shelf setting below is not used. Addresses are tried in order (e.g. the home network first, then Tailscale). Leave empty to use the shelf folder directly.</p>
        {/if}
        {#each c.servers as u, i}
          <div class="line">
            <span class="pill"><span class="dot" class:good={up[u]} class:bad={up[u] === false}></span>{up[u] == null ? "checking…" : up[u] ? "answers" : "no answer"}</span>
            <span class="mono grow">{u}</span>
            <button class="btn small ghost" disabled={i === 0} onclick={() => { c.servers.splice(i, 1); c.servers.splice(i - 1, 0, u); }}>↑</button>
            <button class="btn small ghost danger" onclick={() => c.servers.splice(i, 1)}>Remove</button>
          </div>
        {/each}
        <div class="line small">
          <button class="btn small" disabled={finding} onclick={find}>{finding ? "Looking…" : "Find on my network"}</button>
          {#if found}
            {#each found as f}
              <button class="btn small ghost" onclick={() => (newServer = f)} title="Use this address">{f}{c.servers.includes(f) ? " (in use)" : ""}</button>
            {:else}
              <span class="faint">No server answered on this network. Is the container running? Tailscale addresses have to be typed in.</span>
            {/each}
          {/if}
        </div>
        <div class="line">
          <input class="input" placeholder="http://192.168.1.41:8484" bind:value={newServer} />
          <input class="input code" placeholder="code" maxlength="12" autocomplete="off" spellcheck="false" bind:value={code} onkeydown={(e) => e.key === "Enter" && canPair && pair()} />
          <button class="btn" disabled={!canPair} onclick={pair}>{pairing ? "Pairing…" : "Pair"}</button>
          <button class="btn ghost" disabled={!newServer.trim()} onclick={addServer}>Add without pairing</button>
        </div>
        <p class="faint small">
          {#if s.guest}
            To be able to change the shelf from this PC too, type a 6-digit code from the NAS here.
          {:else}
            {#if s.paired}<span class="dot good"></span> This PC is paired and can do everything.{:else}Not paired yet. With a <b>guest code</b> (letters in it) this PC can download and play games, and change them on this PC only. With a 6-digit code it can change the shelf too.{/if}
            Get a 6-digit code on the NAS with <span class="mono">docker exec steam-fan-server steam-fan-server pair</span>. Another address of the same server needs no new code.
          {/if}
        </p>
        {#if s.config.servers.length && !s.guest}
          <div class="build">
            <span class="dot" class:good={builds?.state === "same"}></span>
            <div class="grow">
              {#if !builds}
                Asking the server which code it runs…
              {:else if builds.state === "away"}
                The server doesn't answer right now, so its code can't be compared with this PC's.
              {:else if builds.state === "same"}
                The server runs the same code as this PC (built {when(builds.server.built)}).
              {:else if builds.state === "older"}
                The server runs older code (built {when(builds.server.built)}) than this PC (built {when(builds.here.built)}).
              {:else if builds.state === "newer"}
                The server runs newer code (built {when(builds.server.built)}) than this PC (built {when(builds.here.built)}): another PC updated it. Update Steam-Fan here to match.
              {:else if builds.state === "no-program"}
                This PC has no standalone server program to send it: <span class="mono">./install.sh</span> builds one (or <span class="mono">scripts/build-server.sh</span>).
              {:else if builds.state === "once"}
                This server can't update itself yet. Update it once from this PC, in the Steam-Fan project folder (it asks for the NAS password):
                <span class="mono sel">{builds.command}</span>
                From then on, Update server here does it in seconds.
              {/if}
              {#if updated}<div class="good">{updated}</div>{/if}
            </div>
            {#if builds?.state === "older"}
              <button class="btn" disabled={updating} onclick={updateServer}
                title="Sends this PC's server program to the server. It waits until no PC is copying files, starts the new program in place of its own, and goes back to the old one if the new one doesn't stay up.">{updating ? "Updating…" : "Update server"}</button>
            {/if}
            <button class="btn ghost small" disabled={!builds || updating} onclick={loadBuilds}>Check again</button>
          </div>
        {/if}
      </section>

      {#if s.paired && s.config.servers.length && !s.guest}<Guests servers={s.config.servers} />{/if}

      {#if !s.guest}
      <section>
        <h3>Shelf</h3>
        {#if c.servers.length}
          <p class="muted">You don't need this: your games come from Steam-Fan-Server (above). It's only used when the server doesn't answer{#if s.os === "linux"}, and for Steam games from the shelf{/if}.</p>
        {:else if s.os === "windows"}
          <p class="muted">Do you have Steam-Fan-Server? Then pair this PC above and leave this as it is. Without it: the folder all your games are stored in, on this PC or on a NAS (like <span class="mono">{"\\\\NAS\\steam-games"}</span>).</p>
        {:else}
          <p class="muted">Where all your games are stored: the NAS share mounted on this PC, or any folder.</p>
        {/if}
        <div class="line">
          <input class="input" bind:value={c.shelf} />
          <button class="btn" onclick={() => browse("shelf")}>Browse…</button>
        </div>
        <div class="line small">
          {#if s.os === "linux"}<button class="btn small" onclick={() => (c.shelf = "/mnt/nas-games")}>NAS (/mnt/nas-games)</button>{/if}
          <button class="btn small" onclick={() => (c.shelf = s.own_shelf)}>Folder on this PC</button>
          <span class="pill"><span class="dot" class:good={reachable} class:bad={reachable === false}></span>{reachable ? "reachable" : "not reachable"}</span>
        </div>
      </section>

      {/if}

      <Trash />

      <Appearance />

      <section>
        <h3>Steam and API keys</h3>
        <p>
          {#if !s.steam.found}<span class="dot warn"></span> Steam wasn't found on this PC. {#if s.os !== "linux"}Games start without it. To have them in Steam, install{:else}Install{/if} Steam and sign in with your own account; if it's already there, put its folder into <b>Steam folder</b> below.
          {:else if !s.steam.id}<span class="dot warn"></span> Nobody has signed in to Steam on this PC yet. {#if s.os !== "linux"}Games start without it. To have them in Steam, open{:else}Open{/if} Steam and sign in with your own account.
          {:else}<span class="dot good"></span> Games start through this PC's own Steam, signed in as <b>{s.steam.name || s.steam.id}</b>. No key is needed for that.{/if}
        </p>
        <p class="muted">Every PC has its own keys: they stay on this PC, are never sent to the shelf, and other PCs don't get them. All of them are optional{#if s.guest}, and none of them shows your own Steam library here: Steam-Fan only lists the shelf's games{/if}. Kept in <span class="mono">{s.secrets_path}</span>{#if s.os !== "windows"}, readable only by you{/if}. An environment variable with the same name takes priority.</p>
        {#each keyInfo as k}
          {@const cur = s.keys[k.name]}
          <div class="key">
            <div>
              <b>{k.label}</b>
              <div class="faint small">{k.help} {#if k.link}<a href={k.link} onclick={(e) => { e.preventDefault(); api.open(k.link); }}>Get one</a>{/if}</div>
              <div class="small">{#if cur.masked}<span class="dot good"></span> set ({cur.source}): <span class="mono">{cur.masked}</span>{:else}<span class="faint">not set</span>{/if}</div>
            </div>
            <div class="line">
              <input class="input" type="password" placeholder={cur.masked ? "Replace…" : "Paste here"} bind:value={keys[k.name]} />
              <button class="btn" disabled={!keys[k.name].trim()} onclick={() => saveKey(k.name)}>Save</button>
              {#if cur.source === "secrets.env"}<button class="btn ghost" onclick={() => { keys[k.name] = ""; api.setSecret(k.name, "").then(load); }}>Clear</button>{/if}
            </div>
          </div>
        {/each}
        {#if s.keys.STEAM_API_KEY.masked}<button class="btn" onclick={() => { error = ""; tryKey(); }}>Test the Steam key</button>{/if}
        {#if saved}<p class="good">{saved}</p>{/if}
      </section>

      <section>
        <h3>This PC</h3>
        <div class="grid2">
          <label class="field"><span>Fan games go to</span><input class="input" bind:value={c.fan_local} /></label>
          <label class="field"><span>Non-Steam games go to</span><input class="input" bind:value={c.nonsteam_local} /></label>
          <label class="field"><span>Recomps go to</span><input class="input" bind:value={c.recomp_local} /></label>
          <label class="field"><span>Emulator games go to</span><input class="input" bind:value={c.rom_local} /></label>
          <label class="field"><span>Steam folder</span><input class="input" bind:value={c.steam_root} /></label>
          {#if s.os === "linux"}<label class="field"><span>Proton for Windows games</span><input class="input" bind:value={c.proton} placeholder="empty: Steam's default" /></label>{/if}
          {#if s.os !== "windows"}<label class="field"><span>Wine for Windows games{s.os === "linux" ? " (Mac)" : ""}</span><input class="input mono" value={words(c.wine)} oninput={(ev) => (c.wine = split(ev.target.value))} placeholder="empty: CrossOver bottle Steam-Fan, else wine" /></label>{/if}
          {#if s.os === "linux"}
          <label class="field"><span>Extra settings for Windows games</span><input class="input mono" value={words(c.windows_env ?? [])} oninput={(ev) => (c.windows_env = split(ev.target.value))} placeholder="e.g. PROTON_ENABLE_WAYLAND=1" /></label>
          <label class="field check"><input type="checkbox" bind:checked={c.gamescope} /><span>Start Windows games in <b>gamescope</b>: the game always gets focus and shows its picture. Needs <span class="mono">gamescope</span> installed.</span></label>
          {/if}
        </div>
        {#if s.os === "linux"}<p class="faint small">Game windows that stay hidden, freeze until you click elsewhere, or don't take the keyboard (Plasma or GNOME on Wayland, especially with NVIDIA): try <span class="mono">PROTON_ENABLE_WAYLAND=1</span> first (Proton 10 or newer), else gamescope.</p>{/if}
      </section>

      <Updates {update} onauto={(on) => (c.auto_update = on)} />

      <Emulators bind:c {games} onerror={(e) => (error = e)} />
    </div>
    <footer>
      {#if error}<span class="error">{error}</span>{/if}
      <span class="faint mono">{s.config_path}</span>
      <button class="btn primary" onclick={save}>Save settings</button>
    </footer>
  {/if}
</div>

<style>
  .grow { flex: 1; overflow: hidden; text-overflow: ellipsis; }
  .code { width: 130px; flex: none; }
  .page { display: flex; flex-direction: column; height: 100%; }
  header { padding: 18px 32px 6px; }
  h1 { margin: 0; font-size: 22px; }
  .scroll { flex: 1; overflow: auto; padding: 8px 32px 30px; }
  section { max-width: 920px; background: var(--panel); border: 1px solid var(--line); border-radius: calc(var(--radius) + 2px); padding: 18px 20px; margin-bottom: 16px; }
  h3 { margin: 0 0 6px; font-size: 15px; }
  section > p { margin: 0 0 12px; font-size: 13px; }
  .line { display: flex; gap: 8px; align-items: center; }
  .line.small { margin-top: 10px; }
  .build { display: flex; gap: 10px; align-items: center; margin-top: 12px; padding: 10px 12px; border: 1px solid var(--line); border-radius: var(--radius); background: var(--bg-2); font-size: 13px; line-height: 1.5; }
  .build .grow { white-space: normal; }
  .build .btn { flex: none; }
  .sel { user-select: text; display: block; margin: 4px 0; }
  .key { display: grid; grid-template-columns: 1fr 1.2fr; gap: 16px; align-items: center; padding: 12px 0; border-top: 1px solid var(--line); }
  .small { font-size: 12.5px; margin-top: 4px; display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  a { color: var(--accent); }
  .grid2 { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .grid3 { display: grid; grid-template-columns: 1fr 1fr 1.4fr; gap: 12px; }
  .emu { display: grid; gap: 10px; padding: 14px; border: 1px solid var(--line); border-radius: var(--radius); margin-bottom: 12px; background: var(--bg-2); }
  .emu .btn { justify-self: start; }
  textarea { resize: vertical; }
  footer { display: flex; align-items: center; gap: 14px; justify-content: flex-end; padding: 12px 32px; border-top: 1px solid var(--line); }
  .error { color: var(--bad); margin-right: auto; }
  .good { color: var(--good); }
  .field.check { display: flex; gap: 8px; align-items: flex-start; }
  .small { font-size: 12px; }
</style>
