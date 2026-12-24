<script lang="ts">
  // The library as game cases on a dark stage: real 3D cases (three.js, ./stage) with the
  // hero art, title and meta as HTML over them. Only the cases near the focus are on
  // stage; `focused` comes from the agent's nav, this only places the cases for `layout`.
  import { onMount, type Snippet } from "svelte";
  import { fade, fly } from "svelte/transition";
  import { artUrl, type Motion } from "./agent";
  import { Drag, strip, type Layout, type Spot } from "./grid";
  import { tr } from "./i18n.svelte";
  import {
    caseKey,
    featuredWhy,
    FEATURED,
    shellHex,
    tileHue,
    SOURCE_LABEL as STORE,
    type ArtFit,
    type CaseColor,
    type GameTile,
    type Line,
  } from "./library";
  import { FEATURED_PLACE, ROWS, ROWS_LOW, SPOT, Stage, place, placeFlat, placeRows, span, spanFlat, type Flat, type Item, type RowsGrid } from "./stage";
  import { playTrailer } from "./trailer";

  type Props = {
    tiles: GameTile[];
    focused: number;
    layout: Layout;
    /** Art files (by path) that failed to load: shown as the generated cover / title text. */
    brokenArt: Record<string, true>;
    onbroken: (path: string) => void;
    /** `line`: the id of its row, in the Rows layout. */
    onpick: (index: number, line?: string) => void;
    /** The wall's middle column (as a case index); the focus's when not given. */
    anchor?: number;
    /** Spotlight: rounds of its loop so far. */
    lap?: number;
    /** Desktop's flat wall, scrolled to row `top`. */
    flat: Flat;
    top: number;
    /** The Rows layout: its rows, the focus in them (`focused`'s game), the first row in view
     *  and the first case in view of each. */
    rows?: { lines: Line[]; at: Spot; top: number; starts: number[]; grid: RowsGrid };
    /** The mouse came over another case (the walls and Rows only: the others would slide under it). */
    onhover?: (index: number, line?: string) => void;
    /** The cases were dragged a step: 1 to the next, -1 back. */
    ondrag?: (dir: 1 | -1) => void;
    /** Background blur, percent. */
    blur: number;
    /** Display settings from the menu. */
    backlight: boolean;
    reflections: boolean;
    /** A row of the store's screenshots in the details. */
    shots: boolean;
    /** Percent. */
    logoSize: number;
    /** What may move (the motion settings). */
    motion: Motion;
    /** Right stick in percent (+x right, +y down): turns the focused case a little. */
    tilt: [number, number];
    /** Counts pad and key presses: the mouse's hover and turn end at each. */
    presses: number;
    /** The details' trailer plays its sound. */
    trailerSound: boolean;
    /** Platform: cases in their console's colour; otherwise all in that colour. A game's
     *  own `case_color` wins. */
    caseColor: CaseColor;
    /** Id of the game whose details are open: its case alone, the details beside it. */
    selected?: string;
    /** Id of the game being started: its case opens and the disc spins. */
    playing?: string;
    /** `playing`'s disc was already out when this shell started. */
    restored?: boolean;
    /** Buttons under the details. */
    actions?: Snippet<[GameTile]>;
    /** Buttons under the focused game's title. */
    tools?: Snippet<[GameTile]>;
    /** Play and More info in the banner over the rows. */
    banner?: Snippet<[GameTile]>;
    /** A disc went out of its case, or is back in. */
    ondisc?: (out: boolean) => void;
    /** The banner showed its game long enough: on to the next. */
    onnext?: () => void;
    /** Out of sight (a game in front, or the Guide menu up): kept as it is, not drawn. */
    asleep?: boolean;
    /** Hidden under the Guide menu (kept, so a disc that is out stays out). */
    hidden?: boolean;
    /** The white header with the wordmark over the covers. */
    header: boolean;
    /** A cover placement being edited, shown on that game's case. */
    editFit?: { id: string; fit: ArtFit };
  };
  let {
    tiles,
    focused,
    layout,
    brokenArt,
    onbroken,
    onpick,
    onhover,
    ondrag,
    anchor,
    lap = 0,
    flat,
    top,
    rows,
    blur,
    backlight,
    reflections,
    shots,
    logoSize,
    motion,
    tilt,
    presses,
    trailerSound,
    caseColor,
    selected,
    playing,
    restored = false,
    actions,
    tools,
    banner,
    onnext,
    ondisc,
    asleep = false,
    hidden = false,
    header,
    editFit,
  }: Props = $props();


  // ponytail: only Xbox has a console source; map PlayStation to blue / Nintendo to red with their sources.
  /** Every case on stage has its print. */
  export function drawn(): boolean {
    return !!stage?.drawn;
  }

  /** A disc on its way back into its case goes quickly. */
  export function hurry() {
    stage?.hurry();
  }

  let canvas: HTMLCanvasElement;
  let floor: HTMLDivElement;
  let stage = $state<Stage>();
  /** A disc is out of its case (the details wait until it is back in). */
  let discOut = $state(false);
  onMount(() => {
    const s = new Stage(
      canvas,
      floor,
      (path) => onbroken(path),
      (out) => {
        discOut = out;
        ondisc?.(out);
      },
    );
    stage = s;
    return () => {
      s.destroy();
      ondisc?.(false);
    };
  });

  const tile = $derived((rows ? rows.lines[rows.at.line]?.tiles[rows.at.col] : tiles[focused]) as GameTile | undefined);
  /** A game's case in round `lap` of Spotlight's loop; in the first the same as in the other layouts. */
  const lapKey = (lap: number, tile: GameTile) => (lap ? `${lap}/${tile.id}` : tile.id);
  const slots = $derived(layout === "spotlight" ? strip(focused, lap, tiles.length, SPOT.back, SPOT.ahead) : []);
  /** The focused case (in Rows and Spotlight a game can have more than one). */
  const tileKey = $derived(rows && tile ? caseKey(rows.lines[rows.at.line], tile) : layout === "spotlight" && tile ? lapKey(lap, tile) : tile?.id);
  /** The case that shows game `id`'s details or disc. */
  const caseOf = (id: string | undefined) => (id !== undefined && id === tile?.id ? tileKey : id);

  /** The banner is up (first row in view): the others stand lower. */
  const low = $derived(rows?.top === 0 && rows.lines[0]?.id === FEATURED);
  const rowAt = (i: number) => (low ? i - 1 + ROWS_LOW : i - (rows?.top ?? 0));

  /** Only the cases near the view; two past it either side, so a step glides in. */
  function rowItems({ lines, at, top, starts, grid }: NonNullable<typeof rows>) {
    return lines.flatMap((l, i) => {
      // Under the banner one more is ready: the step down shows it.
      if (i < top - 1 || i > top + ROWS.seen + (low ? 1 : 0)) return [];
      if (l.id === FEATURED) {
        const tile = l.tiles[at.col];
        return i === at.line && tile ? [{ tile, key: caseKey(l, tile), focused: true, place: FEATURED_PLACE }] : [];
      }
      const lo = Math.max(0, starts[i] - 2);
      return l.tiles.slice(lo, starts[i] + grid.cols + 2).map((tile, j) => {
        const on = !loose && i === at.line && lo + j === at.col;
        return { tile, key: caseKey(l, tile), focused: on, place: placeRows(rowAt(i), lo + j - starts[i], on, grid) };
      });
    });
  }

  const range = $derived(layout === "rows" || layout === "spotlight" ? [0, 0] : layout === "desktop" ? spanFlat(top, flat) : span(focused, layout, anchor ?? focused));
  $effect(() => {
    const [lo, hi] = range;
    const placed = rows
      ? rowItems(rows)
      : layout === "spotlight"
      ? slots.map(({ index, lap, d }) => {
          const tile = tiles[index];
          return { tile, key: lapKey(lap, tile), focused: d === 0, place: place(d, 0, layout) };
        })
      : tiles.slice(lo, hi).map((tile, j) => {
          const i = lo + j;
          return {
            tile,
            key: tile.id,
            focused: i === focused && !loose,
            place:
              layout === "desktop" || layout === "rows"
                ? placeFlat(i, loose ? -1 : focused, top, flat)
                : place(i, focused, layout, anchor ?? focused),
          };
        });
    const items: Item[] = placed.map(({ tile: t, ...at }) => {
      return {
        ...at,
        look: {
          title: t.title,
          store: STORE[t.source],
          hue: tileHue(t.id),
          art: t.grid && !brokenArt[t.grid] ? artUrl(t.grid) : undefined,
          artPath: t.grid,
          fit: editFit?.id === t.id ? editFit.fit : t.art_fit,
          header,
          fav: !!t.favorite,
          shell: shellHex(t, caseColor),
          disc: artUrl(t.disc),
          discFit: t.disc_fit,
          dim: !t.installed || !!t.hidden,
          badges: [t.hidden && tr("Hidden"), t.update_pending && tr("Update"), !t.installed && tr("Not installed")].filter((b) => b !== false && b !== undefined),
        },
      };
    });
    stage?.update(items, {
      backlight,
      reflections,
      still: !motion.cases,
      disc: motion.disc,
      glint: motion.glint,
      selected: caseOf(selected),
      playing: caseOf(playing),
      restored,
      asleep: asleep || hidden,
    });
  });
  // The mouse over the focused case turns it like the right stick (the stick wins while
  // held): its offset from the case's middle, in percent of the half size.
  const MOUSE_TILT = 0.6;
  let mouseTilt = $state<[number, number]>([0, 0]);
  /** The walls and Rows, where the mouse selects: it left the cases, so none is lit. */
  let loose = $state(false);
  const picking = $derived(layout === "wall" || layout === "desktop" || !!rows);
  $effect(() => {
    void presses;
    loose = false;
    mouseTilt = [0, 0];
  });
  $effect(() => {
    const stick = tilt[0] || tilt[1];
    stage?.setTilt(...(stick || editFit ? tilt : mouseTilt));
  });

  let lastPoint = { x: -1, y: -1 };
  let hoverFrame = 0;
  function onMouseMove(e: MouseEvent) {
    // Chromium also fires mousemove when content shifts under a still cursor.
    if (e.screenX === lastPoint.x && e.screenY === lastPoint.y) return;
    lastPoint = { x: e.screenX, y: e.screenY };
    const [x, y, over] = [e.clientX, e.clientY, e.target === canvas];
    cancelAnimationFrame(hoverFrame);
    hoverFrame = requestAnimationFrame(() => hover(x, y, over));
  }

  // Click and drag moves through the cases. The flag outlives the release: the click that
  // follows it must not open or start a game.
  let drag: Drag | undefined;
  let dragged = false;
  function down(e: PointerEvent) {
    if (e.button !== 0) return;
    // About a case's width on the wall and in Spotlight's strip, less in the rows, where the cases overlap.
    // Desktop: a row, up or down. Rows: a case, along the row.
    // ponytail: no dragging from row to row; the wheel does that.
    drag =
      layout === "desktop"
        ? new Drag(e.clientY, (innerHeight * flat.rowStep) / 100)
        : new Drag(e.clientX, innerHeight * (rows ? rows.grid.colStep / 100 : layout === "wall" || layout === "spotlight" ? 0.13 : 0.07));
    dragged = false;
    canvas.setPointerCapture(e.pointerId);
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    const n = drag.to(layout === "desktop" ? e.clientY : e.clientX);
    if (drag.started) dragged = true;
    for (let i = 0; i < Math.abs(n); i++) ondrag?.(n > 0 ? 1 : -1);
  }

  function hover(x: number, y: number, over: boolean) {
    if (drag) return; // the case under the cursor changes with every step
    const key = over ? stage?.pick(x, y) : undefined;
    if (key && picking && key !== tileKey) to(key, onhover);
    if (picking) loose = !key;
    const b = over && tileKey ? stage?.box(tileKey) : undefined;
    const pct = (v: number) => Math.max(-100, Math.min(100, v * 100 * MOUSE_TILT));
    const inside = b && x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h;
    const next: [number, number] = inside
      ? [pct((x - b.x - b.w / 2) / (b.w / 2)), pct((y - b.y - b.h / 2) / (b.h / 2))]
      : [0, 0];
    if (next[0] !== mouseTilt[0] || next[1] !== mouseTilt[1]) mouseTilt = next;
  }

  /** Tell `then` which game (and row) the case `key` is. */
  function to(key: string, then?: (index: number, line?: string) => void) {
    const line = rows?.lines.find((l) => l.tiles.some((t) => caseKey(l, t) === key));
    const slot = slots.find((s) => lapKey(s.lap, tiles[s.index]) === key);
    const i = slot?.index ?? tiles.findIndex((t) => (line ? caseKey(line, t) : t.id) === key);
    if (i >= 0) then?.(i, line?.id);
  }

  function pick(e: MouseEvent) {
    if (dragged) return;
    const key = stage?.pick(e.clientX, e.clientY);
    if (key !== undefined) to(key, onpick);
  }

  const hero = $derived(artUrl(tile?.hero));
  const logo = $derived(tile?.logo && !brokenArt[tile.logo] ? artUrl(tile.logo) : undefined);

  // The background shows once decoded off the main thread (a 3840 px hero takes ~120 ms,
  // which held up the frame); the previous one stays until then, and one scrolled past
  // within HERO_WAIT is never loaded. The decoded element itself goes in, over the
  // previous ones, and fades in; they go once it covers them, so nothing shows through.
  const HERO_WAIT = 180;
  let heroes: HTMLDivElement;
  $effect(() => {
    const url = hero;
    let live = true;
    const timer = setTimeout(() => {
      if (!url) return showHero();
      const top = heroes.lastElementChild as HTMLImageElement | null;
      if (top?.dataset.url === url && top.style.opacity === "1") return;
      const img = new Image();
      img.alt = "";
      img.dataset.url = url;
      img.src = url;
      img.decode().then(
        () => live && showHero(img),
        () => live && showHero(),
      );
    }, HERO_WAIT);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  });
  /** Fade to `img`; without one, to the bare stage. */
  function showHero(img?: HTMLImageElement) {
    if (!motion.fades) {
      if (img) img.style.opacity = "1";
      heroes.replaceChildren(...(img ? [img] : []));
      return;
    }
    if (!img) {
      for (const old of heroes.children) (old as HTMLElement).style.opacity = "0";
      return;
    }
    img.style.opacity = "0";
    heroes.append(img);
    img.getBoundingClientRect(); // a start value for the transition
    img.style.opacity = "1";
  }
  function heroFaded(e: TransitionEvent) {
    const img = e.target as HTMLElement;
    if (img.parentElement !== heroes) return;
    if (img.style.opacity === "0") img.remove();
    else while (img.previousSibling) img.previousSibling.remove();
  }
  /** The details panel is up (it goes once Play is pressed). */
  const details = $derived(!!tile && tile.id === selected && !playing && !discOut);
  /** The banner over the rows is up, with the game it shows. */
  const featured = $derived(
    !!tile && rows?.lines[rows.at.line]?.id === FEATURED && !selected && !playing && !discOut ? rows.lines[rows.at.line].tiles : undefined,
  );
  /** Seconds a game stays in the banner, without and with a trailer. */
  const STAY = [12, 30];

  /** The store trailer behind the details: looping (heard only there, when chosen), once they have been open a
   *  moment (passing through the details fetches nothing); it fades in when it plays. */
  const TRAILER_WAIT = 1200;
  /** A trailer is playing: the background art makes way for it. */
  let trailerOn = $state(false);
  let trailerEl = $state<HTMLVideoElement>();
  // Nothing to see (a panel over it, the idle dim, a game up): the trailer waits.
  let trailerHeld = false;
  $effect(() => {
    const v = trailerEl;
    if (!v) return;
    if (asleep || hidden) {
      trailerHeld = !v.paused;
      v.pause();
    } else if (trailerHeld) {
      trailerHeld = false;
      void v.play().catch(() => {});
    }
  });
  function trailer(video: HTMLVideoElement, manifest: string) {
    // Behind the details it is dimmed; the banner shows it in full.
    const quality = featured ? 1080 : 720;
    let stop = () => {};
    const timer = setTimeout(() => (stop = playTrailer(video, manifest, quality, trailerSound)), TRAILER_WAIT);
    const show = () => {
      video.classList.add("on");
      trailerOn = true;
    };
    video.addEventListener("playing", show);
    return {
      destroy() {
        clearTimeout(timer);
        video.removeEventListener("playing", show);
        stop();
        trailerOn = false;
      },
    };
  }
  const facts = $derived(
    [tile?.about?.developer, tile?.about?.released?.match(/\d{4}/)?.[0], tile?.about?.genres?.join(", ")]
      .filter(Boolean)
      .join(" · "),
  );
  /** "3 h 20 min played" style label; empty under a minute. */
  function playtime(secs = 0): string {
    const min = Math.floor(secs / 60);
    if (min < 1) return "";
    return min < 60 ? tr("{min} min played", { min }) : tr("{h} h {min} min played", { h: Math.floor(min / 60), min: min % 60 });
  }
  const meta = $derived(
    // Nothing while its disc is out: the animation says starting, running or closing.
    tile && playing !== tile.id
      ? [
          STORE[tile.source],
          !tile.installed && tr("Not installed"),
          tile.update_pending && tr("Update pending"),
          tile.hidden && tr("Hidden"),
          playtime(tile.playtime_secs),
        ]
          .filter(Boolean)
          .join(" · ")
      : "",
  );
</script>

<svelte:window onmousemove={onMouseMove} />
<svelte:document onmouseleave={() => (loose = picking)} />

<div
  class={[
    "stage",
    layout,
    (layout === "desktop" || layout === "rows") && "flat",
    playing && "playing",
    ((tile && tile.id === selected) || discOut) && "lowered",
    !motion.cases && "still",
    hidden && "gone",
    featured && "featured",
  ]}
  style:--logo-scale={logoSize / 100}
  style:--wall="{rows ? rows.grid.left : flat.left}vh"
>
  <div class={["hero", { off: trailerOn, cut: !motion.fades }]} style:--blur="{blur * 0.04}vh">
    <div bind:this={heroes} ontransitionend={heroFaded}></div>
  </div>

  {#if (details || featured) && tile?.about?.trailer && motion.trailers}
    {#key tile.id}
    <video
      class="trailer"
      bind:this={trailerEl}
      muted={!(details && trailerSound && !playing)}
      loop
      playsinline
      use:trailer={tile.about.trailer}
      style:transition={motion.fades ? null : "none"}
      out:fade={{ duration: motion.fades ? 300 : 0 }}
    ></video>
    {/key}
  {/if}

  {#if featured}<div class="scrim" transition:fade={{ duration: motion.fades ? 300 : 0 }}></div>{/if}
  <div class="floor" bind:this={floor}></div>
  {#if rows}
    <!-- Under the canvas: the focused case comes out over its row's name. -->
    <div class="names">
      {#each rows.lines as l, i (l.id)}
        {#if l.id !== FEATURED}
          <h3
            class={{ on: i === rows.at.line, off: i < rows.top || i > rows.top + ROWS.seen }}
            style:transform="translateY({ROWS.top + rowAt(i) * ROWS.step}vh)"
          >
            {l.id === "recent" ? tr("Continue playing") : l.id === "favorites" ? tr("Favourites") : l.name}
          </h3>
        {/if}
      {/each}
    </div>
  {/if}
  <!-- Mouse picking only; the pad drives focus through the agent. -->
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <canvas
    bind:this={canvas}
    onclick={pick}
    onpointerdown={down}
    onpointermove={move}
    onlostpointercapture={() => (drag = undefined)}
  ></canvas>

  {#snippet name(t: GameTile)}
    <h2>
      {#if logo}<img
          class="logo"
          src={logo}
          alt={t.title}
          decoding="async"
          onload={(e) => {
            const img = e.currentTarget as HTMLImageElement;
            img.style.setProperty("--ar", String(img.naturalWidth / img.naturalHeight));
          }}
          onerror={() => onbroken(t.logo!)}
        />{:else}{t.title}{/if}
    </h2>
  {/snippet}

  {#if tile && details}
    <section class="details" transition:fly={{ x: 60, duration: motion.fades ? 350 : 0 }}>
      {@render name(tile)}
      <p class="meta">{meta}</p>
      {#if facts}<p class="facts">{facts}</p>{/if}
      {#if tile.about?.summary}<p class="summary">{tile.about.summary}</p>{/if}
      {#if shots && tile.about?.screenshots?.length}
        <div class="shots">
          {#each tile.about.screenshots.slice(0, 4) as shot (shot)}
            <!-- The store's small copy of the same screenshot. -->
            <img
              src={shot.replace(".1920x1080.", ".600x338.")}
              alt=""
              decoding="async"
              onerror={(e) => ((e.currentTarget as HTMLImageElement).hidden = true)}
            />
          {/each}
        </div>
      {/if}
      {@render actions?.(tile)}
    </section>
  {:else if tile && featured}
    {#key tile.id}
      <section class="banner" in:fade={{ duration: motion.fades ? 350 : 0 }}>
        {@render name(tile)}
        <p class="meta">
          {[featured[0] === tile && tile.last_played ? tr("Continue playing") : tr(featuredWhy(tile)), meta].filter(Boolean).join(" · ")}
        </p>
        {#if facts}<p class="meta">{facts}</p>{/if}
        {#if tile.about?.summary}<p class="summary">{tile.about.summary}</p>{/if}
        {@render banner?.(tile)}
      </section>
    {/key}
    {#if featured.length > 1}
      <div class="dots" aria-hidden="true">
        {#each featured as t (t.id)}
          <span class={{ on: t === tile }}>
            {#if t === tile && motion.fades}
              <i
                style:animation-duration="{STAY[t.about?.trailer && motion.trailers ? 1 : 0]}s"
                style:animation-play-state={asleep || hidden ? "paused" : "running"}
                onanimationend={() => onnext?.()}
              ></i>
            {/if}
          </span>
        {/each}
      </div>
    {/if}
  {:else if (tile && tile.id !== selected) || playing}
    <div class="info">
      {@render name(tile!)}
      <p>{meta}</p>
      {@render tools?.(tile!)}
    </div>
  {/if}
</div>

<style>
  /* Registered, so a change of floor glides (the stage follows the .floor element). */
  @property --floor {
    syntax: "<length-percentage>";
    inherits: true;
    initial-value: 76%;
  }

  .stage {
    --floor: 76%;
    transition: --floor 450ms cubic-bezier(0.2, 0.8, 0.2, 1);
    position: absolute;
    inset: 0;
    overflow: hidden;
    /* One cool spotlight from above onto a black mirror floor. */
    background: radial-gradient(ellipse 70% 62% at 50% 24%, var(--spotlight), #0a0e16 62%, #040507);
  }

  .stage::before {
    content: "";
    position: absolute;
    inset: var(--floor) 0 0;
    background: linear-gradient(transparent, rgb(0 0 0 / 0.55) 30%, #000);
  }

  /* Room for the title and the bottom button hints under the cases. */
  .coverflow {
    /* The same whatever the input: the A / B legend sits on the icons' line. */
    --floor: 71%;
  }

  /* Room for the strip of covers under the large case. */
  .spotlight {
    --floor: 66%;
  }

  /* Details (and the start from there): no hints under the case, so it stands lower. */
  .stage.lowered {
    --floor: 73%;
  }

  .stage.still {
    transition: none;
  }

  .stage.gone {
    visibility: hidden;
  }

  /* Dimmed and masked as a whole, so the images in it can fade over each other at full
     strength (two dimmed ones would dip halfway). */
  .hero {
    position: absolute;
    inset: 0;
    overflow: hidden;
    opacity: 0.28;
    mask-image: linear-gradient(#000 25%, transparent 78%);
    transition: opacity 0.5s ease;
  }

  .hero.off {
    opacity: 0;
  }

  /* Past the edges by the blur's reach: there it fades to nothing. */
  .hero > div {
    position: absolute;
    inset: calc(var(--blur) * -3);
    filter: blur(var(--blur));
  }

  .hero :global(img) {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    transition: opacity 0.6s ease-in-out;
  }

  .hero.cut,
  .hero.cut :global(img) {
    transition: none;
  }

  .trailer {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
    transition: opacity 0.9s ease;
    mask-image: linear-gradient(#000 25%, transparent 78%);
  }

  .trailer:global(.on) {
    opacity: 0.35;
  }

  /* The banner over the rows: the art or trailer in full, dark under the header, the text
     and the first row. */
  .featured .hero:not(.off) {
    opacity: 1;
  }

  .featured .hero > div {
    filter: none;
  }

  .featured .trailer:global(.on) {
    opacity: 1;
  }

  .featured .hero,
  .featured .trailer {
    mask-image: linear-gradient(#000 45%, transparent 82%);
  }

  .scrim {
    position: absolute;
    inset: 0;
    background:
      linear-gradient(rgb(4 5 7 / 0.75), transparent 18%),
      linear-gradient(90deg, rgb(4 5 7 / 0.88) 10%, rgb(4 5 7 / 0.7) 35%, transparent 65%);
  }

  .banner {
    pointer-events: none;
    position: absolute;
    left: var(--wall);
    bottom: 28vh;
    width: 76vh;
    display: flex;
    flex-direction: column;
    gap: 1.4vh;
  }

  .banner :global(button) {
    pointer-events: auto;
  }

  .banner h2 {
    margin: 0 0 1vh;
    font-size: calc(6vh * var(--text-scale-big));
    line-height: 1.1;
    font-weight: 700;
    text-wrap: balance;
    text-shadow: 0 0.3vh 1.2vh rgb(0 0 0 / 0.8);
  }

  .banner .logo {
    --logo-size: calc(22vh * var(--logo-scale));
    display: block;
    height: calc(var(--logo-size) / sqrt(var(--ar, 4)));
    max-height: 16vh;
    max-width: min(100%, calc(60vh * var(--logo-scale)));
    object-fit: contain;
    object-position: left bottom;
    filter: drop-shadow(0 0.3vh 1.2vh rgb(0 0 0 / 0.8));
  }

  .banner p {
    margin: 0;
    font-size: calc(2.4vh * var(--text-scale));
    color: var(--ink);
  }

  .banner .summary {
    line-height: 1.45;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    overflow: hidden;
  }

  /* Which of the banner's games this is; the long one fills up until the next. */
  .dots {
    position: absolute;
    right: 5vw;
    bottom: 30vh;
    display: flex;
    gap: 1vh;
  }

  .dots span {
    width: 1vh;
    height: 1vh;
    border-radius: 0.5vh;
    overflow: hidden;
    background: rgb(255 255 255 / 0.45);
    box-shadow: 0 0 0.8vh rgb(0 0 0 / 0.5);
  }

  .dots .on {
    width: 5vh;
  }

  .dots .on:empty {
    background: var(--focus);
  }

  .dots i {
    display: block;
    height: 100%;
    background: var(--focus);
    transform-origin: left;
    animation: fill linear forwards;
  }

  @keyframes fill {
    from {
      transform: scaleX(0);
    }
  }

  /* From the top down to the floor line: its height is the floor, and a resize tells the
     stage when the floor moves. */
  .floor {
    position: absolute;
    top: 0;
    height: var(--floor);
  }

  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    touch-action: none;
  }

  /* The title lets the mouse through to the cases (a drag can start on it), its buttons do not. */
  .info :global(button) {
    pointer-events: auto;
  }

  .info {
    pointer-events: none;
    position: absolute;
    left: 5vw;
    right: 5vw;
    /* Above the bottom button hints when they are there. */
    bottom: 4vh;
    text-align: center;
  }

  .info h2 {
    margin: 0;
    font-size: calc(4.4vh * var(--text-scale-big));
    font-weight: 700;
    white-space: nowrap;
    overflow: clip;
    text-overflow: ellipsis;
    text-shadow: 0 0.3vh 1.2vh rgb(0 0 0 / 0.8);
  }

  /* Logos get about the same area (--logo-size squared): a wide logo sits lower, a
     stacked one taller, so they read as one size. --ar is set when the image loads. */
  .info .logo {
    --logo-size: calc(12vh * var(--logo-scale));
    height: calc(var(--logo-size) / sqrt(var(--ar, 4)));
    /* Capped, so a tall logo stays clear of the case above it. */
    max-height: min(calc(var(--logo-size) * 0.75), 9vh);
    max-width: calc(36vw * var(--logo-scale));
    vertical-align: middle;
    object-fit: contain;
    filter: drop-shadow(0 0.3vh 1.2vh rgb(0 0 0 / 0.8));
  }

  .info p {
    margin: 0.8vh 0 0;
    min-height: 3vh;
    font-size: calc(2.4vh * var(--text-scale));
    color: var(--ink-muted);
  }

  .shelf .info {
    top: 19vh;
    bottom: auto;
    left: auto;
    width: 44vw;
    text-align: right;
  }

  .shelf .logo {
    --logo-size: calc(16vh * var(--logo-scale));
  }

  .shelf .info h2,
  .spotlight .info h2 {
    font-size: calc(5.6vh * var(--text-scale-big));
    line-height: 1.1;
    white-space: normal;
    text-wrap: balance;
  }

  /* Beside the large case (the stage's SPOT), above the strip. */
  .spotlight .info {
    top: 24vh;
    bottom: auto;
    left: calc(50vw - 20vh);
    text-align: left;
  }

  /* The strip comes out of the dark at one side and goes into it at the other; everything
     above it stays whole (the two masks add up). */
  .spotlight:not(.lowered, .playing) canvas {
    mask-image:
      linear-gradient(#000 67vh, transparent 71vh),
      linear-gradient(90deg, transparent 1%, rgb(0 0 0 / 0.25) 7%, #000 20%, #000 80%, rgb(0 0 0 / 0.25) 93%, transparent 99%);
  }

  .spotlight .info .logo {
    --logo-size: calc(24vh * var(--logo-scale));
    max-height: 18vh;
  }

  .wall .info {
    right: auto;
    max-width: 60vw;
    text-align: left;
  }

  /* Desktop and Rows: one line under the cases, the title at its left and the buttons in the
     corner at the right (App's legend goes between them). */
  .flat {
    /* As the details, and the stage's FLAT. */
    --floor: 73%;
  }

  .names {
    position: absolute;
    inset: 0;
    transition: opacity 200ms ease-out;
  }

  /* No title line under the rows while the banner is up. */
  .stage.flat.featured canvas,
  .featured .names {
    mask-image: none;
  }

  .names h3 {
    position: absolute;
    top: 0;
    left: var(--wall);
    margin: 0;
    font-size: calc(2.6vh * var(--text-scale));
    line-height: 1.2;
    font-weight: 600;
    color: var(--ink-muted);
    text-shadow: 0 0.2vh 1vh rgb(0 0 0 / 0.8);
    transition:
      transform 450ms cubic-bezier(0.2, 0.8, 0.2, 1),
      opacity 200ms ease-out,
      color 200ms ease-out;
  }

  .names .on {
    color: var(--ink);
  }

  .names .off,
  :is(.lowered, .playing) .names {
    opacity: 0;
  }

  .still .names,
  .still .names h3 {
    transition: none;
  }

  /* No floor to stand on. */
  .flat:not(.lowered)::before {
    content: none;
  }

  /* The rows scroll away under the header and the title. */
  .flat:not(.lowered, .playing) canvas,
  .names {
    mask-image: linear-gradient(transparent 11vh, #000 14vh, #000 84vh, transparent 89vh);
  }

  .flat:not(.lowered, .playing) .info {
    left: var(--wall);
    bottom: 3vh;
    height: 8vh;
    display: grid;
    grid-template: minmax(0, 1fr) auto / minmax(0, 44vh) auto;
    justify-content: space-between;
    align-items: center;
    column-gap: 3vh;
    text-align: left;
  }

  .flat:not(.lowered, .playing) .info h2 {
    font-size: calc(3vh * var(--text-scale));
    line-height: 1.2;
  }

  .flat:not(.lowered, .playing) .info .logo {
    --logo-size: calc(8vh * var(--logo-scale));
    display: block;
    max-height: 5vh;
    max-width: 100%;
    object-position: left;
  }

  .flat:not(.lowered, .playing) .info p {
    margin: 0;
    min-height: 2.8vh;
    font-size: calc(2vh * var(--text-scale));
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .flat:not(.lowered, .playing) .info :global(.row) {
    grid-area: 1 / 2 / 3 / 3;
    margin: 0;
  }

  /* Details: beside the case (centred at 24% of the width, ~21vh half wide; see the
     stage's DETAILS_AT), up to the right edge, and level with the case's middle (it is
     about 50vh tall on the floor): more text grows the block up and down alike. */
  .details {
    position: absolute;
    left: calc(24% + 26vh);
    right: 6vw;
    max-width: 100vh;
    top: calc(var(--floor) - 25vh - 40vh);
    height: 80vh;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 1.6vh;
  }

  /* A fixed box for the logo or title, so the lines under it always start at the same
     height, whatever the logo's shape. */
  /* A logo's drop shadow reaches past its box: clipped there it showed a hard edge. */
  h2:has(> .logo) {
    overflow-clip-margin: 3vh;
  }

  .details h2 {
    height: 17vh;
    margin: 0 0 1vh;
    display: flex;
    align-items: flex-end;
    overflow: clip;
    font-size: calc(6vh * var(--text-scale-big));
    line-height: 1.1;
    font-weight: 700;
    text-wrap: balance;
    text-shadow: 0 0.3vh 1.2vh rgb(0 0 0 / 0.8);
  }

  /* About the same area for every logo (as under the cases), within the box. */
  .details .logo {
    --logo-size: calc(22vh * var(--logo-scale));
    height: min(100%, calc(var(--logo-size) / sqrt(var(--ar, 4))));
    max-width: min(100%, calc(60vh * var(--logo-scale)));
    object-fit: contain;
    object-position: left bottom;
    filter: drop-shadow(0 0.3vh 1.2vh rgb(0 0 0 / 0.8));
  }

  .details p {
    margin: 0;
  }

  .details .meta,
  .details .facts {
    font-size: calc(2.4vh * var(--text-scale));
    color: var(--ink-muted);
  }

  .details .summary {
    margin-top: 1.4vh;
    font-size: calc(2.7vh * var(--text-scale));
    line-height: 1.5;
    color: #dde1ea;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 6;
    line-clamp: 6;
    overflow: hidden;
    text-wrap: pretty;
  }

  .details .shots {
    width: 100%;
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 1vw;
    margin-top: 1vh;
  }

  .details .shots img {
    width: 100%;
    aspect-ratio: 16 / 9;
    object-fit: cover;
    border-radius: 0.8vh;
    box-shadow: 0 0.4vh 1.6vh rgb(0 0 0 / 0.5);
  }

  .details :global(.hints) {
    margin: 3vh 0 0;
    justify-content: flex-start;
    font-size: calc(2.4vh * var(--text-scale));
    opacity: 0.9;
  }

  /* Starting a game: its open case in the middle, the title under it. */
  .playing .info {
    top: auto;
    bottom: 4vh;
    left: 5vw;
    right: 5vw;
    width: auto;
    max-width: none;
    text-align: center;
  }
</style>
