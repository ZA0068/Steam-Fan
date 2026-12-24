<script>
  // Choose the part of a picture to use: a frame of the right shape (`aspect`: width / height;
  // null: any shape) over the picture. Drag it to move it, drag its corner to size it.
  // onuse(crop): the part as fractions of the picture ({x, y, w, h}), or null for all of it.
  let { src, aspect = null, what = "picture", saving = false, error = "", onuse, onback } = $props();

  let natural = $state(null); // the picture's own width and height
  let box = $state(null); // the shown picture, for turning mouse moves into fractions
  let f = $state({ x: 0, y: 0, w: 1, h: 1 });
  let failed = $state(false);

  // the frame's height as a share of the picture's, for a width share (keeps the shape)
  const hFor = (w) => (aspect ? (w * natural.w) / natural.h / aspect : f.h);
  // the shape matches already (within 2%): nothing to cut
  const fits = $derived(natural && (!aspect || Math.abs(natural.w / natural.h / aspect - 1) < 0.02));

  function loaded(e) {
    const img = e.currentTarget;
    natural = { w: img.naturalWidth, h: img.naturalHeight };
    // the biggest frame of the right shape, in the middle
    if (!aspect) {
      f = { x: 0, y: 0, w: 1, h: 1 };
    } else if (natural.w / natural.h > aspect) {
      const w = (aspect * natural.h) / natural.w;
      f = { x: (1 - w) / 2, y: 0, w, h: 1 };
    } else {
      const h = natural.w / natural.h / aspect;
      f = { x: 0, y: (1 - h) / 2, w: 1, h };
    }
  }

  let drag = null;
  function start(e, mode) {
    e.preventDefault();
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    const r = box.getBoundingClientRect();
    drag = { mode, x: e.clientX, y: e.clientY, f: { ...f }, r };
  }
  function move(e) {
    if (!drag) return;
    const dx = (e.clientX - drag.x) / drag.r.width;
    const dy = (e.clientY - drag.y) / drag.r.height;
    const o = drag.f;
    const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), hi);
    if (drag.mode === "move") {
      f = { ...o, x: clamp(o.x + dx, 0, 1 - o.w), y: clamp(o.y + dy, 0, 1 - o.h) };
      return;
    }
    // the corner: bigger or smaller, the top-left corner stays put
    let w = clamp(o.w + dx, 0.05, 1 - o.x);
    let h = aspect ? hFor(w) : clamp(o.h + dy, 0.05, 1 - o.y);
    if (aspect && o.y + h > 1) {
      h = 1 - o.y;
      w = (h * natural.h * aspect) / natural.w;
    }
    f = { ...o, w, h };
  }
  function end() {
    drag = null;
  }
  const pct = (v) => `${(v * 100).toFixed(3)}%`;
</script>

<div class="crop">
  <p class="muted">
    {#if !natural && !failed}
      Loading the picture…
    {:else if fits}
      This picture has the right shape for a {what}. Use all of it, or drag the frame to use a part.
    {:else}
      Drag the frame over the part to use as the {what}{aspect ? "" : " (its corner changes the size and shape)"}; drag its corner to make it bigger or smaller.
    {/if}
  </p>
  <div class="stage" class:free={!aspect}>
    <div class="pic" bind:this={box}>
      <img {src} alt="" draggable="false" onload={loaded} onerror={() => (failed = true)} />
      {#if natural}
        <div class="frame" role="presentation" style:left={pct(f.x)} style:top={pct(f.y)} style:width={pct(f.w)} style:height={pct(f.h)}
          onpointerdown={(e) => start(e, "move")} onpointermove={move} onpointerup={end} onpointercancel={end}>
          <div class="corner" role="presentation" onpointerdown={(e) => start(e, "size")} onpointermove={move} onpointerup={end} onpointercancel={end}></div>
        </div>
      {/if}
    </div>
  </div>
  {#if failed}<p class="error">The picture couldn't be loaded.</p>{/if}
  {#if error}<p class="error">{error}</p>{/if}
  <div class="row">
    <button class="btn ghost" disabled={saving} onclick={onback}>Back</button>
    {#if natural && (fits || !aspect)}
      <button class="btn" disabled={saving} onclick={() => onuse(null)}>Use all of it</button>
    {/if}
    <button class="btn primary" disabled={!natural || saving} onclick={() => onuse({ ...f })}>{saving ? "Saving…" : "Use this part"}</button>
  </div>
</div>

<style>
  .crop { display: grid; gap: 12px; }
  .crop p { margin: 0; font-size: 13px; }
  .stage { display: grid; place-items: center; background: repeating-conic-gradient(var(--panel) 0 25%, var(--bg-2) 0 50%) 0 0 / 16px 16px; border-radius: var(--r); padding: 12px; }
  .pic { position: relative; line-height: 0; overflow: hidden; touch-action: none; user-select: none; }
  .pic img { max-width: min(900px, 100%); max-height: 58vh; display: block; }
  .frame { position: absolute; border: 2px solid var(--accent); box-shadow: 0 0 0 9999px rgba(3, 6, 12, .62); cursor: move; box-sizing: border-box; }
  .corner { position: absolute; right: -7px; bottom: -7px; width: 14px; height: 14px; background: var(--accent); border: 2px solid white; border-radius: 3px; cursor: nwse-resize; }
  .row { display: flex; gap: 8px; justify-content: flex-end; align-items: center; }
  .error { color: var(--bad); user-select: text; }
</style>
