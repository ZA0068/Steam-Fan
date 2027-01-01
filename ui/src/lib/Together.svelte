<script>
  // A game dropped on another game: they become versions of one game, or share a new folder.
  import { api } from "./api.js";
  import { realFolder, folderName, shownPath, roomInside } from "./folders.js";

  let { host, guest, games = [], onclose, ondone } = $props();

  /** Its real versions (folders), without games placed in it softly. */
  const realN = (g) => (g.versions ?? []).filter((v) => !v.soft && v.folder).length;
  /** What's left of a name after another: "Sonic Mugen V2" after "Sonic Mugen" is "V2". */
  function after(name, base) {
    if (name.toLowerCase().startsWith(base.toLowerCase())) {
      const rest = name.slice(base.length).replace(/^[\s\-_:.–—]+/, "").trim();
      if (rest) return rest;
    }
    return name;
  }
  /** The words two names start with: "Sonic Mugen" from "Sonic Mugen" and "Sonic Mugen V2". */
  function common(a, b) {
    const x = a.split(/\s+/), y = b.split(/\s+/);
    let i = 0;
    while (i < x.length && i < y.length && x[i].toLowerCase() === y[i].toLowerCase()) i++;
    return x.slice(0, i).join(" ").replace(/[\s\-_:.–—]+$/, "");
  }

  // svelte-ignore state_referenced_locally
  const rom = host.kind === "Rom" || guest.kind === "Rom";
  // svelte-ignore state_referenced_locally
  const parent = realFolder(host);
  // svelte-ignore state_referenced_locally
  const room = roomInside(host.kind, parent);
  // svelte-ignore state_referenced_locally
  const hostSingle = realN(host) === 0, guestSingle = realN(guest) === 0;
  // svelte-ignore state_referenced_locally
  const gLabel = after(guest.name, host.name);

  // svelte-ignore state_referenced_locally
  let mode = $state(rom ? "folder" : "versions");
  // svelte-ignore state_referenced_locally
  let name = $state(folderName(host));
  let hostLabel = $state(/^v\s*\d/i.test(gLabel) ? "V1" : "Original");
  let guestLabel = $state(gLabel);
  // svelte-ignore state_referenced_locally
  let fname = $state(common(host.name, guest.name) || host.name);
  let error = $state("");
  let working = $state(false);
  // recomps: nothing moves (many a project's own tools look for their folder where it was)
  // svelte-ignore state_referenced_locally
  const stays = host.kind === "Recomp" && guest.kind === "Recomp" && guestSingle;

  const same = (a, b) => a.trim().toLowerCase() === b.trim().toLowerCase();
  const ready = $derived(
    mode === "versions" && stays
      ? !!guestLabel.trim()
      : mode === "versions"
      ? !rom && !!name.trim() && (!hostSingle || !!hostLabel.trim()) && (!guestSingle || !!guestLabel.trim()) && !(hostSingle && guestSingle && same(hostLabel, guestLabel))
      : room && !!fname.trim(),
  );

  /** Move a game into a folder (a whole game in versions, with all of them). */
  const moveTo = (g, path, n) =>
    (g.versions?.length ?? 0) > 0 ? api.relocateTitle(g.id, g.kind, path, n) : api.relocate(g.version_id ?? g.id, g.kind, path, n, g.version_folder ?? "");

  async function versions() {
    if (stays) {
      const p = guest.soft?.place;
      await api.placeSet(guest.id, { group: p?.group ?? "", name: p?.name ?? "", version_of: host.id, label: guestLabel.trim() });
      return ondone({ text: `${guest.name} is in ${host.name}'s version list now`, open: host.id });
    }
    const id = await api.makeVersions(host.id, guest.id, name.trim(), hostLabel.trim(), guestLabel.trim());
    ondone({ text: `${name.trim()} has ${guest.name} as ${guestSingle ? "a version" : "versions"} now: pick one to play on its page`, ids: { [host.id]: id, [guest.id]: id }, open: id });
  }

  async function folder() {
    const f = fname.trim();
    const path = parent ? `${parent}/${f}` : f;
    // a game called like the new folder, in the same place: one of these two steps aside first
    const clash = games.find((g) => g.kind === host.kind && realFolder(g) === parent && same(folderName(g), f));
    if (clash && clash.id !== host.id && clash.id !== guest.id) throw `${clash.name} is called that already: pick another name for the folder`;
    const now = { [host.id]: host, [guest.id]: guest };
    if (clash) {
      const aside = await moveTo(clash, parent, `${folderName(clash)} (moving)`);
      now[clash.id] = { ...clash, id: aside, version_id: undefined, version_folder: "" };
    }
    await api.folderMake(host.kind, path);
    const ids = {};
    for (const g of [host, guest]) {
      ids[g.id] = await moveTo(now[g.id], path, folderName(g));
      // it's shown where it was put now, not where it was placed softly
      if (g.soft?.place) await api.placeSet(ids[g.id], null);
    }
    ondone({ text: `Made the folder ${shownPath(path)} with ${host.name} and ${guest.name}`, ids, folder: { kind: host.kind, path } });
  }

  async function go() {
    error = "";
    working = true;
    try {
      await (mode === "versions" ? versions() : folder());
    } catch (e) {
      error = String(e);
    } finally {
      working = false;
    }
  }
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && !working && onclose()} />

<div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && !working && onclose()}>
  <div class="modal">
    <header>
      <h2>{guest.name} with {host.name}</h2>
      <button class="btn ghost" disabled={working} onclick={onclose}>✕</button>
    </header>
    <div class="body">
      <div class="kinds">
        <button class="kind" class:on={mode === "versions"} disabled={rom} onclick={() => (mode = "versions")}>
          <b>Versions of one game</b><br /><span class="faint">{stays ? "one tile with a version list; you pick the one to play" : "one page and one Steam entry; you pick the version to play"}</span>
        </button>
        <button class="kind" class:on={mode === "folder"} disabled={!room} onclick={() => (mode = "folder")}>
          <b>A folder with both</b><br /><span class="faint">they stay games of their own, side by side in a folder</span>
        </button>
      </div>
      {#if rom}<p class="faint small">Emulator games aren't kept in versions; they can share a folder.</p>{/if}
      {#if !room}<p class="faint small">{shownPath(parent)} is two folders deep already, so no folder fits in it. Drag both onto a folder instead.</p>{/if}

      {#if mode === "versions" && stays}
        <label class="field"><span>{guest.name} is called, in the list</span><input class="input" bind:value={guestLabel} disabled={working} /></label>
        <p class="faint small">Nothing moves: both keep their folder, saves, pictures and Steam entry.</p>
      {:else if mode === "versions"}
        <label class="field"><span>The game's name</span><input class="input" bind:value={name} disabled={working} /></label>
        <div class="fields">
          {#if hostSingle}
            <label class="field"><span>{host.name} becomes the version</span><input class="input" bind:value={hostLabel} disabled={working} /></label>
          {:else}
            <div class="field"><span>{host.name}</span><p class="faint keep">keeps its {realN(host)} versions</p></div>
          {/if}
          {#if guestSingle}
            <label class="field"><span>{guest.name} becomes the version</span><input class="input" bind:value={guestLabel} disabled={working} /></label>
          {:else}
            <div class="field"><span>{guest.name}</span><p class="faint keep">brings its {realN(guest)} versions, with their names</p></div>
          {/if}
        </div>
        {#if hostSingle && guestSingle && same(hostLabel, guestLabel)}<p class="error">Give the two versions different names.</p>{/if}
        <p class="faint small">The folders really move on the shelf, into <span class="mono">{shownPath(parent)} › {name.trim() || "…"}</span>, with their saves, pictures and the copies on this PC.
          Steam keeps {host.name}'s entry and its play time; {guest.name}'s own Steam entry goes the next time Steam's library is updated.</p>
      {:else}
        <label class="field"><span>Folder name</span><input class="input" bind:value={fname} disabled={working} /></label>
        <p class="faint small">A new folder in <span class="mono">{shownPath(parent)}</span>. Both games move into it with everything they have; their Steam entries stay.</p>
      {/if}
      {#if error}<p class="error">{error}</p>{/if}
    </div>
    <footer>
      <button class="btn" disabled={working} onclick={onclose}>Cancel</button>
      <button class="btn primary" disabled={working || !ready} onclick={go}>{working ? (stays && mode === "versions" ? "One moment…" : "Moving…") : mode === "versions" ? "Make versions" : "Make the folder"}</button>
    </footer>
  </div>
</div>

<style>
  .kinds { display: flex; gap: 8px; margin: 4px 0 14px; }
  .kind { flex: 1; text-align: left; line-height: 1.4; padding: 10px 14px; border-radius: var(--r); border: 1px solid var(--line-2); background: var(--bg-2); color: var(--text); cursor: pointer; }
  .kind .faint { font-size: 12px; }
  .kind.on { border-color: var(--accent); background: rgba(var(--accent-rgb), .12); }
  .kind:disabled { opacity: .45; cursor: default; }
  .fields { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; margin-top: 12px; }
  .keep { margin: 8px 0 0; font-size: 13px; }
  .small { font-size: 12px; margin-top: 10px; }
  footer { display: flex; gap: 8px; justify-content: flex-end; }
</style>
