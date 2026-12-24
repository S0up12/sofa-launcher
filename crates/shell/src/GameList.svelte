<script lang="ts" module>
  import type { GameTile } from "./library";

  /** A line of the list. A favourite has two: under Favourites and among all games. */
  export type Entry = { key: string; tile: GameTile; group?: string };
</script>

<script lang="ts">
  // The Desktop layout's left column: the search box and the games by name. It only shows:
  // the D-pad's place in it (`at`) and the search text live in App.
  import SearchIcon from "@lucide/svelte/icons/search";
  import XIcon from "@lucide/svelte/icons/x";
  import { artUrl } from "./agent";
  import { tr } from "./i18n.svelte";
  import { tileHue } from "./library";

  type Props = {
    entries: Entry[];
    /** Key of the focused game's line, or "search". */
    at: string;
    /** The D-pad is in the list: `at` is the focus, not just the game picked on the wall. */
    active: boolean;
    query: string;
    /** The keyboard types into the search box. */
    typing: boolean;
    brokenArt: Record<string, true>;
    /** Kept, but out of sight (the details or a menu are up). */
    gone: boolean;
    /** Whether the list scrolls along to `at` (not when the mouse picked it). */
    follow: () => boolean;
    onbroken: (path: string) => void;
    onpick: (entry: Entry) => void;
    onsearch: () => void;
    onclear: () => void;
  };
  let { entries, at, active, query, typing, brokenArt, gone, follow, onbroken, onpick, onsearch, onclear }: Props = $props();

  let box: HTMLDivElement;
  $effect(() => {
    void at;
    if (follow()) box.querySelector(".current")?.scrollIntoView({ block: "nearest" });
  });
</script>

<aside class={["list", { gone }]} inert={gone} aria-label={tr("Games")}>
  <div class={["search", { focused: typing || (active && at === "search") }]}>
    <button class="box" tabindex="-1" aria-label={tr("Search")} onmousedown={(e) => e.preventDefault()} onclick={onsearch}>
      <SearchIcon aria-hidden="true" />
      <span class={["text", { dim: !query && !typing }]}>{query || (typing ? "" : tr("Search"))}{#if typing}<span class="caret"></span>{/if}</span>
    </button>
    {#if query}
      <button class="clear" tabindex="-1" aria-label={tr("Clear search")} onmousedown={(e) => e.preventDefault()} onclick={onclear}>
        <XIcon aria-hidden="true" />
      </button>
    {/if}
  </div>
  <div class="games" bind:this={box}>
    {#each entries as e (e.key)}
      {@const t = e.tile}
      {#if e.group}<p class="group">{e.group}</p>{/if}
      <button
        class={["game", { current: e.key === at, focused: active && e.key === at, away: !t.installed || t.hidden }]}
        tabindex="-1"
        onmousedown={(ev) => ev.preventDefault()}
        onclick={() => onpick(e)}
      >
        {#if t.icon && !brokenArt[t.icon]}
          <img src={artUrl(t.icon)} alt="" loading="lazy" decoding="async" onerror={() => onbroken(t.icon!)} />
        {:else}
          <span class="letter" style:--hue={tileHue(t.id)} aria-hidden="true">{[...t.title][0]}</span>
        {/if}
        <span class="title">{t.title}</span>
      </button>
    {/each}
  </div>
</aside>

<style>
  .list {
    position: absolute;
    z-index: 1;
    top: 13vh;
    bottom: 4vh;
    left: 5vw;
    width: var(--list);
    display: flex;
    flex-direction: column;
    gap: 1.6vh;
    transition:
      opacity 200ms ease-out,
      visibility 200ms;
  }

  /* Out of the way before the case gets there. */
  .list.gone {
    opacity: 0;
    visibility: hidden;
    transition-duration: 80ms;
  }

  :global(.still) .list {
    transition: none;
  }

  button {
    all: unset;
    box-sizing: border-box;
    cursor: pointer;
  }

  .search {
    flex: none;
    display: flex;
    align-items: center;
    height: 5vh;
    border-radius: var(--radius-m);
    background: rgb(255 255 255 / 0.08);
    font-size: var(--text-s);
  }

  .search.focused {
    background: rgb(255 255 255 / 0.14);
    outline: 0.25vh solid var(--focus);
  }

  .box {
    flex: 1;
    min-width: 0;
    height: 100%;
    display: flex;
    align-items: center;
    gap: 1.2vh;
    padding: 0 1.4vh;
  }

  .search :global(svg) {
    flex: none;
    width: 2.2vh;
    height: 2.2vh;
    opacity: 0.75;
  }

  .text {
    overflow: hidden;
    white-space: nowrap;
  }

  .dim {
    color: var(--ink-muted);
  }

  .caret {
    display: inline-block;
    width: 0.25vh;
    height: 1em;
    margin-left: 0.2vh;
    vertical-align: -0.15em;
    background: currentColor;
  }

  .clear {
    height: 100%;
    display: grid;
    place-items: center;
    padding: 0 1.4vh;
  }

  .games {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    scrollbar-width: thin;
    scrollbar-color: var(--line-strong) transparent;
  }

  .group {
    margin: 0;
    padding: 1.6vh 1vh 0.8vh;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--ink-muted);
  }

  .group:first-child {
    padding-top: 0;
  }

  /* Lines out of sight are not laid out or painted: a library of a thousand scrolls as a
     short one. */
  .game {
    display: flex;
    align-items: center;
    gap: 1.2vh;
    width: 100%;
    height: 4.4vh;
    padding: 0 1vh;
    border-radius: var(--radius-s);
    font-size: var(--text-s);
    content-visibility: auto;
    contain-intrinsic-height: 4.4vh;
    /* The group's name comes along with its first line. */
    scroll-margin: 5vh 0;
  }

  .game:hover {
    background: rgb(255 255 255 / 0.07);
  }

  .game.current {
    background: rgb(255 255 255 / 0.13);
  }

  .game.focused {
    background: var(--focus);
    color: var(--stage);
    font-weight: 600;
  }

  .game img,
  .letter {
    flex: none;
    width: 3.2vh;
    height: 3.2vh;
    border-radius: 0.5vh;
  }

  .game img {
    object-fit: contain;
  }

  .letter {
    display: grid;
    place-items: center;
    background: hsl(var(--hue) 45% 32%);
    color: var(--ink);
    font-size: var(--text-xs);
    font-weight: 700;
  }

  .title {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .away:not(.focused) .title {
    color: var(--ink-muted);
  }

  .away img,
  .away .letter {
    filter: grayscale(0.8) brightness(0.7);
  }
</style>
