<script>
  import { onMount } from "svelte";
  import { api } from "./api.js";
  import { me } from "./me.svelte.js";

  let { game, allGames = [], onclose, onmoved, onplaced } = $props();
  // soft: only shown there (nothing moves on the shelf); move: the folder moves;
  // rename: its title, folder and versions get new names where it is
  // svelte-ignore state_referenced_locally
  // (a guest: only on its own PC, so a name and a place, and no folder)
  // svelte-ignore state_referenced_locally
  let mode = $state(me.guest ? "rename" : game.kind !== "Rom" ? "soft" : "move");
  const soft = $derived(mode === "soft");
  // svelte-ignore state_referenced_locally
  const was = game.soft?.place ?? null;
  // svelte-ignore state_referenced_locally
  let kind = $state(game.kind);
  // a game kept in versions: the whole game moves, or just the version Play uses
  // svelte-ignore state_referenced_locally
  const hasVersions = (game.versions?.length ?? 0) > 0;
  let whole = $state(true);
  // svelte-ignore state_referenced_locally
  const parts = game.id.slice(game.id.indexOf(":") + 1).split("/");
  // svelte-ignore state_referenced_locally
  let version = $state(game.version_folder ?? "");
  // svelte-ignore state_referenced_locally
  let group = $state(game.kind === "Rom" ? game.system : parts.slice(0, -1).join("/"));
  // svelte-ignore state_referenced_locally
  let name = $state(parts.at(-1).replace(/\.(exe|x86_64|appimage)$/i, ""));
  // soft placement: as a game of its own in a group, or as a version of another game
  // svelte-ignore state_referenced_locally
  let sGroup = $state(was?.group || parts.slice(0, -1).join("/"));
  // svelte-ignore state_referenced_locally
  let sName = $state(was?.name || game.name);
  // svelte-ignore state_referenced_locally
  let versionOf = $state(was?.version_of ?? "");
  // svelte-ignore state_referenced_locally
  let sLabel = $state(was?.label || game.name);
  const lastPart = (gp) => gp.trim().replace(/\/+$/, "").split("/").pop();
  // renaming where it is: the title (Steam-Fan and Steam), the folder's name, the versions' folders
  // svelte-ignore state_referenced_locally
  const folderNow = parts.at(-1).replace(/\.(exe|x86_64|appimage)$/i, "");
  // svelte-ignore state_referenced_locally
  let rTitle = $state(game.name);
  let rFolder = $state(folderNow);
  // the folder follows the title while they're the same
  // svelte-ignore state_referenced_locally
  let linked = $state(game.name === folderNow);
  // svelte-ignore state_referenced_locally
  let rVersions = $state((game.versions ?? []).filter((v) => !v.soft && v.folder).map((v) => ({ id: v.id, was: v.folder, name: v.folder })));
  const renamedVersions = $derived(rVersions.filter((v) => v.name.trim() && v.name.trim() !== v.was));
  const canRename = $derived(
    rTitle.trim() && rFolder.trim() && rVersions.every((v) => v.name.trim())
      && new Set(rVersions.map((v) => v.name.trim())).size === rVersions.length
      && (rTitle.trim() !== game.name || rFolder.trim() !== folderNow || renamedVersions.length > 0),
  );
  async function doRename() {
    error = "";
    working = true;
    try {
      onmoved(await api.rename(game.id, rTitle.trim(), rFolder.trim(), renamedVersions.map((v) => [v.id, v.name.trim()])));
    } catch (e) {
      error = String(e);
    } finally {
      working = false;
    }
  }
  // games it can be a version of: the ones in the group typed above (else all of its kind)
  const hosts = $derived(
    allGames
      .filter((g) => g.id !== game.id && g.kind === game.kind && !g.soft?.place?.version_of)
      .filter((g) => !sGroup.trim() || g.group === lastPart(sGroup) || g.id.slice(g.id.indexOf(":") + 1).startsWith(sGroup.trim().replace(/\/+$/, "") + "/"))
      .sort((a, b) => a.name.localeCompare(b.name)),
  );
  async function place(p) {
    error = "";
    working = true;
    try {
      await api.placeSet(game.id, p);
      onplaced?.();
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      working = false;
    }
  }
  const goSoft = () =>
    place({
      group: sGroup.trim(),
      // its real name needs no placement
      name: sName.trim() && sName.trim() !== (game.soft?.name ?? game.name) ? sName.trim() : "",
      version_of: versionOf,
      label: versionOf ? sLabel.trim() : "",
    });
  let groups = $state({});
  let error = $state("");
  let working = $state(false);

  const kinds = game.kind === "Rom"
    ? [{ id: "Rom", label: "Emulator game", key: "rom" }]
    : [{ id: "Fan", label: "Fan game", key: "fan" }, { id: "NonSteam", label: "Non-Steam game", key: "nonsteam" }, { id: "Recomp", label: "Recomp", key: "recomp" }];
  const suggestions = $derived(groups[kinds.find((k) => k.id === kind)?.key] ?? []);

  async function go() {
    error = "";
    working = true;
    try {
      const id = hasVersions && whole
        ? await api.relocateTitle(game.id, kind, group.trim(), name.trim())
        : await api.relocate(game.version_id ?? game.id, kind, group.trim(), name.trim(), kind === "Rom" ? "" : version.trim());
      onmoved(id);
    } catch (e) {
      error = String(e);
    } finally {
      working = false;
    }
  }
  onMount(async () => (groups = (await api.groups()) ?? {}));
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && onclose()} />

<div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="modal">
    <header>
      <h2>{me.guest ? "Rename or place" : "Move or rename"} {game.name}</h2>
      <button class="btn ghost" onclick={onclose}>✕</button>
    </header>
    <div class="body">
      <div class="kinds mode">
        {#if game.kind !== "Rom"}
          <button class="kind" class:on={mode === "soft"} onclick={() => (mode = "soft")}><b>Only place it there</b><br /><span class="faint">shown there; the folder stays where it is</span></button>
        {/if}
        {#if !me.guest}<button class="kind" class:on={mode === "move"} onclick={() => (mode = "move")}><b>Move the folder</b><br /><span class="faint">the shelf really changes</span></button>{/if}
        <button class="kind" class:on={mode === "rename"} onclick={() => (mode = "rename")}><b>Rename</b><br /><span class="faint">{me.guest ? "another name, on this PC" : `its title, folder${rVersions.length ? " and versions" : ""}; it stays where it is`}</span></button>
      </div>
      {#if mode === "rename" && me.guest}
        <p class="muted">The name it has here, in Steam-Fan and in this PC's Steam. The shelf and other PCs keep theirs.</p>
        <label class="field"><span>Name</span><input class="input" bind:value={rTitle} onkeydown={(e) => e.key === "Enter" && canRename && doRename()} /></label>
      {:else if mode === "rename"}
        <p class="muted">It stays where it is. Its saves, pictures, history and Steam entry (with its play time) keep going under the new name.</p>
        <label class="field"><span>Title <i class="faint">: shown in Steam-Fan and Steam</i></span>
          <input class="input" bind:value={rTitle} oninput={() => linked && (rFolder = rTitle)} /></label>
        <label class="field ver"><span>Folder name <i class="faint">: on the shelf</i></span>
          <input class="input mono" bind:value={rFolder} oninput={() => (linked = false)} /></label>
        <label class="check"><input type="checkbox" bind:checked={linked} onchange={() => linked && (rFolder = rTitle)} /> Same as the title</label>
        {#if rVersions.length}
          <div class="vers">
            <span class="lbl">Versions <i class="faint">: their folders' names, shown in the version menu</i></span>
            {#each rVersions as v (v.id)}
              <label class="vrow"><span class="mono faint was" title={v.was}>{v.was}</span><span class="faint">→</span><input class="input mono" bind:value={v.name} aria-label="New name for {v.was}" /></label>
            {/each}
            {#if new Set(rVersions.map((v) => v.name.trim())).size !== rVersions.length}<p class="warn small">Two versions can't have the same name.</p>{/if}
          </div>
        {/if}
        {#if !linked && rTitle.trim() && rFolder.trim() && rTitle.trim() !== rFolder.trim()}
          <p class="faint small">Shown as <b>{rTitle.trim()}</b>; its folder is <span class="mono">{rFolder.trim()}</span>.</p>
        {/if}
      {:else if soft}
        <p class="muted">Nothing moves on the shelf: the game is shown in the group you choose (in Steam's collections too){me.guest ? ", on this PC only. You can undo it later." : ", and every PC sees it the same way. Later you can make it real (the folder moves) or undo it."}</p>
        <div class="fields">
          <label class="field"><span>Show it in the group</span><input class="input" list="sgroups" bind:value={sGroup} placeholder="Sonic The Hedgehog/Sonic - Infinity Engine" />
            <datalist id="sgroups">{#each suggestions as s}<option value={s}></option>{/each}</datalist></label>
          <label class="field"><span>Under the name</span><input class="input" bind:value={sName} /></label>
        </div>
        <label class="field ver"><span>As</span>
          <select class="input" bind:value={versionOf}>
            <option value="">a game of its own in that group</option>
            {#each hosts as h}<option value={h.id}>a version of {h.name}{h.group ? ` (${h.group})` : ""}</option>{/each}
          </select>
        </label>
        {#if versionOf}
          <label class="field ver"><span>Its name in the version list</span><input class="input" bind:value={sLabel} /></label>
          <p class="faint small">It shows in that game's version strip, marked ↗; its own page, saves and Steam entry stay its own (Steam keeps its play time).</p>
        {/if}
      {:else}
      <p class="muted">The folder moves on the shelf, and its saves, artwork, screenshots, history and the copy on this PC go with it. Its Steam entry stays the same, with its play time, and is updated the next time Steam's library is updated.</p>
      {#if hasVersions}
        <div class="kinds">
          <button class="kind" class:on={whole} onclick={() => (whole = true)}>The whole game ({game.versions.length} versions)</button>
          <button class="kind" class:on={!whole} onclick={() => (whole = false)}>Only version {game.version}</button>
        </div>
      {/if}
      {#if kinds.length > 1}
        <div class="kinds">
          {#each kinds as k}
            <button class="kind" class:on={kind === k.id} onclick={() => (kind = k.id)}>{k.label}</button>
          {/each}
        </div>
      {/if}
      <div class="fields">
        <label class="field">
          <span>{kind === "Rom" ? "System" : "Group"}</span>
          <input class="input" list="mgroups" bind:value={group} />
          <datalist id="mgroups">{#each suggestions as s}<option value={s}></option>{/each}</datalist>
        </label>
        <label class="field"><span>Name</span><input class="input" bind:value={name} /></label>
      </div>
      {#if kind !== "Rom" && !(hasVersions && whole)}
        <label class="field ver"><span>Version <i class="faint">(optional)</i></span><input class="input" bind:value={version} placeholder="e.g. v96: keeps several versions of this game side by side" /></label>
        <p class="faint small">A group can have a subgroup: <span class="mono">Sonic The Hedgehog/Classic</span>. With a version, the game goes into <span class="mono">{group || "…"}/{name || "…"}/{version}</span>.</p>
      {/if}
      {/if}
      {#if error}<p class="error">{error}</p>{/if}
    </div>
    <footer>
      {#if soft && was}
        <button class="btn ghost" disabled={working} onclick={() => place(null)} title="Show it where its folder is again">Undo placement</button>
        <span class="grow"></span>
      {/if}
      <button class="btn" onclick={onclose}>Cancel</button>
      {#if mode === "rename"}
        <button class="btn primary" disabled={working || !canRename} onclick={doRename}>{working ? "Renaming…" : "Rename"}</button>
      {:else if soft}
        <button class="btn primary" disabled={working || (!sGroup.trim() && !versionOf)} onclick={goSoft}>{working ? "Placing…" : "Place it there"}</button>
      {:else}
        <button class="btn primary" disabled={working || !group.trim() || !name.trim()} onclick={go}>{working ? "Moving…" : "Move"}</button>
      {/if}
    </footer>
  </div>
</div>

<style>
  .kinds { display: flex; gap: 8px; margin: 14px 0; }
  .mode .kind { flex: 1; text-align: left; line-height: 1.4; }
  .mode .faint { font-size: 12px; }
  .grow { flex: 1; }
  footer { display: flex; gap: 8px; align-items: center; }
  .kind { padding: 9px 14px; border-radius: var(--r); border: 1px solid var(--line-2); background: var(--bg-2); color: var(--text); cursor: pointer; }
  .kind.on { border-color: var(--accent); background: rgba(var(--accent-rgb), .12); }
  .fields { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; margin-top: 12px; }
  .small { font-size: 12px; margin-top: 8px; }
  .ver { margin-top: 12px; }
  .error { color: var(--bad); user-select: text; }
  .warn { color: var(--warn); }
  .check { display: flex; align-items: center; gap: 8px; margin-top: 8px; font-size: 13px; color: var(--muted); cursor: pointer; }
  .vers { display: grid; gap: 6px; margin-top: 16px; }
  .vers .lbl { font-size: 13px; color: var(--muted); }
  .vrow { display: grid; grid-template-columns: minmax(0, 1fr) auto minmax(0, 1.4fr); align-items: center; gap: 10px; }
  .was { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
