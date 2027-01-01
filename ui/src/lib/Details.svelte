<script>
  import { api, human, pickFile } from "./api.js";
  import Cover from "./Cover.svelte";
  import ArtPicker from "./ArtPicker.svelte";
  import Gallery from "./Gallery.svelte";
  import Move from "./Move.svelte";
  import Mods from "./Mods.svelte";
  import Extras from "./Extras.svelte";
  import Kept from "./Kept.svelte";
  import Saves from "./Saves.svelte";
  import Programs from "./Programs.svelte";
  import { isProgram } from "./folders.js";
  import Icon from "./Icon.svelte";
  import { me } from "./me.svelte.js";

  let { game, status, jobs = [], hasKey, allTags = [], allGames = [], onopen = () => {}, tab = "overview", ontab, onnav, ondroptarget, onchanged, onmoved } = $props();
  // a game kept in versions: the page is always one version's, the one picked in the Version
  // menu (at first the one Play uses). Each has its own pictures, about and screenshots; what it
  // leaves empty comes from the newest version. Play starts the version shown.
  let viewFor = $state({ id: null, ver: null });
  // its real versions (folders), without games placed here softly
  const real = $derived((game.versions ?? []).filter((v) => !v.soft && v.folder));
  // work running on this game or one of its versions: only the buttons it would get in the way of wait
  const mine = $derived(jobs.filter((j) => !j.done && j.game && (j.game === game.id || j.game.startsWith(game.id + "/"))));
  // moving, renaming, taking it off the shelf, making versions: these wait for all of it
  const busy = $derived(mine.length > 0);
  const waitFor = $derived(mine.length ? `Waits until “${mine[0].title}” is done` : "");
  // one version's own buttons (play, copy, remove, verify, re-download) wait only for work on that
  // version or on the whole game: another version being added doesn't get in their way
  const busyOn = (id, fine = ["add"]) => mine.some((j) => j.what !== "kept" && !fine.includes(j.what) && (j.game === id || j.game === game.id));
  // adding or removing mods waits only for work that replaces the game's files
  const modsWait = $derived(busyOn(targetId, ["add", "mod", "copy"]));
  // its extras are beside the game: they wait only while it's moved or taken off the shelf
  const keptWait = $derived(mine.some((j) => ["move", "trash"].includes(j.what)));
  // versions with a folder of their own (a recomp's other version): each has its own page, with the
  // same list on it. `head`: the game whose list it is
  const head = $derived((game.soft?.place?.version_of && allGames.find((x) => x.id === game.soft.place.version_of)) || game);
  const inList = $derived(head.id !== game.id);
  const softs = $derived((head.versions ?? []).filter((v) => v.soft));
  const headReal = $derived((head.versions ?? []).filter((v) => !v.soft && v.folder));
  // the whole list: its real versions (or the game itself), then the others
  const family = $derived(softs.length || headReal.length ? [...(headReal.length ? headReal : (head.versions ?? []).filter((v) => !v.soft)), ...softs] : []);
  const picked = $derived(viewFor.id === game.id ? viewFor.ver : null);
  const viewed = $derived(real.length ? (real.find((v) => v.id === picked) ?? real.find((v) => v.id === game.version_id) ?? real[0]) : null);
  const ver = $derived(viewed?.id ?? null);
  const shown = $derived(viewed ? { ...game, art: viewed.art } : game);
  function view(id) {
    viewFor = { id: game.id, ver: id };
    editing = null;
    updateMsg = "";
  }
  const nowId = $derived(inList ? game.id : (viewed?.id ?? game.id));
  const nowLabel = $derived(family.find((v) => v.id === nowId)?.label ?? viewed?.label ?? "");
  // the Version menu: a version shows its page (one with its own folder opens its own)
  function showVersion(v) {
    if (v.soft) return v.id !== game.id && onopen(v.id);
    if (!inList) return v.folder && view(v.id);
    viewFor = { id: head.id, ver: v.folder ? v.id : null };
    onopen(head.id);
  }
  function pickVersion(sel) {
    const v = family.find((x) => x.id === sel.value);
    if (v) showVersion(v);
  }
  let adding = $state(null); // the Add version dialog
  // "versions" that start different programs are usually different games (an engine's folder
  // full of fan games, a collection): say so, once, with the button to show them separately
  const programs = $derived([...new Set(real.map((v) => (v.program ?? "").split(/[\/\\]/).pop().toLowerCase()).filter(Boolean))]);
  const looksLikeGames = $derived(real.length >= 3 && programs.length >= Math.max(3, Math.ceil(real.length / 2)));
  let tagging = $state(null); // the collection name being typed
  async function addTag() {
    const t = (tagging ?? "").trim();
    if (!t) return;
    await run(api.tagsSet(game.id, [...(game.tags ?? []), t]));
    tagging = null;
    onchanged();
  }
  async function addVersion() {
    const a = $state.snapshot(adding);
    error = "";
    try {
      if (a.how === "here") {
        const g = canJoin.find((x) => x.id === a.game);
        // (its own name and group stay with it)
        await api.placeSet(a.game, { group: g?.soft?.place?.group ?? "", name: g?.soft?.place?.name ?? "", version_of: head.id, label: a.version.trim() });
        adding = null;
        await onchanged();
        return;
      }
      await api.addVersion(game.id, a.version.trim(), a.current.trim(), a.how === "file" ? a.source : null, a.how === "link" ? a.url.trim() : null);
      adding = null;
    } catch (e) {
      error = String(e);
    }
  }
  // games that can go into this list as they are: of the same kind, without versions of their own
  const canJoin = $derived(allGames.filter((g) => g.kind === head.kind && g.id !== head.id && !g.versions?.length).sort((a, b) => (b.group === head.group) - (a.group === head.group) || a.name.localeCompare(b.name)));
  const restOf = (name) => (name.toLowerCase().startsWith(head.name.toLowerCase()) && name.slice(head.name.length).replace(/^[\s\-_:.–—]+/, "").trim()) || name;
  const addStart = () => ({ version: "", current: "", source: "", url: "", game: "", how: head.kind === "Recomp" || softs.length ? "here" : "file" });
  // files dropped while the Add version dialog is open are the new version
  $effect(() => {
    if (!adding) return;
    ondroptarget((paths) => {
      if (paths?.[0] && adding) {
        adding.source = paths[0];
        adding.how = "file";
      }
    });
    return () => ondroptarget(null);
  });
  let moving = $state(false);
  let updateMsg = $state("");
  // a game that updates itself: what the shelf has, and what its update server said
  let ownState = $state(null); // { id, here }
  const own = $derived(ownState?.id === targetId ? ownState.here : null);
  let news = $state(null);
  let newsMsg = $state("");
  const newer = $derived(news && news.latest_seq > news.seq);
  // reloaded when an update or undo of it ends
  const updating = $derived(jobs.some((j) => !j.done && j.what === "update" && j.game === targetId));
  $effect(() => {
    const id = targetId;
    if (game.kind === "Steam") return;
    if (updating) return;
    api.ownUpdater(id).then((h) => {
      if (id !== targetId) return;
      // another game, or another version on the shelf now: what was said is old news
      if (ownState?.id !== id || !h || ownState.here?.seq !== h.seq) { news = null; newsMsg = ""; }
      ownState = { id, here: h };
    }).catch(() => (ownState = null));
  });
  async function checkOwn() {
    newsMsg = "Asking the game's update server…";
    news = null;
    try {
      news = await api.ownUpdateCheck(targetId);
      newsMsg = ownText(news);
    } catch (e) {
      newsMsg = String(e);
    }
  }
  const mb = (b) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.max(1, Math.round(b / 1e6))} MB`);
  const dayOf = (d) => (d ?? "").split(" ")[0];
  function ownText(n) {
    if (n.latest_seq <= n.seq) return `Up to date: ${n.version} is the newest version${n.date ? ` (${dayOf(n.date)})` : ""}.`;
    let t = `${n.latest} is out${n.date ? ` (${dayOf(n.date)})` : ""}: ${n.files} files to download (${mb(n.bytes)})`;
    if (n.removed) t += `, ${n.removed} to remove`;
    if (n.kept) t += `; ${n.kept} changed saves stay as they are`;
    return t + ".";
  }
  let redl = $state(null); // the re-download dialog
  // the Remove from shelf dialog: { all } (all: the game with all its versions, not just the one shown)
  let trashing = $state(null);
  async function toTrash() {
    const all = trashing.all || real.length < 2;
    trashing = null;
    error = "";
    try {
      await api.trashRemove(game.id, all ? null : viewed?.id ?? null);
    } catch (e) {
      error = String(e);
    }
  }
  let editing = $state(null); // a copy of the info while it's being edited
  let info = $state(null);
  let picking = $state(null); // which picture is being chosen
  let error = $state("");

  // which game and version `info` is for: a slow answer for one picked before doesn't replace
  // a newer one, and Edit waits for the version shown (it would save the wrong text onto it)
  const infoKey = $derived(`${game.id}|${ver ?? ""}`);
  const ready = $derived(info?.key === infoKey);
  async function loadInfo() {
    const key = infoKey;
    try {
      const d = await api.details(game.id, ver);
      if (key !== infoKey) return;
      info = { ...d, key };
      if (d.store_due) lookAtStore(key);
    } catch (e) {
      error = String(e);
    }
  }
  // a Steam game whose store page wasn't read yet: now (once; without internet it says so)
  let store = $state({ key: null, state: "" }); // state: "asking", "away" or ""
  async function lookAtStore(key) {
    if (store.key === key) return;
    store = { key, state: "asking" };
    let state = "";
    try {
      // its text, and maybe a sharper cover
      if (await api.storeLook(game.id)) onchanged();
    } catch {
      state = "away";
    }
    if (store.key !== key) return;
    store = { key, state };
    if (key === infoKey && !state) loadInfo();
  }
  const storeState = $derived(store.key === infoKey ? store.state : "");
  $effect(() => {
    game.id;
    ver;
    loadInfo();
  });
  // pictures dropped on this page become screenshots (the artwork picker takes over while open)
  $effect(() => {
    if (picking || moving || game.kind === "Steam") return;
    ondroptarget(async (paths) => {
      const pics = paths.filter((p) => /\.(png|jpe?g|webp|bmp|gif)$/i.test(p));
      if (!pics.length) return;
      await run(api.screenshotsAdd(game.id, pics, viewed?.id ?? null));
      loadInfo();
    });
    return () => ondroptarget(null);
  });
  // the boxes start with the text shown (for a version: its own, or the newest version's);
  // saving makes it this version's own, and no other version changes
  function startEdit(from = null) {
    const src = { ...info.info, ...(from ?? {}) };
    editing = { ...src, links: [...(src.links ?? [])], linksText: (src.links ?? []).join("\n") };
  }
  // the game's text from before it was kept in versions, taken as this version's own
  function useSeries() {
    const s = info.series;
    const take = {};
    for (const k of ["description", "developer", "released", "page"]) if (s[k]?.trim()) take[k] = s[k];
    if (s.links?.length) take.links = s.links;
    startEdit(take);
  }
  async function saveInfo() {
    const i = $state.snapshot(editing);
    i.links = (i.linksText ?? "").split("\n").map((l) => l.trim()).filter(Boolean);
    delete i.linksText;
    if (viewed) {
      for (const k of ["description", "developer", "released", "page", "download"]) i[k] = (i[k] ?? "").trim();
    }
    error = "";
    try {
      await api.infoSave(game.id, i, ver);
      editing = null;
    } catch (e) {
      error = String(e);
    }
    onchanged();
    loadInfo();
  }

  async function run(p) {
    error = "";
    try {
      await p;
    } catch (e) {
      error = String(e);
    }
  }

  const addsFirst = "Not in Steam yet: Play asks to add it, then starts it";
  // (one that can't be played though it has a program: that's for another system)
  const packed = $derived((viewed ?? game).packed);
  const noProgram = $derived(
    packed ? "It's still packed (it couldn't be unpacked): download it, then unpack it yourself"
      : !(viewed ?? game).program ? "No program to start was found in its folder"
      : me.guest ? "No program for this system yet: whoever keeps this shelf can add one"
      : "No program for this system yet: add one below, under Programs",
  );

  const arts = [
    { id: "cover", label: "Cover", hint: "Portrait, 600 × 900", ratio: "2 / 3" },
    { id: "hero", label: "Banner", hint: "Wide, 1920 × 620", ratio: "31 / 10" },
    { id: "logo", label: "Logo", hint: "Transparent PNG", ratio: "16 / 9" },
    { id: "icon", label: "Icon", hint: "Square", ratio: "1 / 1" },
  ];
  const kindText = $derived(
    game.kind === "Steam" ? "Steam" : game.kind === "Rom" ? `Emulator · ${game.system}` : game.platform === "Linux" || game.platform === "Mac" ? game.platform : me.os === "linux" ? "Windows · Proton" : "Windows",
  );
  // a game kept in several versions: Play uses the one chosen here (or the newest)
  let picker = $state(null);
  const newest = $derived(real[0]);
  // the version Verify, Check for update and Re-download work on: the one shown
  const target = $derived(viewed);
  const targetId = $derived(target?.id ?? game.id);
  async function markNewest() {
    error = "";
    try {
      const undo = game.newest_marked && target?.id === newest?.id;
      await api.setNewest(game.id, undo ? "" : target.folder);
      onchanged();
    } catch (e) {
      error = String(e);
    }
  }
  const day = (secs) => new Date(secs * 1000).toISOString().slice(0, 10);

  async function separate(yes) {
    error = "";
    try {
      await api.setSeparate(game.version_id ?? game.id, yes);
      await onchanged();
      // the entry's id changes: back to the list it was in
      onnav(game.kind, yes ? { group: game.name } : { group: "" });
    } catch (e) {
      error = String(e);
    }
  }

  // pictures and text can be changed (what's chosen for a Steam game replaces Steam's own);
  // without the shelf they're kept on this PC and sent when it's back. Moving and renaming need
  // the shelf, and Steam's games stay where they are.
  const ofSteam = $derived(game.kind === "Steam");
  // (a guest names and places games on its own PC: the shelf isn't needed for that)
  const canMove = $derived(!ofSteam && (me.guest || status.shelf_online));
  // which picture is being chosen, and for whom: the version shown, or (for Steam's entry) the game
  let pickVer = $state(null);
  function pick(art, forGame = false) {
    picking = art;
    pickVer = forGame ? null : ver;
  }
  const kindFilter = $derived(
    game.kind === "Rom" ? { group: game.group } : game.kind === "Steam" ? {} : { filter: game.platform === "Linux" ? "linux" : "windows" },
  );
  const canRestore = $derived(["OnlyShelf", "ShelfNewer", "Unknown"].includes(game.fresh_code));

  // Play ▾: which version to play
  const choices = $derived(family);
  // the one Play starts from the tile (and, of its real versions, Steam's entry)
  const playsId = $derived(head.tile?.id ?? head.version_id);
  let playMenu = $state(null); // where the menu opens: { x, y }
  let playBox = $state(null);
  function togglePlayMenu() {
    if (playMenu) return (playMenu = null);
    const r = playBox.getBoundingClientRect();
    // drawn on the page's top level (the banner would cut it off), under the button,
    // above it when there's no room below
    const below = window.innerHeight - r.bottom > Math.min(360, choices.length * 44 + 20);
    playMenu = { x: Math.max(8, Math.min(r.left, window.innerWidth - 330)), y: below ? r.bottom + 6 : null, up: below ? null : window.innerHeight - r.top + 6 };
  }
  // Play starts the version shown; Steam's entry starts it from then on (the newest: whichever
  // is newest from then on). One with a folder of its own has its own Steam entry.
  // A game Steam doesn't have yet: ask to add it, with Steam restarting for it.
  let toSteam = $state(null); // { id, name }
  const steamBusy = $derived(jobs.some((j) => !j.done && j.what === "steam"));
  async function start(id, name) {
    if ((await api.play(id)) === false) toSteam = { id, name };
  }
  async function playVersion(v) {
    if (v.soft) return run(start(v.id, v.label));
    await run(
      (async () => {
        if (v.folder && v.id !== head.version_id) {
          await api.setVersion(head.id, v.id === headReal[0]?.id ? "" : v.folder);
          await onchanged();
        }
        await start(head.id, head.name);
      })(),
    );
  }
  async function playPick(v) {
    playMenu = null;
    await playVersion(v);
    if (!toSteam && !error) showVersion(v);
  }
  function closeMenu(e) {
    if (!playMenu) return;
    if (e.type === "keydown" && e.key !== "Escape") return;
    if (e.type === "pointerdown" && (e.target.closest?.(".playmenu") || playBox?.contains(e.target))) return;
    playMenu = null;
  }
</script>

<svelte:window onpointerdown={closeMenu} onkeydown={closeMenu} onresize={() => (playMenu = null)} />

<div class="page">
  <div class="hero">
    {#if shown.art.hero}
      <img class="bg" src={shown.art.hero} alt="" />
    {:else if shown.art.cover}
      <img class="bg blur" src={shown.art.cover} alt="" />
    {:else}
      <div class="bg plain"></div>
    {/if}
    <div class="shade"></div>
    <div class="heroInner">
      <button class="poster edit" onclick={() => pick("cover")} title={viewed ? `Change ${viewed.label}'s cover` : "Change the cover"}>
        <Cover game={shown} size="big" /><span class="pen">✎ Cover{viewed ? ` of ${viewed.label}` : ""}</span>
      </button>
      <div class="headline">
        {#if shown.art.logo}
          <button class="logoBtn edit" onclick={() => pick("logo")} title={viewed ? `Change ${viewed.label}'s logo` : "Change the logo"}>
            <img class="logo" src={shown.art.logo} alt={game.name} /><span class="pen">✎ Logo{viewed ? ` of ${viewed.label}` : ""}</span>
          </button>
        {:else if canMove}
          <button class="titleBtn edit" onclick={() => (moving = true)} title={me.guest ? "Another name, or another group, on this PC" : "Rename it, or move it to another group"}>
            <h1>{game.name}</h1><span class="pen">✎</span>
          </button>
        {:else}
          <h1>{game.name}</h1>
        {/if}
        <div class="meta">
          <button class="pill link" onclick={() => onnav(game.kind)} title="All {game.kind_label}">{game.kind_label}</button>
          {#if game.group}<button class="pill link" onclick={() => onnav(game.kind, { group: game.group })} title="Everything in {game.group}">{game.group}</button>{/if}
          {#if family.length > 1}<button class="pill ver link" onclick={() => picker?.focus()} title="Pick the version to show and play">{family.length} versions</button>{/if}
          <button class="pill link" onclick={() => onnav(game.kind, kindFilter)} title="More like this">{kindText}</button>
          {#if game.size}<span class="pill">{human(game.size)}</span>{/if}
          {#if game.kind === "Steam"}
            <button class="pill link" onclick={() => onnav("Steam")}><span class="dot" class:good={game.fresh_code === "Same"} class:warn={game.fresh_code !== "Same"}></span>{game.fresh}</button>
          {:else if game.on_pc}
            <button class="pill link" onclick={() => onnav("pc")} title="Everything on this PC"><span class="dot good"></span>On this PC</button>
          {:else}
            <button class="pill link" onclick={() => onnav(game.kind, { filter: "shelf" })} title="Everything that's only on the shelf"><span class="dot"></span>On the shelf</button>
          {/if}
          {#if packed}<span class="pill" title={noProgram}>📦 Packed: download only</span>{/if}
        </div>
        {#if game.kind !== "Steam"}
          <div class="tags">
            {#each game.tags ?? [] as t}
              <span class="tag"><button class="tagName" onclick={() => onnav("tags", { group: t })} title="Everything in {t}">🏷 {t}</button>{#if !ofSteam}<button class="tagX" title="Take it out of {t}" onclick={() => run(api.tagsSet(game.id, (game.tags ?? []).filter((x) => x !== t)).then(onchanged))}>✕</button>{/if}</span>
            {/each}
            {#if !ofSteam}
              {#if tagging !== null}
                <input class="input tagIn" list="sf-tags" placeholder="Collection name" bind:value={tagging} onkeydown={(e) => { if (e.key === "Enter") addTag(); if (e.key === "Escape") tagging = null; }} />
                <datalist id="sf-tags">{#each allTags.filter((t) => !(game.tags ?? []).includes(t)) as t}<option value={t}></option>{/each}</datalist>
                <button class="btn small" disabled={!tagging.trim()} onclick={addTag}>Add</button>
              {:else}
                <button class="tagAdd" onclick={() => (tagging = "")} title="Put it in a collection: a group by name only, nothing moves on the shelf{me.guest ? '. Yours are only on this PC' : ''}">＋ Collection</button>
              {/if}
            {/if}
          </div>
        {/if}
        {#if game.soft && !inList}
          {@const p = game.soft.place}
          <div class="softnote">
            <span>↗ Placed softly {p.version_of ? `as a version of ${allGames.find((x) => x.id === p.version_of)?.name ?? p.version_of}` : `in ${p.group}`}: its folder is still <span class="mono">{game.soft.group}/{game.soft.name}</span>.</span>
            {#if !me.guest}<button class="btn small" disabled={busy || !status.shelf_online} onclick={() => run(api.placeMakeReal(game.id).then((id) => onmoved(id)))} title="Move the folder to where it's shown">Make it real</button>{/if}
            <button class="btn small ghost" disabled={busy} onclick={() => run(api.placeSet(game.id, null).then(onchanged))} title="Show it where its folder is">Undo</button>
          </div>
        {/if}
        {#if looksLikeGames && !ofSteam && !me.guest}
          <div class="hint">
            These {real.length} "versions" start {programs.length} different programs ({programs.slice(0, 3).join(", ")}{programs.length > 3 ? "…" : ""}). If they're different games, show each as a game of its own:
            <button class="btn small" disabled={busy || !status.shelf_online} onclick={() => run(api.setSeparate(game.id, true).then(onchanged))}>Show them as separate games</button>
          </div>
        {/if}
        {#if family.length}
          <div class="vpick">
            <span class="faint">Version</span>
            <select class="input" bind:this={picker} value={nowId} onchange={(e) => pickVersion(e.currentTarget)}
              title="Shows that version: its pictures, About, screenshots and files. Play starts it. ★ the newest · ▶ the one Play starts from the library">
              {#each family as v (v.id)}
                <option value={v.id}>{v.label}{headReal.length && v.id === headReal[0].id ? " ★" : ""}{v.id === playsId ? " ▶" : ""}{v.built ? ` · ${day(v.built)}` : ""}{v.on_pc ? " · on this PC" : ""}{v.playable || v.packed ? "" : " · no program found"}{v.old ? " · old" : ""}</option>
              {/each}
            </select>
            {#if inList}
              <button class="btn small ghost" disabled={busy || (!me.guest && !status.shelf_online)} onclick={() => run(api.placeSet(game.id, null).then(onchanged))}
                title="Take it out of this list: it's a game of its own in the library again. Nothing moves">Not a version?</button>
              {#if !me.guest && game.kind !== "Recomp"}<button class="btn small ghost" disabled={busy || !status.shelf_online} onclick={() => run(api.placeMakeReal(game.id).then((id) => onmoved(id)))}
                title="Move its folder into {head.name}'s: one Steam entry for all of them">Move its folder there</button>{/if}
            {:else if real.length && !me.guest}
            <button class="btn small ghost" disabled={busy || !status.shelf_online} onclick={() => separate(true)}
              title="These folders are different games, not versions of {game.name}: list each one on its own">Different games?</button>
            {/if}
          </div>
        {:else if game.in_collection && !me.guest}
          <div class="vpick">
            <button class="btn small ghost" disabled={busy || !status.shelf_online} onclick={() => separate(false)}
              title="The games in {game.group} are versions of one game: list them as one, with a version menu">Versions of one game?</button>
          </div>
        {/if}
        <div class="buttons">
          {#if choices.length > 1}
            <div class="playgroup" bind:this={playBox}>
              <button class="btn play" disabled={busyOn(viewed?.id ?? game.id, ["add", "mod", "saves"]) || !(viewed ?? game).playable} onclick={() => (viewed ? playVersion(viewed) : run(start(game.id, game.name)))}
                title={!(viewed ?? game).playable ? noProgram : !game.steam_id ? addsFirst : viewed ? `Start ${viewed.label} in Steam${viewed.id === game.version_id ? "" : " (Steam's entry starts it from now on)"}` : `Start ${nowLabel || game.name} in Steam`}><Icon name="play" /> Play{nowLabel ? ` ${nowLabel}` : ""}</button>
              <button class="btn play more" aria-haspopup="menu" aria-expanded={!!playMenu} onclick={togglePlayMenu} title="Choose which version to play">▾</button>
            </div>
          {:else if game.steam_id}
            <button class="btn play" onclick={() => run(start(game.id, game.name))}><Icon name="play" /> Play</button>
          {:else if game.kind !== "Steam" && !packed}
            <button class="btn play" disabled={!game.playable || busyOn(game.id)} onclick={() => run(start(game.id, game.name))}
              title={game.playable ? addsFirst : noProgram}><Icon name="play" /> Play</button>
          {/if}
          {#if game.kind === "Steam"}
            {#if !me.guest}
            <button class="btn" disabled={busyOn(game.id) || status.steam_running || !canRestore || !status.shelf_online} onclick={() => run(api.install(game.id))}
              title={status.steam_running ? "Quit Steam first" : "Install this version into Steam, for when Steam's servers are down"}><Icon name="download" /> Install from shelf</button>
            {/if}
            {#if !me.guest}
            <button class="btn" disabled={busyOn(game.id) || game.fresh_code !== "PcNewer" || !status.shelf_online} onclick={() => run(api.archiveUpload(game.id))}
              title="This PC has a newer version: put it on the shelf too">⬆ Copy to shelf</button>
            {/if}
          {:else if viewed}
            {#if viewed.on_pc}
              <button class="btn danger" disabled={busyOn(viewed.id)} onclick={() => run(api.remove(viewed.id))} title={me.guest ? "Your saves stay on this PC." : "Saves go to the shelf first."}><Icon name="remove" /> Remove {viewed.label} from PC</button>
            {:else}
              <button class="btn" disabled={busyOn(viewed.id) || !status.shelf_online || !(viewed.playable || viewed.packed)} onclick={() => run(api.install(viewed.id))}><Icon name="download" /> {viewed.packed ? "Download" : "Copy"} {viewed.label} to this PC</button>
            {/if}
          {:else if game.on_pc}
            <button class="btn danger" disabled={busyOn(game.id)} onclick={() => run(api.remove(game.id))}
              title="{me.guest ? 'Your saves stay on this PC' : 'Saves go to the shelf first'}. It stays in Steam and copies again when you press Play."><Icon name="remove" /> Remove from PC</button>
          {:else}
            <button class="btn" disabled={busyOn(game.id) || !status.shelf_online || !(game.playable || game.packed)} onclick={() => run(api.install(game.id))}><Icon name="download" /> {game.packed ? "Download to this PC" : "Copy to this PC"}</button>
          {/if}
          {#if isProgram(game.kind) && !me.guest && !(inList && headReal.length)}
            <button class="btn" disabled={!status.shelf_online} onclick={() => (adding = addStart())}
              title="Add another version of {head.name}: a game that's here already, a file, a folder, or its download link"><Icon name="add" /> Add version</button>
          {/if}
          {#if game.kind !== "Steam" && me.guest}
            <button class="btn" disabled={busy} onclick={() => (moving = true)} title={busy ? waitFor : "Give it another name, or show it in another group. Only on this PC"}><Icon name="edit" /> Rename / Place</button>
          {:else if game.kind !== "Steam"}
            <button class="btn" disabled={busy || !status.shelf_online} onclick={() => (moving = true)} title={busy ? waitFor : "Move it to another group, or rename it"}><Icon name="edit" /> Move / Rename</button>
            <button class="btn danger ghost" disabled={busy || !status.shelf_online} onclick={() => (trashing = { all: real.length < 2 })}
              title={busy ? waitFor : "Take it off the shelf: it waits in the shelf's trash for 30 days (Settings > Trash puts it back)"}><Icon name="remove" /> Remove from shelf</button>
          {/if}
        </div>
        {#if error}<p class="error">{error}</p>{/if}
      </div>
    </div>
  </div>

  <nav class="tabs">
    <button class:on={tab === "overview"} onclick={() => ontab("overview")}>Overview</button>
    <button class:on={tab === "art"} onclick={() => ontab("art")}>Artwork</button>
    <button class:on={tab === "history"} onclick={() => ontab("history")}>History</button>
  </nav>

  <div class="content">
    {#if tab === "overview"}
      <div class="box about">
        <div class="head">
          <h4>About{viewed ? ` ${viewed.label}` : ""}</h4>
          {#if !editing}
            <div class="row">
              {#if info?.mine?.text}<button class="btn small ghost" disabled={!ready} onclick={() => run(api.mineReset(game.id, ver, "text").then(() => { onchanged(); loadInfo(); }))} title="Take away what you changed here, and show the shelf's text">Back to the shelf's text</button>{/if}
              <button class="btn small" disabled={!ready || storeState === "asking"} onclick={() => startEdit()}>Edit</button>
            </div>
          {/if}
        </div>
        {#if editing}
          {@const inh = info?.inherited ?? {}}
          <div class="edit">
            {#if viewed}<p class="faint small">Only {viewed.label} changes: the other versions keep what they show.{viewed.id !== newest?.id ? ` A box left empty shows ${newest?.label}'s (the newest), in grey.` : ""}</p>{/if}
            {#if ofSteam}<p class="faint small">What you change here is yours and stays. A box left empty, or as it is, shows Steam's text.</p>{/if}
            {#if me.guest}<p class="faint small">This changes on this PC only. What you leave as it is keeps following the shelf.</p>
            {:else if !status.shelf_online}<p class="faint small">The shelf is away: this is saved on this PC, and goes to the shelf when it's back.</p>{/if}
            <label class="field"><span>Description</span><textarea class="input" rows="5" bind:value={editing.description} placeholder={inh.description || "What is this game about?"}></textarea></label>
            <div class="two">
              <label class="field"><span>Made by</span><input class="input" bind:value={editing.developer} placeholder={inh.developer || ""} /></label>
              <label class="field"><span>Released</span><input class="input" bind:value={editing.released} placeholder={inh.released || "2024, or SAGE 2025"} /></label>
            </div>
            <div class="two">
              <label class="field"><span>Game page (SFGHQ, itch.io…)</span><input class="input mono" bind:value={editing.page} placeholder={inh.page || "https://sonicfangameshq.com/forums/showcase/…"} /></label>
              {#if !ofSteam}<label class="field"><span>Download link{viewed ? ` of ${viewed.label}` : ""} (MEGA, Google Drive, direct)</span><input class="input mono" bind:value={editing.download} placeholder={inh.download || "https://mega.nz/file/…"} /></label>{/if}
            </div>
            <label class="field"><span>Other links (one per line: website, video…)</span><textarea class="input mono" rows="2" bind:value={editing.linksText}></textarea></label>
            <div class="row">
              <button class="btn primary small" onclick={saveInfo}>Save</button>
              <button class="btn small" onclick={() => (editing = null)}>Cancel</button>
            </div>
          </div>
        {:else if info?.info?.description || info?.info?.developer || info?.info?.links?.length || info?.info?.page || info?.info?.download}
          {#if info.info.description}<p class="desc">{info.info.description}</p>{/if}
          <div class="facts">
            {#if info.info.developer}<span><span class="faint">Made by</span> {info.info.developer}</span>{/if}
            {#if info.info.released}<span><span class="faint">Released</span> {info.info.released}</span>{/if}
          </div>
          {#if info.info.links.length || info.info.page || info.info.download}
            <div class="row links">
              {#if info.info.page}<button class="btn small" onclick={() => api.open(info.info.page)}>↗ {info.info.page.startsWith("https://store.steampowered.com/") ? "Steam page" : "Game page"}</button>{/if}
              {#if info.info.download}<button class="btn small" onclick={() => api.open(info.info.download)}><Icon name="download" /> Download page</button>{/if}
              {#each info.info.links as l}<button class="btn small ghost" onclick={() => api.open(l)}>↗ {l.replace(/^https?:\/\/(www\.)?/, "").slice(0, 48)}</button>{/each}
            </div>
          {/if}
          {#if viewed && info.own && !info.own.description?.trim() && info.info.description && newest && viewed.id !== newest.id}
            <p class="faint small">{viewed.label} has no text of its own yet: this is {newest.label}'s, the newest. Edit gives {viewed.label} its own.</p>
          {/if}
        {:else}
          <p class="muted">
            {#if !ofSteam}No description yet. Press Edit to say what this game is, who made it, and where it's from.
            {:else if !info || storeState === "asking"}Reading its page in Steam's store…
            {:else if storeState === "away"}Steam's store can't be reached now. The description comes by itself later.
            {:else}Steam's store has no page for this game (any more). Press Edit to write a description yourself.{/if}
          </p>
        {/if}
        {#if viewed && info?.series && !editing && !info.own?.description?.trim()}
          <p class="faint small series">{game.name} has text from before it was kept in versions{info.series.description ? `: “${info.series.description.slice(0, 90).trim()}${info.series.description.length > 90 ? "…" : ""}”` : ""}. No version shows it.
            <button class="btn small" disabled={!ready} onclick={useSeries}>Use it for {viewed.label}…</button></p>
        {/if}
      </div>
      {#if game.kind !== "Steam" && info}
        <Gallery {game} shots={info.screenshots} page={info.info.page} version={viewed?.id ?? null} label={viewed?.label ?? ""} from={info.shots_from ?? null} offer={info.series_shots ?? 0} hidden={info.mine?.hidden ?? 0} onchanged={loadInfo} />
      {/if}
      <div class="cards">
        <div class="box">
          <h4>Where it is{viewed ? ` · ${viewed.label}` : ""}</h4>
          {#if info}
            <dl>
              {#if !me.guest}<dt>Shelf</dt><dd class="mono">{info.shelf_path}</dd>{/if}
              {#if info.local_path}<dt>This PC</dt><dd class="mono">{info.local_path}</dd>{/if}
              <dt>Saves</dt><dd class="mono">{info.saves_path}</dd>
            </dl>
            <div class="row">
              {#if status.shelf_online && !me.guest}<button class="btn small" onclick={() => api.open(info.shelf_path)}>Open on shelf</button>{/if}
              {#if (viewed ? viewed.on_pc : game.on_pc) && info.local_path}<button class="btn small" onclick={() => api.open(info.local_path)}>Open on PC</button>{/if}
              {#if (status.shelf_online || me.guest) && game.kind !== "Steam"}<button class="btn small" onclick={() => api.open(info.saves_path)}>Open saves</button>{/if}
            </div>
          {/if}
        </div>
        {#if isProgram(game.kind)}
          <Programs id={targetId} label={real.length > 1 ? (viewed?.label ?? "") : ""} program={viewed ? viewed.program : game.program} insteam={!!game.steam_id} {jobs} online={status.shelf_online} held={busyOn(targetId)} {waitFor}>
            {#if game.platform === "Windows" && me.os === "linux" && info}
              <label class="dlog" title="Proton writes everything the game does. Use it to find out why a game won't start; it makes 3D games very slow, and the log gets huge. It switches itself off when the game starts, so only that one run is logged in full.">
                <input type="checkbox" checked={info.detailed_log} onchange={(e) => run(api.detailedLogSet(game.id, e.currentTarget.checked).then(loadInfo))} />
                <span>Full Proton log for the next start only (to find problems: it makes games slow)</span>
              </label>
            {/if}
          </Programs>
        {:else}
          <div class="box">
            <h4>How it starts{viewed ? ` · ${viewed.label}` : ""}</h4>
            <dl>
              {#if game.kind === "Steam"}
                <dt>App id</dt><dd>{game.appid}</dd>
                <dt>Shelf build</dt><dd>{game.buildid}</dd>
              {:else}
                <dt>Program</dt><dd class="mono">{(viewed ? viewed.program : game.program) || "none found"}</dd>
                {#if info?.rom_command}<dt>Command</dt><dd class="mono">{info.rom_command}</dd>{/if}
                <dt>In Steam</dt><dd>{game.steam_id ? "yes" : "not yet: Update Steam library"}</dd>
              {/if}
            </dl>
          </div>
        {/if}
        {#if game.kind !== "Steam"}
          <div class="box">
            <h4>Files{viewed ? ` · ${viewed.label}` : ""}</h4>
            {#if real.length > 1}
              <div class="vtarget">
                <button class="btn small ghost" disabled={!target} onclick={markNewest}
                  title={game.newest_marked && target?.id === newest?.id ? "Work out the newest from names and dates again" : "Treat this version as the newest: first in the list, and what Play uses unless you chose another"}>
                  {game.newest_marked && target?.id === newest?.id ? "★ Newest (marked) · undo" : "★ Mark as newest"}
                </button>
              </div>
            {/if}
            <p class="muted small">Like Steam's Verify integrity: checks the copy on this PC against the game's fingerprints and downloads any damaged or missing file again from the shelf. Settings and saves the game changed are kept.{#if !me.guest}{" "}The shelf itself only changes when you add or re-download the game. Not on this PC yet: the shelf copy is checked instead and patched from the download link.{/if}</p>
            <div class="row">
              <button class="btn small" disabled={busyOn(targetId) || !status.shelf_online || (me.guest && !(target ?? game).on_pc)} onclick={() => run(api.verify(targetId))}>✔ Verify</button>
              {#if !own && !me.guest}
                <button class="btn small" disabled={!info?.info?.download} title={info?.info?.download ? "" : "Add a download link under About > Edit"}
                  onclick={async () => { updateMsg = "Checking…"; try { updateMsg = await api.checkUpdate(targetId); } catch (e) { updateMsg = String(e); } }}>⟳ Check for update</button>
              {/if}
              {#if !me.guest}<button class="btn small" disabled={busyOn(targetId) || !status.shelf_online} onclick={() => (redl = { version: "", file: null })}><Icon name="download" /> {game.kind === "Recomp" ? "Update…" : "Re-download…"}</button>{/if}
            </div>
            {#if updateMsg}<p class="small note">{updateMsg}</p>{/if}
          </div>
          {#if own && !me.guest}
            <div class="box">
              <h4>Updates itself{own.version ? ` · ${own.version} on the shelf` : ""}</h4>
              <p class="muted small">
                This game has its own updater, and updates itself when you play it. Steam-Fan puts its new versions on the shelf, so every PC gets them: only the changed files, downloaded by the server from the game's own update server, each checked against the game's signed list. Saves someone changed stay as they are.
                {#if own.date}This version is from {dayOf(own.date)}.{/if}
                {#if own.held}Undone: new versions aren't put on by themselves until you press Update.{/if}
              </p>
              <div class="row">
                <button class="btn small" disabled={updating} onclick={checkOwn}>⟳ Check for update</button>
                {#if newer}
                  <button class="btn small primary" disabled={busyOn(targetId) || !status.shelf_online} title={busyOn(targetId) ? waitFor : ""}
                    onclick={() => { run(api.ownUpdate(targetId)); news = null; newsMsg = ""; }}><Icon name="download" /> Update to {news.latest}</button>
                {/if}
                {#if own.undo_to}
                  <button class="btn small ghost" disabled={busyOn(targetId) || !status.shelf_online} title={busyOn(targetId) ? waitFor : `Put ${own.undo_to} back on the shelf, as it was before the last update`}
                    onclick={() => { run(api.ownUpdateUndo(targetId)); news = null; newsMsg = ""; }}>↶ Undo update (back to {own.undo_to})</button>
                {/if}
              </div>
              {#if updating}<p class="small note">Updating…</p>{:else if newsMsg}<p class="small note">{newsMsg}</p>{/if}
              {#if newer && news.notes?.trim()}
                <details class="notes">
                  <summary>What's new in {news.latest}</summary>
                  <pre>{news.notes.trim()}</pre>
                </details>
              {/if}
            </div>
          {/if}
          {#if game.kind === "Rom"}
            <Extras id={targetId} {jobs} online={status.shelf_online} held={busyOn(targetId)} {waitFor} />
          {/if}
          {#if isProgram(game.kind)}
            <Mods id={targetId} label={real.length > 1 ? (viewed?.label ?? "") : ""} versions={real.filter((v) => v.id !== targetId)} {jobs} {ondroptarget} held={modsWait} {waitFor} />
          {/if}
          <Saves id={targetId} label={real.length > 1 ? (viewed?.label ?? "") : ""} {jobs} online={status.shelf_online} held={busyOn(targetId)} {waitFor} />
          <Kept id={targetId} label={real.length > 1 ? (viewed?.label ?? "") : ""} {jobs} online={status.shelf_online} {ondroptarget} held={keptWait} {waitFor} />
        {/if}
      </div>
    {:else if tab === "art"}
      <p class="muted">
        {#if viewed}Pictures of <b>{viewed.label}</b> alone. A picture it doesn't have comes from the newest version, then from {game.name}'s below.
        {:else if me.guest}The pictures come from the shelf. One you choose here is shown instead, on this PC only, and in this PC's Steam library too (after Steam restarts).
        {:else if ofSteam}{shown.art.cover || shown.art.hero || shown.art.logo ? "Without a picture of your own, Steam's is shown." : "Steam has no pictures of this game."} One you choose here is shown instead, in Steam's library too (after Steam restarts). It's kept on the shelf, so every PC gets it.
        {:else}Pictures are kept on the shelf, so every PC gets them, and copied into Steam's library too (Steam shows them after it restarts).{/if}
      </p>
      {#if viewed && me.guest}<p class="muted small">Ones you choose here are shown on this PC only.</p>{/if}
      {@render slots(shown.art, viewed && !me.guest ? viewed.own_art : (info?.art_on_shelf ?? []), false)}
      {#if viewed && info?.game_art}
        <h4 class="artsHead">{game.name} in Steam's library</h4>
        <p class="muted">Steam's entry for {game.name} shows these, whichever version it starts (after Steam restarts). A version with no picture of its own, whose newest version has none either, shows them too.</p>
        {@render slots(info.game_art, info.game_art_set ?? [], true)}
      {/if}
    {#snippet slots(pics, chosen, forGame)}
      <div class="arts">
        {#each arts.filter((a) => !ofSteam || a.id !== "icon") as a}
          {@const url = pics[a.id]}
          {@const own = chosen.includes(a.id)}
          <div class="slot">
            <div class="frame" style="aspect-ratio:{a.ratio}" class:logo={a.id === "logo"}>
              {#if url}<img src={url} alt={a.label} />{:else}<span class="faint">None yet</span>{/if}
            </div>
            <div class="slotBar">
              <div><b>{a.label}</b> <span class="faint">{a.hint}{me.guest ? (url && own ? " · yours, on this PC" : "") : viewed && !forGame && url && !own ? " · from the newest version or the game" : ofSteam && url && !own ? " · Steam's own" : ""}</span></div>
              <div class="row">
                <button class="btn small" onclick={() => pick(a.id, forGame)}>Change</button>
                {#if url && own}
                  <button class="btn small ghost" onclick={async () => { await run(api.artRemove(game.id, a.id, forGame ? null : ver)); onchanged(); loadInfo(); }}>{me.guest ? "Use the shelf's" : viewed && !forGame ? "Use the inherited one" : ofSteam ? "Use Steam's own" : "Remove"}</button>
                {/if}
              </div>
            </div>
          </div>
        {/each}
      </div>
    {/snippet}
    {:else}
      <div class="box">
        {#if info?.history?.length}
          <ul class="history">
            {#each info.history as [ts, msg]}<li><span class="faint">{ts}</span> {msg}</li>{/each}
          </ul>
        {:else}
          <p class="muted">Nothing yet.</p>
        {/if}
      </div>
    {/if}
  </div>
</div>

{#if redl}
  <div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && (redl = null)}>
    <div class="modal small">
      <header><h2>{game.kind === "Recomp" ? "Update" : "Download"} {game.name}{target ? ` (${target.label})` : ""}{game.kind === "Recomp" ? "" : " again"}</h2></header>
      <div class="body">
        <div class="redl-src">
          <label class="radio"><input type="radio" name="src" checked={!redl.file} disabled={!info?.info?.download} onchange={() => (redl.file = null)} /> <span><b>From its link</b><br /><span class="faint mono">{info?.info?.download || "no link yet: add it under About > Edit"}</span></span></label>
          <label class="radio"><input type="radio" name="src" checked={!!redl.file} onchange={async () => { const f = await pickFile({ archives: true }); redl.file = f; }} /> <span><b>Use a file I downloaded…</b><br /><span class="faint mono">{redl.file || "zip, 7z, rar… when the link needs a browser"}</span></span></label>
          {#if redl.file}<button class="btn small" onclick={async () => { const f = await pickFile({ archives: true }); if (f) redl.file = f; }}>Choose another file</button>{/if}
        </div>
        <hr />
        <label class="radio"><input type="radio" name="how" checked={!redl.asVersion} onchange={() => (redl.asVersion = false)} /> <span><b>Replace the shelf copy{target ? ` of ${target.label}` : ""}</b><br /><span class="faint">{game.kind === "Recomp" ? "For a new version, or a damaged copy. The new program takes the old one's place. What was set up from your console game stays, and so do saves, settings and mods. The copy on this PC gets the new files too." : "For a damaged copy. The old one is kept until the new one is in place; saves stay. The copy on this PC is removed (saves backed up first) and copied fresh on the next Play."}</span></span></label>
        <label class="radio"><input type="radio" name="how" checked={redl.asVersion} onchange={() => (redl.asVersion = true)} /> <span><b>Add as a new version</b><br /><span class="faint">{game.kind === "Recomp" ? "Keeps this one, adds the download beside it. The new one has to be set up from your console game again." : "For an update: keeps this one, adds the download beside it."}</span></span></label>
        {#if redl.asVersion}
          <label class="field"><span>Version name</span><input class="input" bind:value={redl.version} placeholder="e.g. V 0.8" /></label>
        {/if}
        <p class="faint small">Direct links (forum attachments, GitHub, itch.io files), Google Drive files and Dropbox download by themselves; MEGA needs megatools (sudo pacman -S megatools). If a link answers with a web page instead of a file, download it in your browser and pick it above. The file is checked and checksummed the same way.</p>
      </div>
      <footer>
        <button class="btn" onclick={() => (redl = null)}>Cancel</button>
        <button class="btn primary" disabled={(redl.asVersion && !redl.version.trim()) || (!redl.file && !info?.info?.download)} onclick={() => { run(api.redownload(targetId, redl.asVersion ? redl.version.trim() : null, redl.file)); redl = null; }}>{redl.file ? "Use this file" : "Download"}</button>
      </footer>
    </div>
  </div>
{/if}

{#if trashing}
  <div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && (trashing = null)}>
    <div class="modal small">
      <header><h2>Remove {trashing.all || real.length < 2 ? game.name : `${game.name} (${viewed.label})`} from the shelf?</h2><button class="btn ghost" onclick={() => (trashing = null)}>✕</button></header>
      <div class="body">
        {#if real.length > 1}
          <label class="radio"><input type="radio" name="trashwhat" checked={!trashing.all} onchange={() => (trashing.all = false)} /> <span><b>Only {viewed.label}</b><br /><span class="faint">The other {real.length - 1 === 1 ? "version stays" : `${real.length - 1} versions stay`}.</span></span></label>
          <label class="radio"><input type="radio" name="trashwhat" checked={trashing.all} onchange={() => (trashing.all = true)} /> <span><b>{game.name}, with all {real.length} versions</b></span></label>
          <hr />
        {/if}
        <p>It leaves the library{(trashing.all || real.length < 2 ? game.on_pc || real.some((v) => v.on_pc) : viewed?.on_pc) ? ", this PC" : ""} and Steam. Its files and pictures wait in the shelf's trash for 30 days: <b>Settings › Trash</b> puts it back. After that they're deleted for good.</p>
        <p class="faint">Its saves stay on the shelf: add the game again later, and your progress is back.</p>
      </div>
      <footer>
        <button class="btn" onclick={() => (trashing = null)}>Cancel</button>
        <button class="btn danger" onclick={toTrash}><Icon name="remove" /> Remove from shelf</button>
      </footer>
    </div>
  </div>
{/if}

{#if adding}
  <div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && (adding = null)}>
    <div class="modal small">
      <header><h2>Add a version of {head.name}</h2><button class="btn ghost" onclick={() => (adding = null)}>✕</button></header>
      <div class="body addv">
        {#if !real.length && adding.how !== "here"}
          <p class="muted small">{game.name} isn't kept in versions yet. The copy on the shelf becomes one version, the new one another; both stay one entry in Steam, with a version menu.</p>
          <label class="field"><span>The version you already have is called</span><input class="input" bind:value={adding.current} placeholder="e.g. 0.0.1" /></label>
        {/if}
        <label class="field"><span>The new version is called</span><input class="input" bind:value={adding.version} placeholder="e.g. 3.2.1" /></label>
        <div class="field"><span>From</span>
          <label class="radio"><input type="radio" name="addv" checked={adding.how === "here"} onchange={() => (adding.how = "here")} /> <span><b>A game that's in the library already</b><br /><span class="faint">Nothing moves: both keep their folder, saves, pictures and Steam entry.</span></span></label>
          {#if adding.how === "here"}
            <select class="input" bind:value={adding.game} onchange={() => { const g = canJoin.find((x) => x.id === adding.game); if (g) adding.version = restOf(g.name); }}>
              <option value="" disabled>Choose a game…</option>
              {#each canJoin as g (g.id)}<option value={g.id}>{g.name}{g.group && g.group !== head.group ? ` (${g.group})` : ""}</option>{/each}
            </select>
          {/if}
          {#if !inList}
          <label class="radio"><input type="radio" name="addv" checked={adding.how === "file"} onchange={() => (adding.how = "file")} /> <span><b>A file or folder on this PC</b> <span class="faint">(or drop it here)</span><br /><span class="faint mono">{adding.source || "zip, 7z, rar, or the game's folder"}</span></span></label>
          {#if adding.how === "file"}
            <div class="row">
              <button class="btn small" onclick={async () => { const f = await pickFile({ archives: true }); if (f) adding.source = f; }}>Choose a file…</button>
              <button class="btn small" onclick={async () => { const f = await pickFile({ folder: true }); if (f) adding.source = f; }}>Choose a folder…</button>
            </div>
          {/if}
          <label class="radio"><input type="radio" name="addv" checked={adding.how === "link"} onchange={() => (adding.how = "link")} /> <span><b>Its download link</b><br /><span class="faint">Kept as this version's own link, so Check for update and Re-download use it.</span></span></label>
          {#if adding.how === "link"}
            <input class="input mono" bind:value={adding.url} placeholder="https://… (direct, GitHub, Game Jolt, Google Drive, MEGA)" />
          {/if}
          {/if}
        </div>
        {#if adding.how !== "here"}<p class="faint small">After it's added, open the version on the game's page to give it its own logo, pictures and description. Whatever it leaves empty comes from the newest version.</p>{/if}
        {#if error}<p class="error">{error}</p>{/if}
      </div>
      <footer>
        <button class="btn" onclick={() => (adding = null)}>Cancel</button>
        <button class="btn primary"
          disabled={!adding.version.trim() || (adding.how === "here" ? !adding.game : (!real.length && !adding.current.trim()) || (adding.how === "file" ? !adding.source : !adding.url.trim()))}
          onclick={addVersion}>Add {adding.version.trim() || "version"}</button>
      </footer>
    </div>
  </div>
{/if}

{#if playMenu}
  <div class="playmenu" role="menu" style:left="{playMenu.x}px" style:top={playMenu.y != null ? `${playMenu.y}px` : null} style:bottom={playMenu.up != null ? `${playMenu.up}px` : null}>
    {#each choices as v (v.id)}
      <button role="menuitem" class:on={v.id === playsId} disabled={!v.playable} onclick={() => playPick(v)}>
        <span class="pname">{v.label}</span>
        <span class="faint small">
          {[v.id === headReal[0]?.id ? "newest" : v.built ? day(v.built) : "", v.old ? "old" : "", v.packed ? "still packed" : v.playable ? "" : "no program found", v.on_pc ? "on this PC" : "on the shelf"].filter(Boolean).join(" · ")}
        </span>
        {#if v.id === playsId}<span class="vmark" title="Play starts this one">▶</span>{/if}
      </button>
    {/each}
    {#if !head.steam_id}<p class="faint small pad">Not in Steam yet: Play adds it first.</p>{/if}
  </div>
{/if}

{#if toSteam}
  <div class="overlay" role="presentation" onclick={(e) => e.target === e.currentTarget && (toSteam = null)}>
    <div class="modal small">
      <header><h2>Add it to Steam now?</h2></header>
      <div class="body">
        <p>Steam starts your games, and this PC's Steam doesn't have <b>{toSteam.name}</b> ready yet.</p>
        {#if !status.shelf_online}
          <p>The shelf is offline. The game can be added when it's back.</p>
        {:else if steamBusy}
          <p>Steam's library is being updated right now. Wait until that's done.</p>
        {:else if status.steam_running}
          <p>Steam closes for a moment, opens again with the game added, and then starts it. This can take a minute.</p>
          <p class="muted">Close a running game first. Other changes waiting for Steam's library are made too.</p>
        {:else}
          <p>Steam-Fan adds it, then Steam opens and starts it.</p>
          <p class="muted">Other changes waiting for Steam's library are made too.</p>
        {/if}
        {#if me.os !== "linux"}<p class="muted">It plays <b>without Steam</b> too: then there's no Steam overlay, and Steam doesn't count the playtime.</p>{/if}
      </div>
      <footer>
        <button class="btn" onclick={() => (toSteam = null)}>Cancel</button>
        {#if me.os !== "linux"}<button class="btn" onclick={() => { const { id } = toSteam; toSteam = null; run(api.play(id, true)); }}>Play without Steam</button>{/if}
        <button class="btn primary" disabled={!status.shelf_online || steamBusy} onclick={() => { const { id } = toSteam; toSteam = null; run(api.playAdding(id)); }}>
          {status.steam_running ? "Restart Steam & play" : "Add & play"}</button>
      </footer>
    </div>
  </div>
{/if}

{#if moving}
  <Move {game} {allGames} onclose={() => (moving = false)} onplaced={onchanged} onmoved={(id) => { moving = false; onmoved(id); }} />
{/if}

{#if picking}
  <ArtPicker
    {game}
    version={pickVer}
    art={picking}
    page={info?.info?.page ?? ""}
    {hasKey}
    {ondroptarget}
    onclose={() => { picking = null; ondroptarget(null); }}
    ondone={() => { picking = null; ondroptarget(null); onchanged(); loadInfo(); }}
  />
{/if}

<style>
  .softnote { margin: 12px 0 14px; padding: 9px 14px; border-radius: var(--r); border: 1px dashed rgba(var(--accent-rgb), .6); background: rgba(var(--accent-rgb), .08); font-size: 13px; display: flex; flex-wrap: wrap; gap: 8px 12px; align-items: center; max-width: 900px; }
  .hint { margin-top: 12px; padding: 10px 14px; border-radius: var(--r); background: rgba(var(--warn-rgb), .1); border: 1px solid rgba(var(--warn-rgb), .4); font-size: 13px; display: flex; flex-wrap: wrap; gap: 8px 12px; align-items: center; max-width: 900px; }
  .dlog { display: flex; gap: 8px; align-items: flex-start; font-size: 12.5px; color: var(--muted); margin-top: 10px; }
  .tags { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; margin-top: 10px; }
  .tag { display: inline-flex; align-items: center; border: 1px solid rgba(var(--accent-rgb), .45); background: rgba(var(--accent-rgb), .12); border-radius: 99px; overflow: hidden; }
  .tagName, .tagX, .tagAdd { border: 0; background: none; color: var(--accent-text); cursor: pointer; font-size: 12px; padding: 3px 9px; }
  .tagX { padding: 3px 8px 3px 2px; color: var(--muted); }
  .tagX:hover { color: var(--bad); }
  .tagAdd { border: 1px dashed var(--line-2); border-radius: 99px; color: var(--muted); }
  .tagAdd:hover { color: var(--text); border-color: var(--accent); }
  .tagIn { width: 200px; padding: 5px 10px; font-size: 12.5px; }
  .vmark { font-size: 10px; color: var(--accent-text); }
  .addv { display: grid; gap: 14px; }
  .addv .radio { display: flex; gap: 8px; align-items: flex-start; padding: 6px 0; }
  .redl-src { display: grid; gap: 6px; }
  .redl-src .mono { word-break: break-all; }

  .page { height: 100%; overflow-y: auto; overflow-x: hidden; }
  .edit { position: relative; border: 0; padding: 0; background: none; color: inherit; cursor: pointer; text-align: left; display: block; }
  .edit .pen { position: absolute; right: 8px; bottom: 8px; font-size: 12px; font-weight: 600; padding: 4px 9px; border-radius: 99px; background: rgba(var(--bg-rgb), .85); border: 1px solid var(--line-2); color: var(--text); opacity: 0; transition: opacity .12s; pointer-events: none; }
  .edit:hover .pen, .edit:focus-visible .pen { opacity: 1; }
  .logoBtn { border-radius: var(--r); }
  .logoBtn:hover .logo { filter: drop-shadow(0 6px 20px rgba(0, 0, 0, .6)) drop-shadow(0 0 2px var(--accent)); }
  .logoBtn .pen { right: -4px; bottom: -4px; }
  .titleBtn { display: inline-flex; align-items: center; gap: 10px; }
  .titleBtn .pen { position: static; opacity: 0; }
  .titleBtn:hover h1 { text-decoration: underline; text-decoration-thickness: 2px; text-underline-offset: 6px; }
  .poster.edit .pen { right: 10px; bottom: 10px; }
  .poster.edit:hover { box-shadow: 0 18px 40px rgba(0, 0, 0, .55), 0 0 0 2px var(--accent); }
  .pill.link { cursor: pointer; color: inherit; font: inherit; }
  .vpick { display: flex; align-items: center; gap: 10px; margin: 14px 0 12px; }
  .vtarget { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; margin: 4px 0 10px; }
  .vpick select { width: auto; min-width: 260px; max-width: 520px; padding: 7px 10px; background: rgba(var(--bg-rgb), .7); backdrop-filter: blur(6px); }
  .pill.link:hover { border-color: var(--accent); color: var(--text); background: rgba(var(--panel-2-rgb), .9); }
  .hero { overflow: hidden; }
  .hero { position: relative; min-height: 380px; display: flex; align-items: flex-end; }
  .bg { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  .bg.blur { filter: blur(30px) saturate(1.3); transform: scale(1.2); opacity: .55; }
  .bg.plain { background: radial-gradient(800px 300px at 30% 20%, rgba(var(--accent-2-rgb), .45), transparent), linear-gradient(180deg, var(--panel-2), var(--bg)); }
  .shade { position: absolute; inset: 0; background: linear-gradient(180deg, rgba(var(--bg-rgb), .2) 0%, rgba(var(--bg-rgb), .55) 55%, var(--bg) 100%); }
  .heroInner { position: relative; z-index: 1; display: flex; align-items: flex-end; gap: 26px; padding: 40px 32px 22px; width: 100%; }
  .poster { width: 190px; flex: none; box-shadow: 0 18px 40px rgba(0, 0, 0, .55); border-radius: calc(var(--radius) + 2px); animation: rise .3s ease-out; }
  .headline { flex: 1; min-width: 0; animation: rise .35s ease-out; }
  .logo { max-width: min(460px, 100%); max-height: 130px; object-fit: contain; filter: drop-shadow(0 6px 20px rgba(0, 0, 0, .6)); }
  h1 { margin: 0; font-size: 38px; line-height: 1.1; text-shadow: 0 4px 20px rgba(0, 0, 0, .6); }
  .meta { display: flex; flex-wrap: wrap; gap: 6px; margin: 14px 0 16px; }
  .meta .pill.ver { color: var(--accent-text); border-color: rgba(var(--accent-rgb), .6); }
  .meta .pill { background: rgba(var(--panel-rgb), .75); backdrop-filter: blur(6px); }
  .buttons { display: flex; flex-wrap: wrap; gap: 10px; }
  .buttons .btn { padding: 10px 18px; }
  .play { font-size: 15px; padding: 10px 26px !important; }
  .playgroup { display: inline-flex; }
  .playgroup .play:first-child { border-top-right-radius: 0; border-bottom-right-radius: 0; }
  .playgroup .more { padding: 10px 13px !important; border-top-left-radius: 0; border-bottom-left-radius: 0; border-left: 1px solid rgba(0, 0, 0, .25); }
  .playmenu { position: fixed; z-index: 90; min-width: 260px; max-width: 320px; max-height: 360px; overflow-y: auto; padding: 5px; background: var(--panel); border: 1px solid var(--line); border-radius: var(--r); box-shadow: var(--shadow); animation: fade .1s; }
  .playmenu button { display: grid; grid-template-columns: 1fr auto; align-items: center; gap: 2px 10px; width: 100%; text-align: left; border: 0; background: none; color: var(--text); padding: 7px 10px; border-radius: calc(var(--r) - 2px); cursor: pointer; }
  .playmenu button .faint { grid-column: 1; }
  .playmenu button .vmark:last-child { grid-column: 2; grid-row: 1 / span 2; }
  .playmenu button:hover:not(:disabled) { background: var(--hover); }
  .playmenu button.on { background: rgba(var(--accent-rgb), .14); }
  .playmenu button:disabled { opacity: .45; cursor: not-allowed; }
  .playmenu .pad { margin: 6px 10px; }
  .error { color: var(--bad); margin: 10px 0 0; user-select: text; }
  .tabs { display: flex; gap: 4px; padding: 0 32px; border-bottom: 1px solid var(--line); position: sticky; top: 0; background: var(--bg); z-index: 3; }
  .tabs button { padding: 12px 16px; border: 0; background: none; color: var(--muted); cursor: pointer; border-bottom: 2px solid transparent; }
  .tabs button.on { color: var(--text); border-color: var(--accent); }
  .content { padding: 22px 32px 40px; }
  .about { margin-bottom: 16px; }
  .small { font-size: 12.5px; }
  .note { margin: 10px 0 0; color: var(--text); }
  .modal.small { width: min(560px, calc(100vw - 48px)); }
  .radio { display: flex; gap: 10px; align-items: flex-start; padding: 10px 0; cursor: pointer; }
  .radio input { margin-top: 4px; accent-color: var(--accent); }
  .about + :global(.box) { margin-bottom: 16px; }
  .head { display: flex; justify-content: space-between; align-items: center; margin-bottom: 10px; }
  .head h4 { margin: 0; }
  .desc { white-space: pre-wrap; line-height: 1.55; margin: 0 0 12px; user-select: text; max-width: 900px; }
  .facts { display: flex; gap: 22px; flex-wrap: wrap; font-size: 13px; }
  .links { margin-top: 10px; }
  .edit { display: grid; gap: 12px; }
  .two { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .cards { margin-top: 16px; display: grid; grid-template-columns: repeat(auto-fit, minmax(320px, 1fr)); gap: 16px; }
  .box { background: var(--panel); border: 1px solid var(--line); border-radius: var(--radius); padding: 16px 18px; }
  h4 { margin: 0 0 12px; font-size: 13px; text-transform: uppercase; letter-spacing: .8px; color: var(--muted); }
  dl { display: grid; grid-template-columns: 90px 1fr; gap: 8px 12px; margin: 0 0 12px; }
  dt { color: var(--faint); }
  dd { margin: 0; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .artsHead { margin: 30px 0 6px; font-size: 13px; text-transform: uppercase; letter-spacing: .8px; color: var(--muted); }
  .series { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; margin-top: 12px; }
  .arts { display: grid; grid-template-columns: 250px minmax(0, 1fr); grid-auto-rows: auto; gap: 16px; margin-top: 14px; }
  .slot { background: var(--panel); border: 1px solid var(--line); border-radius: var(--radius); padding: 12px; display: flex; flex-direction: column; gap: 10px; }
  .slot:nth-child(1) { grid-row: span 2; }
  .frame { width: 100%; border-radius: var(--r); background: repeating-conic-gradient(var(--panel) 0 25%, var(--bg-2) 0 50%) 0 0 / 18px 18px; display: grid; place-items: center; overflow: hidden; }
  .frame img { width: 100%; height: 100%; object-fit: cover; }
  .frame.logo img { object-fit: contain; padding: 12px; }
  .slot:nth-child(4) .frame { max-width: 140px; }
  .slotBar { display: flex; justify-content: space-between; align-items: center; gap: 10px; font-size: 13px; }
  .history { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .history .faint { margin-right: 10px; font-size: 12px; }
  .notes { margin-top: 8px; }
  .notes summary { cursor: pointer; color: var(--muted); font-size: 12px; }
  .notes pre { white-space: pre-wrap; font: inherit; font-size: 12px; margin: 6px 0 0; max-height: 260px; overflow: auto; color: var(--text); }
</style>
