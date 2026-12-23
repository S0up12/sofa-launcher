<script lang="ts">
  // The hero IS the launcher stage (crates/shell/src/stage.ts): copy on top, cases on the floor below.
  // three.js is a lazy chunk, started right after first paint.
  import { onMount } from "svelte";
  import { Drag, STAGE_LAYOUTS, LAYOUT_LABEL, WALL_ROWS, moveInLayout, shiftedWall, type StageLayout as Layout, type Nav } from "../../crates/shell/src/grid";
  import { tileHue } from "../../crates/shell/src/library";
  import type { Stage, Item } from "../../crates/shell/src/stage";
  import Glyph from "./sections/Glyph.svelte";
  import { links } from "./links";

  type Game = { id: string; title: string; store: string; fav?: boolean; update?: boolean };
  const GAMES: Game[] = [
    { id: "brass-heron", title: "Brass Heron", store: "Steam", fav: true },
    { id: "lantern-tide", title: "Lantern Tide", store: "GOG" },
    { id: "moss-and-mortar", title: "Moss & Mortar", store: "Epic" },
    { id: "hollow-cartographer", title: "The Hollow Cartographer", store: "Steam" },
    { id: "ember-courier", title: "Ember Courier", store: "Steam", update: true },
    { id: "salt-road", title: "Salt Road", store: "GOG", fav: true },
    { id: "paper-comet", title: "Paper Comet", store: "Epic" },
    { id: "quiet-foundry", title: "Quiet Foundry", store: "Steam" },
    { id: "tidewrights", title: "Tidewrights", store: "GOG" },
    { id: "nine-lamps", title: "Nine Lamps", store: "Epic" },
    { id: "velvet-outpost", title: "Velvet Outpost", store: "Steam" },
    { id: "kiln-of-ash", title: "Kiln of Ash", store: "GOG" },
    { id: "orchard-protocol", title: "Orchard Protocol", store: "Epic" },
    { id: "low-orbit-diner", title: "Low Orbit Diner", store: "Steam" },
    { id: "thistle-gate", title: "Thistle Gate", store: "GOG" },
    { id: "wren-and-ruin", title: "Wren & Ruin", store: "Epic" },
  ];
  const PLAY_MS = 4000;
  const MOUSE_TILT = 0.6; // as Carousel.svelte

  let section: HTMLElement;
  let box: HTMLDivElement;
  let copy: HTMLDivElement;
  let canvas = $state<HTMLCanvasElement>();
  let floor = $state<HTMLDivElement>();
  let stage: Stage | undefined;
  let place: typeof import("../../crates/shell/src/stage").place;
  let span: typeof import("../../crates/shell/src/stage").span;
  let ready = $state(false);
  let failed = $state(false);
  let visible = $state(true);
  let hidden = $state(false);
  // Spotlight stands left of the middle: half off a phone's screen, and against the title here.
  const LAYOUTS: Layout[] = STAGE_LAYOUTS.filter((l) => l !== "spotlight");
  let focused = $state(5); // start mid-shelf so cases stand on both sides
  let layout = $state<Layout>("coverflow");
  // The wall stands still at this column, as in the launcher: hovering only brings a case
  // forward (turning to it put the next case under the cursor, and so on).
  let wallCol = $state(0);
  let playing = $state<string>();
  let still = $state(false);
  let mouseTilt = $state<[number, number]>([0, 0]);
  // The stage is laid out for a full-height window (world units are vh), so it is built at window
  // height and scaled with a transform, standing on the bottom of the box.
  let size = $state({ w: 1600, h: 900, scale: 1, top: 0 });

  const game = $derived(GAMES[focused]);
  const asleep = $derived(!visible || hidden);

  // The cases stand in the stage's lower part (they start ~22% down, see CASES_TOP), so the
  // stage is sized to put them below the copy and its empty top slides under the copy. On
  // phones the box is only the stage and the copy sits above it.
  const CASES_TOP = 0.2;
  function fit() {
    const bw = box.clientWidth;
    const bh = box.clientHeight;
    const h = Math.max(400, innerHeight);
    const phone = bw < 900;
    const room = phone ? bh / 0.66 : Math.min(bh * 0.92, (bh - copy.offsetHeight - 12) / (1 - CASES_TOP));
    const scale = Math.max(room, 240) / h;
    // Phones crop the stage's empty top so the cases fill the box.
    size = { w: bw / scale, h, scale, top: phone ? -0.17 * h * scale : bh - h * scale };
  }

  function push() {
    if (!stage) return;
    const anchor = layout === "wall" ? wallCol * WALL_ROWS : focused;
    const [lo, hi] = span(focused, layout, anchor);
    const items: Item[] = GAMES.slice(lo, hi).map((g, j) => {
      const i = lo + j;
      return {
        key: g.id,
        focused: i === focused,
        place: place(i, focused, layout, anchor),
        look: {
          title: g.title,
          store: g.store,
          hue: tileHue(g.id),
          header: false,
          fav: !!g.fav,
          shell: g.fav ? "#d9b866" : "#14161c",
          dim: false,
          hidden: false,
          update: !!g.update,
          installed: true,
        },
      };
    });
    stage.update(items, {
      backlight: true,
      reflections: true,
      still,
      disc: true,
      glint: !still,
      playing,
      asleep,
    });
  }
  $effect(() => {
    // Track everything push() reads.
    focused; layout; wallCol; playing; asleep; still; ready;
    push();
  });
  // After update(), which resets the tilt.
  $effect(() => {
    ready; focused; layout; wallCol; playing; asleep; still;
    stage?.setTilt(...(still ? [0, 0] : mouseTilt) as [number, number]);
  });

  async function load() {
    try {
      const mod = await import("../../crates/shell/src/stage");
      place = mod.place;
      span = mod.span;
      stage = new mod.Stage(canvas!, floor!, () => {});
      ready = true;
    } catch {
      failed = true;
    }
  }

  let timer: ReturnType<typeof setTimeout>;
  function stop() {
    clearTimeout(timer);
    playing = undefined;
  }
  function play() {
    if (!ready || playing) return;
    playing = game.id;
    timer = setTimeout(stop, PLAY_MS);
  }
  function nav(n: Nav) {
    if (!ready) return;
    if (playing) {
      if (n === "back") stop();
      return;
    }
    if (n === "accept") return play();
    if (layout === "wall" && (n === "left" || n === "right")) {
      const to = shiftedWall(focused, wallCol, n === "left" ? -1 : 1, GAMES.length);
      if (to) ({ col: wallCol, focused } = to);
    } else focused = moveInLayout(focused, n, GAMES.length, layout);
  }
  function step(d: 1 | -1) {
    nav(d > 0 ? "right" : "left");
  }
  function setLayout(l: Layout) {
    if (l === "wall" && layout !== "wall") wallCol = Math.floor(focused / WALL_ROWS);
    layout = l;
  }
  function cycle(d: 1 | -1) {
    if (!playing) setLayout(LAYOUTS[(LAYOUTS.indexOf(layout) + d + LAYOUTS.length) % LAYOUTS.length]);
  }

  // The wheel moves through the cases while the cursor is on them (below the headline, with
  // the whole demo in view). The page scrolls as ever over the headline, past the first and
  // last case, and until a scroll that began on the page has come to rest.
  const WHEEL_STEP = 100; // as App.svelte
  const PAGE_REST_MS = 250;
  let wheeled = 0;
  let pageWheel = -Infinity;
  function takesWheel(e: WheelEvent, d: number): boolean {
    if (!d || e.ctrlKey || !ready || playing || e.timeStamp - pageWheel < PAGE_REST_MS) return false;
    const r = box.getBoundingClientRect();
    if (r.top < -1 || r.bottom > innerHeight + 1 || e.clientY < copy.getBoundingClientRect().bottom) return false;
    const [at, last] =
      layout === "wall" ? [wallCol, Math.floor((GAMES.length - 1) / WALL_ROWS)] : [focused, GAMES.length - 1];
    return d > 0 ? at < last : at > 0;
  }
  function onwheel(e: WheelEvent) {
    const raw = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
    const d = e.deltaMode === WheelEvent.DOM_DELTA_LINE ? raw * 33 : raw;
    if (!takesWheel(e, d)) {
      wheeled = 0;
      return;
    }
    e.preventDefault();
    e.stopPropagation(); // not the page's (see pageWheel)
    wheeled += d;
    if (Math.abs(wheeled) < WHEEL_STEP) return;
    wheeled = 0;
    step(d > 0 ? 1 : -1);
  }

  const KEYS: Record<string, Nav> = {
    ArrowLeft: "left",
    ArrowRight: "right",
    ArrowUp: "up",
    ArrowDown: "down",
    Enter: "accept",
    Escape: "back",
    Backspace: "back",
  };
  // Only while the stage has focus (the box is a tab stop), never page-wide.
  function onkey(e: KeyboardEvent) {
    const n = KEYS[e.key];
    if (!n || e.target instanceof HTMLButtonElement || e.target instanceof HTMLAnchorElement) return;
    e.preventDefault();
    nav(n);
  }

  // Click picks (the focused case plays), drag or swipe moves one case per 70 px (the wall
  // a column per column's width).
  let drag: Drag | undefined;
  let dragged = false;
  function down(e: PointerEvent) {
    if (e.button !== 0) return;
    drag = new Drag(e.clientX, layout === "wall" ? 0.13 * size.h * size.scale : 70);
    dragged = false;
    canvas!.setPointerCapture(e.pointerId);
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    const n = drag.to(e.clientX);
    if (drag.started) dragged = true;
    for (let i = 0; i < Math.abs(n); i++) step(n > 0 ? 1 : -1);
  }
  function click(e: MouseEvent) {
    if (dragged || !ready || playing) return;
    const key = stage?.pick(e.clientX, e.clientY);
    const i = GAMES.findIndex((g) => g.id === key);
    if (i < 0) return;
    if (i === focused) play();
    else focused = i;
  }

  // Mouse hover, as Carousel.svelte: the focused case turns toward the cursor; in Wall the
  // case under it takes focus. rAF-throttled, repeated mousemoves (content shifting under a
  // still cursor) dropped.
  let lastPoint = { x: -1, y: -1 };
  let hoverFrame = 0;
  function onMouseMove(e: MouseEvent) {
    if (e.screenX === lastPoint.x && e.screenY === lastPoint.y) return;
    lastPoint = { x: e.screenX, y: e.screenY };
    const [x, y, over] = [e.clientX, e.clientY, e.target === canvas];
    cancelAnimationFrame(hoverFrame);
    hoverFrame = requestAnimationFrame(() => hover(x, y, over));
  }
  function hover(x: number, y: number, over: boolean) {
    if (!stage || !canvas || drag) return;
    const key = over && !playing ? stage.pick(x, y) : undefined;
    canvas.style.cursor = key ? "pointer" : "";
    if (key && layout === "wall" && key !== game.id) {
      const i = GAMES.findIndex((g) => g.id === key);
      if (i >= 0) focused = i;
    }
    const b = over && !playing && !still ? stage.box(GAMES[focused].id) : undefined;
    const pct = (v: number) => Math.max(-100, Math.min(100, v * 100 * MOUSE_TILT));
    const inside = b && x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h;
    const next: [number, number] = inside
      ? [pct((x - b.x - b.w / 2) / (b.w / 2)), pct((y - b.y - b.h / 2) / (b.h / 2))]
      : [0, 0];
    if (next[0] !== mouseTilt[0] || next[1] !== mouseTilt[1]) mouseTilt = next;
  }

  // Gamepad, polled only while the stage is on screen.
  let pad = { held: new Set<string>() };
  function poll() {
    if (!visible || hidden) return;
    const gp = navigator.getGamepads?.().find((g) => g);
    if (!gp) return;
    const b = (i: number) => !!gp.buttons[i]?.pressed;
    const [ax, ay] = gp.axes;
    const now: Record<string, boolean> = {
      left: b(14) || ax < -0.6,
      right: b(15) || ax > 0.6,
      up: b(12) || ay < -0.6,
      down: b(13) || ay > 0.6,
      accept: b(0),
      back: b(1),
      lb: b(4),
      rb: b(5),
    };
    for (const [k, on] of Object.entries(now)) {
      if (on && !pad.held.has(k)) {
        if (k === "lb") cycle(-1);
        else if (k === "rb") cycle(1);
        else nav(k as Nav);
      }
      if (on) pad.held.add(k);
      else pad.held.delete(k);
    }
  }

  onMount(() => {
    const mq = matchMedia("(prefers-reduced-motion: reduce)");
    const onmq = () => {
      still = mq.matches;
      if (still) mouseTilt = [0, 0];
    };
    onmq();
    mq.addEventListener("change", onmq);
    // Not passive: over the cases the page must not scroll.
    box.addEventListener("wheel", onwheel, { passive: false });
    const onPageWheel = (e: WheelEvent) => (pageWheel = e.timeStamp);
    addEventListener("wheel", onPageWheel, { passive: true });
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(box);
    ro.observe(copy);
    // Text paints first; three.js loads when the browser is idle (or after a short wait).
    const ric = "requestIdleCallback" in window;
    const idle = ric ? requestIdleCallback(load, { timeout: 400 }) : setTimeout(load, 150);
    const vis = new IntersectionObserver(([e]) => (visible = e.isIntersecting));
    vis.observe(section);
    const onvis = () => (hidden = document.hidden);
    document.addEventListener("visibilitychange", onvis);
    const poller = setInterval(poll, 80);
    return () => {
      mq.removeEventListener("change", onmq);
      removeEventListener("wheel", onPageWheel);
      ro.disconnect();
      if (ric) cancelIdleCallback(idle as number);
      else clearTimeout(idle as ReturnType<typeof setTimeout>);
      vis.disconnect();
      document.removeEventListener("visibilitychange", onvis);
      clearInterval(poller);
      clearTimeout(timer);
      cancelAnimationFrame(hoverFrame);
      stage?.destroy();
    };
  });
</script>

<svelte:window onmousemove={onMouseMove} />

<section id="top" bind:this={section} aria-labelledby="hero-title">
  <div id="demo" class="anchor"></div>

  <div class="copy" bind:this={copy}>
    <div class="mark"><Glyph size="100%" /></div>
    <h1 id="hero-title">Get comfy.</h1>
    <p class="sub">sofa turns your Windows PC into a console for the couch. Pick up a controller and play.</p>
    <div class="actions">
      <a class="btn primary" href={links.download}>Download for Windows</a>
      <a class="btn" href="#how-it-works">How it works</a>
    </div>
    <p class="small">Free and open source. No account, no cloud, no telemetry.</p>
  </div>

  <div class="box">
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
    <div
      class="hit"
      bind:this={box}
      role="group"
      aria-label="Game library demo. Arrow keys move, Enter plays, Escape goes back."
      tabindex="0"
      onkeydown={onkey}
    >
      <div
        class="stage {layout}"
        class:playing={!!playing}
        class:still
        style:width="{size.w}px"
        style:height="{size.h}px"
        style:top="{size.top}px"
        style:transform="scale({size.scale})"
      >
        <div class="floor" bind:this={floor}></div>
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <canvas
          bind:this={canvas}
          onpointerdown={down}
          onpointermove={move}
          onlostpointercapture={() => (drag = undefined)}
          onclick={click}
        ></canvas>
      </div>
    </div>
    {#if failed}
      <p class="fallback">
        Your browser could not start the 3D demo (WebGL is off or unavailable). sofa shows your games as 3D cases, in
        Coverflow, Shelf and Wall layouts.
      </p>
    {/if}

    <div class="ui">
      <div class="name">
        <strong>{game.title}</strong>
        <span>{playing ? "Starting…" : `${game.store}${game.update ? " · Update pending" : ""}`}</span>
      </div>
      <div class="ctl">
        <div class="bar" role="group" aria-label="Layout">
          {#each LAYOUTS as l}
            <button class="seg" type="button" aria-pressed={layout === l} onclick={() => setLayout(l)} disabled={!!playing}>
              {LAYOUT_LABEL[l]}
            </button>
          {/each}
        </div>
        <button class="ring" type="button" aria-label="Previous game" onclick={() => step(-1)} disabled={!!playing}>‹</button>
        <button class="ring" type="button" aria-label="Next game" onclick={() => step(1)} disabled={!!playing}>›</button>
        {#if playing}
          <button class="pill" type="button" onclick={stop}>Back</button>
        {:else}
          <button class="pill" type="button" onclick={play} disabled={!ready}>Play</button>
        {/if}
      </div>
      <p class="hints" aria-hidden="true">
        <span><kbd>A</kbd> Play</span><span><kbd>B</kbd> Back</span><span><kbd>LB</kbd><kbd>RB</kbd> Layout</span>
      </p>
    </div>
  </div>
  <p class="visually-hidden" aria-live="polite">{playing ? `Starting ${game.title}` : `${game.title}, ${game.store}`}</p>
</section>

<style>
  section {
    position: relative;
    display: flex;
    flex-direction: column;
    height: min(100svh, 1000px);
    min-height: 560px;
    overflow: clip;
    background: radial-gradient(ellipse 80% 75% at 50% 38%, var(--spotlight), var(--stage) 78%);
  }
  /* No visible bottom edge: the hero fades into the page. */
  section::after { content: ""; position: absolute; inset: auto 0 0; height: 14%; background: linear-gradient(transparent, var(--stage)); pointer-events: none; }
  .anchor { position: absolute; top: 0; }

  .copy { position: relative; z-index: 2; flex: none; padding: 76px var(--gutter) 0; text-align: center; pointer-events: none; }
  .copy :is(a) { pointer-events: auto; }
  .mark { width: 44px; aspect-ratio: 1; margin: 0 auto 10px; color: var(--focus); }
  h1 { margin: 0; font-size: clamp(2.2rem, 5.4vw, 4rem); font-weight: 300; letter-spacing: 0.02em; line-height: 1.05; color: var(--focus); text-wrap: balance; }
  .sub { max-width: 40ch; margin: 0.75rem auto 0; font-size: clamp(1rem, 1.6vw, 1.2rem); color: var(--ink-muted); line-height: 1.45; text-wrap: balance; }
  .actions { display: flex; flex-wrap: wrap; justify-content: center; gap: 0.75rem; margin-top: 1.25rem; }
  .btn { display: inline-flex; align-items: center; justify-content: center; min-height: 46px; padding-inline: 1.5rem; border-radius: 999px; border: 1px solid var(--line-strong); color: var(--focus); text-decoration: none; font-weight: 600; transition: border-color 0.15s, background 0.15s; }
  .btn:hover { border-color: var(--focus); }
  .primary { background: var(--focus); color: var(--stage); border-color: var(--focus); }
  .primary:hover { background: #fff; }
  .small { margin: 0.9rem 0 0; font-size: 0.85rem; color: var(--ink-muted); }
  @media (max-height: 800px) and (min-width: 900px) { .mark, .small { display: none; } .copy { padding-top: 72px; } }

  /* The box is the whole hero on desktop (the stage stands on its bottom); on phones it sits under the copy. */
  .box { position: absolute; inset: 0; z-index: 1; }
  @media (max-width: 899px) {
    section { height: auto; min-height: 0; }
    .copy { padding-top: 112px; }
    .box { position: relative; inset: auto; flex: none; margin-top: 8px; }
    .hit { position: relative !important; inset: auto !important; height: min(44svh, 340px); }
    .ui { position: relative !important; padding-top: 4px; }
  }
  .hit { position: absolute; inset: 0; overflow: hidden; }
  .hit:focus-visible { outline-offset: -4px; }

  /* The launcher's stage look (Carousel.svelte), laid out at window height and scaled. */
  .stage {
    --floor: 76%;
    position: absolute;
    left: 0;
    transform-origin: 0 0;
    transition: --floor 450ms cubic-bezier(0.2, 0.8, 0.2, 1);
  }
  .stage.coverflow { --floor: 71%; }
  .stage.still { transition: none; }
  .stage::before {
    content: "";
    position: absolute;
    inset: var(--floor) 0 0;
    background: linear-gradient(transparent, rgb(11 13 18 / 0.7) 30%, var(--stage));
  }
  .floor { position: absolute; top: 0; height: var(--floor); }
  canvas { position: absolute; inset: 0; width: 100%; height: 100%; touch-action: pan-y; }
  .fallback { position: absolute; inset: 0; display: grid; place-items: center; margin: 0; padding: 24px; text-align: center; color: var(--ink-muted); }

  /* Quiet controls over the floor, like the launcher's own title and hint row. */
  .ui { position: absolute; inset: auto 0 0; z-index: 2; display: flex; flex-wrap: wrap; align-items: flex-end; justify-content: space-between; gap: 10px 24px; padding: 0 var(--gutter) 22px; pointer-events: none; }
  .ui :is(button) { pointer-events: auto; }
  .name { display: flex; flex-direction: column; line-height: 1.3; }
  .name strong { font-size: 1.15rem; font-weight: 600; }
  .name span { color: var(--ink-muted); font-size: 0.9rem; }
  .ctl { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; align-items: center; }
  .bar { display: inline-flex; gap: 2px; }
  button { font: inherit; color: var(--ink-muted); background: none; border: 1px solid transparent; border-radius: 999px; cursor: pointer; transition: color 0.15s, border-color 0.15s; }
  button:hover:not(:disabled) { color: var(--focus); border-color: var(--line-strong); }
  button:disabled { opacity: 0.45; cursor: default; }
  .seg { font-size: 0.9rem; padding: 6px 14px; min-height: 36px; }
  .seg[aria-pressed="true"] { color: var(--focus); border-color: var(--line-strong); }
  .ring { width: 36px; height: 36px; font-size: 20px; line-height: 1; border-color: var(--line); }
  .pill { padding: 6px 20px; min-height: 36px; color: var(--focus); border-color: var(--line-strong); }
  .hints { flex-basis: 100%; display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 4px 18px; margin: 0; color: var(--ink-muted); font-size: 0.8rem; opacity: 0.8; }
  .hints span { display: inline-flex; gap: 6px; align-items: center; }
  kbd { font: 600 11px/1 var(--font); border: 1px solid var(--line-strong); border-radius: 999px; padding: 3px 8px; color: var(--ink); }
  @media (max-width: 899px), (pointer: coarse) { .hints { display: none; } }
  @media (max-width: 899px) { .ui { flex-direction: column; align-items: center; text-align: center; } .ctl { justify-content: center; } }
</style>
