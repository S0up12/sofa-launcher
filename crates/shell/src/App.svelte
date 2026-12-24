<script lang="ts">
  // Launcher: the game library from sofa-agent as a 3D carousel of cases, driven by `nav`
  // events. In a browser, where a mock library stands in for the agent, the keyboard does
  // the same: arrows, Enter (play), Escape (close), F (favourite), H (hide/unhide),
  // S (show hidden), V (view), L (layout), P (controller), A (art), O (settings), R (rescan),
  // G (Guide overlay), / (search; then type, Enter done, Escape cancel). In the case editor
  // / searches SteamGridDB under another name; on its Cover tab O adjusts the cover: arrows
  // move it, V / S zoom, P fill, Enter saves.
  import { tick, untrack } from "svelte";
  import {
    DEFAULT_SETTINGS,
    artUrl,
    hideWindow,
    closeGame,
    overlayPainted,
    launch,
    mockOverlay,
    onArt,
    onLibrary,
    setDemo,
    setWindowed,
    onWindowed,
    onAchievements,
    type Achievement,
    onOverlay,
    onNav,
    onPad,
    onLaunchers,
    onScanning,
    LAUNCHER_LABEL,
    type Launcher,
    onSettings,
    onTilt,
    rescan,
    setDirectPad,
    setFavorite,
    setHidden,
    toAgent,
    type ArtChoices,
    type ArtKind,
    type Overlay,
    type KeyAction,
    type PadStyle,
    type PowerMode,
    type Motion,
    type Settings,
    type UpdateState,
    onUpdate,
  } from "./agent";
  import { cubicOut } from "svelte/easing";
  import { fade, fly, scale } from "svelte/transition";
  import { isTauri } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import type { LucideIcon } from "@lucide/svelte";
  import ArrowLeftIcon from "@lucide/svelte/icons/arrow-left";
  import CheckIcon from "@lucide/svelte/icons/check";
  import ChevronLeftIcon from "@lucide/svelte/icons/chevron-left";
  import ChevronRightIcon from "@lucide/svelte/icons/chevron-right";
  import CropIcon from "@lucide/svelte/icons/crop";
  import DeleteIcon from "@lucide/svelte/icons/delete";
  import DownloadIcon from "@lucide/svelte/icons/download";
  import HardDriveIcon from "@lucide/svelte/icons/hard-drive";
  import LibraryIcon from "@lucide/svelte/icons/library";
  import TrashIcon from "@lucide/svelte/icons/trash";
  import ExpandIcon from "@lucide/svelte/icons/expand";
  import EyeIcon from "@lucide/svelte/icons/eye";
  import EyeOffIcon from "@lucide/svelte/icons/eye-off";
  import GalleryHorizontalIcon from "@lucide/svelte/icons/gallery-horizontal";
  import GalleryHorizontalEndIcon from "@lucide/svelte/icons/gallery-horizontal-end";
  import Gamepad2Icon from "@lucide/svelte/icons/gamepad-2";
  import ImageIcon from "@lucide/svelte/icons/image";
  import ImagesIcon from "@lucide/svelte/icons/images";
  import TrophyIcon from "@lucide/svelte/icons/trophy";
  import PanelLeftIcon from "@lucide/svelte/icons/panel-left";
  import Rows3Icon from "@lucide/svelte/icons/rows-3";
  import GalleryThumbnailsIcon from "@lucide/svelte/icons/gallery-thumbnails";
  import LayoutGridIcon from "@lucide/svelte/icons/layout-grid";
  import ListFilterIcon from "@lucide/svelte/icons/list-filter";
  import InfoIcon from "@lucide/svelte/icons/info";
  import PlayIcon from "@lucide/svelte/icons/play";
  import RotateCcwIcon from "@lucide/svelte/icons/rotate-ccw";
  import SearchIcon from "@lucide/svelte/icons/search";
  import SettingsIcon from "@lucide/svelte/icons/settings";
  import StoreIcon from "@lucide/svelte/icons/store";
  import StarIcon from "@lucide/svelte/icons/star";
  import XIcon from "@lucide/svelte/icons/x";
  import MinusIcon from "@lucide/svelte/icons/minus";
  import SpaceIcon from "@lucide/svelte/icons/space";
  import SquareIcon from "@lucide/svelte/icons/square";
  import CopyIcon from "@lucide/svelte/icons/copy";
  import ZoomInIcon from "@lucide/svelte/icons/zoom-in";
  import ZoomOutIcon from "@lucide/svelte/icons/zoom-out";
  import Carousel from "./Carousel.svelte";
  import Disc from "./Disc.svelte";
  import Drop from "./Drop.svelte";
  import GameList, { type Entry } from "./GameList.svelte";
  import { ROWS, flatGrid, rowsGrid, type DiscLook } from "./stage";
  import SettingsMenu from "./Settings.svelte";
  import SetupPanel from "./Setup.svelte";
  import { navSound, play, type Sound } from "./sounds";
  import { glyph, KEY_ICON, keyLabel, tool, type Button, type Tool } from "./glyphs";
  import { LAYOUT_LABEL, WALL_ROWS, lapsTo, lastTop, layoutsOn, moveFocus, moveInLayout, moveInRows, pointerMoved, scrolledWall, shiftedWall, topFor, type Layout, type Nav, type Spot } from "./grid";
  import { locale, setDutch, tr, trCount } from "./i18n.svelte";
  import type { Key } from "./nl";
  import {
    FEATURED,
    featuredTiles,
    libraryLines,
    spotOf,
    VIEWS,
    VIEW_LABEL,
    canInstall,
    caseHex,
    hasPadChoice,
    hexRgb,
    hslRgb,
    rgbHsl,
    searchTiles,
    shellHex,
    shownTiles,
    tileHue,
    type ArtFit,
    type CaseColor,
    type GameTile,
    type Rgb,
    type View,
  } from "./library";

  /** After a launch, further launches are ignored this long (double click, key repeat). */
  const LAUNCH_LATCH_MS = 2_000;
  /** The disc comes out of its case and starts spinning before the launch (the agent then
   *  shows the game); matches the stage's OPEN_S plus a moment of spin. */
  const OPEN_MS = 1_900;
  /** A restarted shell shows the disc spinning this long (the cover fades meanwhile). */
  const RETURN_MS = 700;
  const READY_LIMIT_MS = 2_000;
  /** A disc that is out goes back in after this long if the launcher never hides. */
  const START_TIMEOUT_MS = 45_000;
  /** The mouse cursor hides again after this long without moving. */
  const CURSOR_IDLE_MS = 3_000;

  let games = $state<GameTile[]>([]);
  let loaded = $state(false);
  /** Set only from the agent's scanning messages. */
  let scanning = $state(false);
  /** Store clients on this PC, behind one icon in the top bar. */
  let launchers = $state<Launcher[]>([]);
  let padStyle = $state<PadStyle>("xbox");
  let vigemMissing = $state(false);
  let padConnected = $state(false);
  /** The agent's settings have arrived (before that the defaults stand in). */
  let settingsSeen = $state(false);
  let settings = $state<Settings>(DEFAULT_SETTINGS);
  /** Keyboard and mouse in use: no controller connected, or they were used last. Hints
   *  then show keys. */
  let keys = $state(true);
  /** Button glyphs: keys, else the menu's choice, else the connected pad's. */
  const style = $derived(keys ? "keyboard" : (settings.ui.glyphs ?? padStyle));
  /** Windows' animation effects are off: no motion at all. */
  const osStill = matchMedia("(prefers-reduced-motion: reduce)").matches;
  /** Settings menu (Y) open. */
  let menu = $state(false);
  let menuPanel = $state<SettingsMenu>();
  // Pad/keyboard navigation hides the mouse cursor until the mouse really moves.
  let cursorHidden = $state(true);
  // CSS `cursor: none` only applies once Windows sees the mouse move; hide the OS cursor
  // directly so a still cursor disappears too.
  $effect(() => {
    const visible = !cursorHidden;
    if (isTauri()) void getCurrentWindow().setCursorVisible(visible).catch(() => {});
  });
  let lastMouse = { x: -1, y: -1 };
  let cursorTimer: ReturnType<typeof setTimeout> | undefined;

  function onMouseMove(event: MouseEvent) {
    // Chromium also fires mousemove when content shifts under a still cursor.
    if (event.screenX === lastMouse.x && event.screenY === lastMouse.y) return;
    const first = lastMouse.x < 0;
    lastMouse = { x: event.screenX, y: event.screenY };
    if (first) return;
    awake();
    showCursor();
  }

  /** The mouse is in use: cursor shown (until it rests), hints as keys. */
  function showCursor() {
    keys = true;
    cursorHidden = false;
    clearTimeout(cursorTimer);
    cursorTimer = setTimeout(() => (cursorHidden = true), CURSOR_IDLE_MS);
  }

  /** What each pad button does (as the agent sends them; Y is Settings, View is Hide). */
  const BUTTON_NAV: Record<Button, Nav> = {
    south: "accept",
    east: "back",
    west: "west",
    north: "settings",
    lb: "left_shoulder",
    rb: "right_shoulder",
    ls: "layout",
    rs: "art",
    rt: "search",
    lt: "installed",
    start: "menu",
    select: "view",
  };

  /** Clicks on an action button or a button hint (or a key drawn on its own, e.g. LB/RB
   *  beside tabs) press that button: everything the pad does, the mouse can too. */
  function onClick(event: MouseEvent) {
    const target = event.target as Element;
    const hint = target.closest(".hints > span");
    const keyEl = target.closest("[data-b]") ?? [...(hint?.querySelectorAll("[data-b]") ?? [])].at(-1);
    const b = keyEl?.getAttribute("data-b") as Button | null;
    if (!b) return;
    keys = true;
    handleNav(BUTTON_NAV[b]);
    showCursor();
  }

  /** Right click (and the mouse's back button) is Back. */
  function onContextMenu(event: MouseEvent) {
    event.preventDefault();
    keys = true;
    handleNav("back");
    showCursor();
  }

  function onMouseUp(event: MouseEvent) {
    if (event.button !== 3) return;
    event.preventDefault();
    keys = true;
    handleNav("back");
    showCursor();
  }

  // The wheel moves through cases (sideways in the rows, down the wall), lists and
  // screenshots, and zooms a cover being adjusted. One step per notch.
  const WHEEL_STEP = 100;
  let wheeled = 0;
  function onWheel(event: WheelEvent) {
    // The game list scrolls itself.
    if ((event.target as Element).closest?.(".list")) {
      awake();
      showCursor();
      return;
    }
    event.preventDefault();
    const d = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
    wheeled += event.deltaMode === WheelEvent.DOM_DELTA_LINE ? d * 33 : d;
    if (Math.abs(wheeled) < WHEEL_STEP) return;
    const on = wheeled > 0;
    wheeled = 0;
    if (desk && browsing()) return scrollDesk(on ? 1 : -1);
    if (lined && browsing()) return (d === event.deltaY ? scrollRows : scrollRow)(on ? 1 : -1);
    const library = !overlay && !menu && !stores && !picker && !selected && !typing;
    // On the (still) wall the wheel shifts it a column, as left/right do.
    const nav: Nav = fitEdit
      ? on ? "left_shoulder" : "right_shoulder"
      : shots || library
        ? on ? "right" : "left"
        : on ? "down" : "up";
    keys = true;
    zone = "games";
    handleNav(nav);
    showCursor();
  }
  $effect(() => {
    // Not passive: the page itself must not scroll.
    addEventListener("wheel", onWheel, { passive: false });
    return () => removeEventListener("wheel", onWheel);
  });
  /** Show hidden games too (so they can be un-hidden). */
  let showHidden = $state(false);
  /** Focus follows the game, not the slot, so library updates do not move it. */
  let focusedId = $state<string | undefined>(undefined);
  /** Art files (by path) that failed to load fall back to the generated tile. */
  let brokenArt = $state<Record<string, true>>({});
  let now = $state(new Date());
  let launchingUntil = 0;
  /** The game whose details are open (A on a case): its case stands alone, Play starts it. */
  let selected = $state<string>();
  /** The game being started: its case opens and the disc spins until the game takes over. */
  let playing = $state<string>();
  /** `playing` was taken over from before this shell started: its disc is already out. */
  let restored = $state(false);
  let carousel = $state<ReturnType<typeof Carousel>>();
  /** A disc is out of its case. Once the game is over it goes back in first: the library
   *  waits for that, and a press only hurries it. */
  let discOut = $state(false);
  /** The agent was asked to start `playing` (the disc is out). */
  let launched = false;
  /** The started game has the focus: the stage sleeps. */
  let gameUp = $state(false);
  /** The agent showed a Guide menu and the game has not ended. Also true in a shell started
   *  again mid-game, which has no `playing`. */
  let midGame = $state(false);
  let launchTimer: ReturnType<typeof setTimeout> | undefined;
  let startTimer: ReturnType<typeof setTimeout> | undefined;
  let launches = 0;

  /** Sort order / view (LB) and carousel arrangement (L3); they start as set in Settings. */
  let view = $state<View>(DEFAULT_SETTINGS.ui.default_view);
  let layout = $state<Layout>(DEFAULT_SETTINGS.ui.default_layout);
  /** The launcher is in a window (Desktop layout, Window chosen, no game running). */
  let windowed = $state(false);
  let maximized = $state(false);
  /** The window button the mouse is on (-1: none), for the droplet behind it. */
  let winAt = $state(-1);
  /** The Display settings with the current layout's own look over them. */
  const ui = $derived.by(() => {
    const own = Object.entries(settings.ui.layouts?.[layout] ?? {}).filter(([, v]) => v !== null);
    return { ...settings.ui, ...Object.fromEntries(own) } as Settings["ui"];
  });
  const motion = $derived<Motion>({
    cases: !osStill && settings.ui.case_motion,
    disc: !osStill && settings.ui.disc_animation,
    glint: !osStill && ui.glint,
    fades: !osStill && settings.ui.fades,
    trailers: !osStill && settings.ui.trailers,
  });
  // Settings > Text size scales every font size (theme.css).
  $effect(() => {
    const scale = { normal: 1, large: 1.15, larger: 1.3 }[settings.ui.text_size] ?? 1;
    document.documentElement.style.setProperty("--text-scale", String(scale));
  });
  // Settings > High contrast, or Windows asking for more (theme.css, `.contrast`).
  const osContrast = matchMedia("(prefers-contrast: more)").matches;
  $effect(() => {
    document.documentElement.classList.toggle("contrast", osContrast || settings.ui.contrast);
  });
  /** Search (RT): `query` filters the carousel; the letter board is up while `typing`. */
  let query = $state("");
  let typing = $state(false);
  let keyFocus = $state(0);
  /** Focus before the search opened, for cancel. */
  let beforeSearch: string | undefined;
  /** The library as shown: games not installed only when Settings says so. */
  const shown = $derived(settings.ui.show_uninstalled ? games : games.filter((g) => g.installed));
  const tiles = $derived(searchTiles(shownTiles(shown, showHidden, view), query));
  /** Right-stick tilt of the focused case, percent. */
  let tilt = $state<[number, number]>([0, 0]);
  const focused = $derived(
    Math.max(
      0,
      tiles.findIndex((t) => t.id === focusedId),
    ),
  );
  const visibleCount = $derived(shown.filter((g) => !g.hidden).length);
  const hiddenCount = $derived(shown.length - visibleCount);
  const installedCount = $derived(shown.filter((g) => !g.hidden && g.installed).length);
  const focusedTile = $derived(tiles[focused] as GameTile | undefined);

  /** With the keyboard and mouse the wall stands still at this column: hovering only
   *  brings a case forward, left/right shift the wall a column. A pad turns it to the
   *  focus. */
  let wallCol = $state(0);
  const LAYOUT_ICON: Record<Layout, LucideIcon> = {
    coverflow: GalleryHorizontalIcon,
    shelf: GalleryHorizontalEndIcon,
    wall: LayoutGridIcon,
    spotlight: GalleryThumbnailsIcon,
    rows: Rows3Icon,
    desktop: PanelLeftIcon,
  };

  /** Columns either side of the middle that are on screen. */
  const WALL_SEEN = 4;
  const wallStill = $derived(keys && layout === "wall");
  $effect(() => {
    const col = Math.floor(focused / WALL_ROWS);
    // The focus jumped out of sight (search, view change, home): the wall follows it.
    if (!wallStill || Math.abs(col - wallCol) > WALL_SEEN) wallCol = col;
  });

  /** The mouse moves through the cases (nothing over them, no details open). */
  const browsing = () => !(setup || entry || selected || playing || discOut || overlay || menu || stores || picker || fitEdit || (typing && !listSearch));

  /** Shift the still wall a column (`dir`), the focus with it so the same spot stays in front. */
  function shiftWall(dir: 1 | -1) {
    const to = shiftedWall(focused, wallCol, dir, tiles.length);
    if (!to) return;
    wallCol = to.col;
    focusIndex(to.focused);
  }

  // --- Desktop: the game list beside the flat wall ------------------------------------
  const desk = $derived(layout === "desktop");
  let width = $state(innerWidth);
  let height = $state(innerHeight);
  // A minimised window can be 0 x 0: as 16:9 then.
  const flat = $derived(flatGrid(width && height ? (100 * width) / height : 178));
  /** First row of the flat wall in view. It follows the focus just far enough; the wheel and
   *  a drag scroll it. The mouse may point at the part row below the whole ones as it is. */
  let deskTop = $state(0);
  $effect(() => {
    void selected; // back from the details of a case on the part row: in full view
    const seen = flat.rows + (pointedAt ? 1 : 0);
    deskTop = topFor(focused, untrack(() => deskTop), tiles.length, flat.cols, flat.rows, seen);
  });

  function scrollDesk(dir: 1 | -1) {
    showCursor();
    if (awake()) return;
    const to = scrolledWall(focused, deskTop, dir, tiles.length, flat.cols, flat.rows);
    if (!to) return;
    pointedAt = true;
    zone = "games";
    deskTop = to.top;
    focusIndex(to.focused);
    sound(navSound(dir > 0 ? "down" : "up"));
  }

  // --- Rows: the last played, the favourites and every store, each in a row ------------
  const lined = $derived(layout === "rows");
  const rowsFit = $derived(rowsGrid(width && height ? (100 * width) / height : 178));
  const today = $derived(Math.floor(now.getTime() / 86_400_000));
  const lines = $derived.by(() => {
    if (!lined) return [];
    const storesOnly = view === "favorites" || !!query;
    const list = libraryLines(tiles, storesOnly);
    const featured = storesOnly ? [] : featuredTiles(tiles, today);
    // Its details are open: it stays, whatever changes there (the star taken off).
    const open = selected && lineId === FEATURED ? tiles.find((t) => t.id === selected) : undefined;
    if (open && !featured.includes(open)) featured.push(open);
    return featured.length ? [{ id: FEATURED, name: "", tiles: featured, extra: true }, ...list] : list;
  });
  /** There is a banner over the rows (it is then the first of `lines`). */
  const banner = $derived(lines[0]?.id === FEATURED);
  /** The banner's game when last there, its button (Play, More info), and when it went on to
   *  another game by itself. */
  let bannerAt = 0;
  let bannerButton = $state(0);
  let bannerTurned = 0;
  /** A press this soon after that was meant for the game before. */
  const TURNED_MS = 700;
  /** The row the focus is in: a game can be in more than one. Not there: its store's. */
  let lineId = $state<string>(FEATURED);
  const spot = $derived(spotOf(lines, lineId, focusedTile?.id));
  const onBanner = $derived(banner && spot.line === 0);
  /** First row in view, and by row its first case in view. As `deskTop`. */
  let rowsTop = $state(0);
  let rowStarts = $state<Record<string, number>>({});
  const starts = $derived(
    lines.map((l) => Math.min(rowStarts[l.id] ?? 0, lastTop(l.tiles.length, 1, rowsFit.cols))),
  );
  $effect(() => {
    void selected;
    const { line, col } = spot;
    const l = lines[line];
    if (!l) return;
    const { cols } = rowsFit;
    untrack(() => {
      // The mouse may point at the part cases at the edges as they are.
      const more = pointedAt ? 1 : 0;
      // The banner has the screen to itself, with the first row's top under it.
      if (banner && line === 0) {
        rowsTop = 0;
        bannerAt = col;
        return;
      }
      rowsTop = Math.max(banner ? 1 : 0, topFor(line, rowsTop, lines.length, 1, ROWS.seen, ROWS.seen + more));
      const start = starts[line];
      rowStarts[l.id] = topFor(pointedAt ? Math.max(col, start) : col, start, l.tiles.length, 1, cols, cols + more);
    });
  });

  function focusSpot({ line, col }: Spot) {
    const l = lines[line];
    if (!l) return;
    lineId = l.id;
    focusedId = l.tiles[col]?.id;
  }

  /** The D-pad through the rows; on the banner left and right go over its buttons, and past
   *  them to its other games. */
  function rowsNav(nav: Nav) {
    if (onBanner) {
      const on = nav === "right" ? 1 : 0;
      if (nav === "down") focusSpot({ line: 1, col: starts[1] });
      else if (nav !== "left" && nav !== "right") return;
      else if (bannerButton !== on) bannerButton = on;
      else turnBanner(on ? 1 : -1);
    } else if (banner && spot.line === 1 && nav === "up") toBanner();
    else focusSpot(moveInRows(spot, nav, lines.map((l) => l.tiles.length), starts));
  }

  function toBanner() {
    bannerButton = 0;
    focusSpot({ line: 0, col: clampi(bannerAt, lines[0].tiles.length) });
  }

  function turnBanner(dir: 1 | -1) {
    focusSpot({ line: 0, col: clampi(spot.col + dir, lines[0].tiles.length) });
  }

  /** The wheel: a row on, the focus along on the same place on screen. */
  function scrollRows(dir: 1 | -1) {
    showCursor();
    if (awake()) return;
    const nav = dir > 0 ? "down" : "up";
    if (banner && (dir > 0 ? onBanner : rowsTop === 1)) {
      zone = "games";
      if (dir > 0) rowsNav(nav);
      else toBanner();
      sound(navSound(nav));
      return;
    }
    const to = scrolledWall(spot.line, rowsTop, dir, lines.length, 1, ROWS.seen);
    if (!to) return;
    pointedAt = true;
    zone = "games";
    rowsTop = to.top;
    focusSpot(moveInRows(spot, nav, lines.map((l) => l.tiles.length), starts));
    sound(navSound(nav));
  }

  /** A drag or the wheel sideways: the focused row a case on. */
  function scrollRow(dir: 1 | -1) {
    showCursor();
    if (awake()) return;
    if (onBanner) return turnBanner(dir);
    const l = lines[spot.line];
    const to = l && scrolledWall(spot.col, starts[spot.line], dir, l.tiles.length, 1, rowsFit.cols);
    if (!to) return;
    pointedAt = true;
    zone = "games";
    rowStarts[l.id] = to.top;
    focusSpot({ line: spot.line, col: to.focused });
    sound(navSound(dir > 0 ? "right" : "left"));
  }

  const entries = $derived.by((): Entry[] => {
    if (!desk) return [];
    const favs = view === "favorites" ? [] : tiles.filter((t) => t.favorite);
    const group = (id: string, name: string, list: GameTile[]) =>
      list.map((tile, i): Entry => ({ key: `${id}:${tile.id}`, tile, group: i ? undefined : name }));
    return [
      ...group("fav", tr("Favourites"), favs),
      ...group("all", view === "favorites" ? tr("Favourites") : showHidden ? tr("All and hidden games") : tr("All games"), tiles),
    ];
  });
  /** The D-pad's line in the list (zone "list"); elsewhere the focused game's is marked. */
  let listKey = $state("search");
  const listAt = $derived.by(() => {
    const all = `all:${focusedTile?.id}`;
    if (zone !== "list") return all;
    // A line can go (no favourite any more, another filter).
    return listKey === "search" || !focusedTile || entries.some((e) => e.key === listKey) ? listKey : all;
  });
  /** The keyboard types in the list's own search box; a pad gets the letter board. */
  const listSearch = $derived(typing && keys && desk);

  /** Up / down the list, the wall along with it. False: a button for the game itself. */
  function listNav(nav: Nav): boolean {
    const at = entries.findIndex((e) => e.key === listAt);
    const go = (i: number) => {
      const e = entries[i];
      listKey = e?.key ?? "search";
      if (e) focusedId = e.tile.id;
    };
    switch (nav) {
      case "up":
        if (at < 0) zone = "bar";
        else go(at - 1);
        return true;
      case "down":
        if (entries.length) go(Math.min(at + 1, entries.length - 1));
        return true;
      case "accept":
        if (at < 0) openSearch();
        else selected = entries[at].tile.id;
        return true;
      case "right":
      case "back":
        zone = "games";
        return true;
      case "left":
        return true;
      default:
        return false;
    }
  }

  function pickEntry(e: Entry) {
    if (listSearch) leaveSearch();
    showCursor();
    zone = "list";
    listKey = e.key;
    focusedId = selected = e.tile.id;
    sound("accept");
  }

  const time = $derived(
    now.toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit", hour12: settings.ui.clock === "h12" }),
  );

  /** Spotlight: rounds of its loop so far, so the strip glides on past the last game. */
  let lap = $state(0);
  function focusIndex(index: number) {
    if (layout === "spotlight") lap += lapsTo(focused, index, tiles.length);
    focusedId = tiles[index]?.id;
  }

  /** Start focus: the middle case in coverflow (as many tucked away on each side), else the first. */
  function home() {
    // Among the rows (another view picked there): the first one, not up to the banner.
    if (lined) focusSpot({ line: banner && lineId !== FEATURED ? 1 : 0, col: 0 });
    else focusIndex(layout === "coverflow" ? Math.floor((tiles.length - 1) / 2) : 0);
    // A disc that is out keeps its case in view (the library can arrive after it).
    if (playing) focusedId = playing;
  }

  const sound = (s: Sound | undefined) => settings.ui.sounds && play(s, settings.ui.volume);

  function tryLaunch(tile: GameTile | undefined) {
    if (!tile || !canInstall(tile)) return;
    const t = performance.now();
    if (t < launchingUntil) return;
    launchingUntil = t + LAUNCH_LATCH_MS;
    sound("launch");
    const id = tile.id;
    // Not installed: the store takes over, no disc to spin.
    if (!tile.installed) return void launch(id);
    playing = id;
    restored = false;
    launched = false;
    const n = ++launches;
    clearTimeout(launchTimer);
    launchTimer = setTimeout(() => {
      launched = true;
      void launch(id);
    }, motion.disc ? OPEN_MS : 0);
    // ponytail: the agent sends no "launch failed"; the case just closes after the timeout
    // (unless the game came up and took the focus).
    clearTimeout(startTimer);
    startTimer = setTimeout(() => n === launches && (playing = undefined), START_TIMEOUT_MS);
  }

  /** Back during the opening: the disc goes back in and the details stay (too late once
   *  the game was started). */
  function cancelPlay() {
    clearTimeout(launchTimer);
    playing = undefined;
    launchingUntil = 0;
  }

  /** A restarted shell after a game: once the cases are drawn, have the agent lift its
   *  cover screen, then put the disc back. */
  async function putBack() {
    const until = performance.now() + READY_LIMIT_MS;
    do await new Promise((done) => setTimeout(done, 50));
    while (!carousel?.drawn() && performance.now() < until);
    void toAgent({ type: "ready" });
    setTimeout(endPlay, RETURN_MS);
  }

  /** The game took over (or ended): the disc goes back in and the library is next. */
  function endPlay() {
    clearTimeout(launchTimer);
    clearTimeout(startTimer);
    launched = false;
    gameUp = false;
    playing = undefined;
    selected = undefined;
  }

  function detailsNav(nav: Nav) {
    const tile = tiles[focused];
    if (tile?.id !== selected) {
      selected = undefined;
      return;
    }
    if (nav === "accept") tryLaunch(tile);
    else if (nav === "west" && tile.installed && tile.uninstall) askUninstall(tile.id);
    else if (nav === "back") selected = undefined;
    else if (nav === "menu") {
      // It leaves the Favourites view or row: the details close on its neighbour.
      if (tile.favorite && (view === "favorites" || lines[spot.line]?.id === "favorites")) focusNeighbour();
      void setFavorite(tile.id, !tile.favorite);
    }
    else if (nav === "settings" && tile.about?.screenshots?.length) shots = { list: tile.about.screenshots, at: 0 };
    else if (nav === "view" && trophyList.length) trophyAt = 0;
  }

  /** The open game's Steam achievements (asked for when its details open). */
  let trophies = $state<{ game: string; list: Achievement[] }>();
  $effect(() => onAchievements((game, list) => (trophies = { game, list })));
  $effect(() => {
    if (selected?.startsWith("steam:")) void toAgent({ type: "achievements", game_id: selected });
  });
  /** Earned first (newest on top), then locked, the hidden ones last. */
  const trophyList = $derived(
    trophies && trophies.game === selected
      ? [...trophies.list].sort(
          (a, b) => (b.unlocked ?? -1) - (a.unlocked ?? -1) || Number(a.hidden) - Number(b.hidden),
        )
      : [],
  );
  const trophyCount = $derived(trophyList.filter((a) => a.unlocked !== null).length);
  /** The achievements list over the details (View): the focused row; none: closed. */
  let trophyAt = $state<number>();
  /** The mouse picked the row: the list stays where it is (it scrolls for the pad). */
  let trophyMouse = false;
  const earnedOn = (s: number) =>
    s ? new Date(s * 1000).toLocaleDateString(locale(), { day: "numeric", month: "short", year: "numeric" }) : tr("Earned");

  function trophiesNav(nav: Nav) {
    const n = trophyList.length;
    if (trophyAt === undefined) return;
    trophyMouse = false;
    if (nav === "up" || nav === "down") trophyAt = clampi(trophyAt + (nav === "up" ? -1 : 1), n);
    else if (nav === "left_shoulder" || nav === "right_shoulder")
      trophyAt = clampi(trophyAt + (nav === "left_shoulder" ? -6 : 6), n);
    else if (nav === "back" || nav === "view" || nav === "accept") trophyAt = undefined;
  }

  /** Uninstall asks for a second press within this long. */
  const UNINSTALL_ASK_MS = 4_000;
  let uninstallAsk = $state<string>();
  let uninstallTimer: ReturnType<typeof setTimeout> | undefined;

  /** First press asks, the second hands the game to its uninstaller (which asks again). */
  function askUninstall(id: string) {
    clearTimeout(uninstallTimer);
    if (uninstallAsk === id) {
      uninstallAsk = undefined;
      void toAgent({ type: "uninstall", game_id: id });
      return;
    }
    uninstallAsk = id;
    uninstallTimer = setTimeout(() => (uninstallAsk = undefined), UNINSTALL_ASK_MS);
  }

  /** The details' screenshots full screen (Y): left / right or LB / RB browse. */
  let shots = $state<{ list: string[]; at: number }>();

  /** The store's small copy of a screenshot: it arrives long before the full-size one. */
  const small = (url: string) => url.replace(".1920x1080.", ".600x338.");
  // The next and previous screenshots load while this one is looked at.
  $effect(() => {
    if (!shots) return;
    const { list, at } = shots;
    for (const i of [at + 1, at - 1]) new Image().src = list[(i + list.length) % list.length];
  });

  function shotsNav(s: { list: string[]; at: number }, nav: Nav) {
    const n = s.list.length;
    switch (nav) {
      case "left":
      case "left_shoulder":
        s.at = (s.at + n - 1) % n;
        return;
      case "right":
      case "right_shoulder":
        s.at = (s.at + 1) % n;
        return;
      case "back":
      case "settings":
      case "accept":
        shots = undefined;
    }
  }

  function focusNeighbour() {
    const [list, at] = lined ? [lines[spot.line].tiles, spot.col] : [tiles, focused];
    focusedId = (list[at + 1] ?? list[at - 1] ?? tiles[focused + 1] ?? tiles[focused - 1])?.id;
  }

  function toggleHidden(tile: GameTile | undefined) {
    if (!tile) return;
    const hide = !tile.hidden;
    if (hide && !showHidden) {
      // The tile is about to disappear: keep the focus on its neighbour.
      focusNeighbour();
    }
    void setHidden(tile.id, hide);
  }

  /** A newer sofa found by the agent: a dot on the Settings icon until it is installed (the
   *  agent then finds none newer). */
  let update = $state<UpdateState>();
  $effect(() => onUpdate((u) => (update = u)));

  /** A switch just made (view, layout, filter, controller), fading in and out bottom right.
   *  `n` restarts the fade when the same text comes again. */
  let notice = $state<{ text: string; n: number }>();
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  const NOTICE_MS = 1600;
  function notify(text: string, ms = NOTICE_MS) {
    notice = { text, n: (notice?.n ?? 0) + 1 };
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => (notice = undefined), ms);
  }

  function nextView() {
    view = VIEWS[(VIEWS.indexOf(view) + 1) % VIEWS.length];
    notify(tr(VIEW_LABEL[view]));
    home();
  }

  function nextLayout() {
    const on = layoutsOn(settings.ui);
    layout = on[(on.indexOf(layout) + 1) % on.length];
    lap = 0;
    notify(tr(LAYOUT_LABEL[layout]));
    // Rows opens on its banner.
    if (lined) {
      lineId = FEATURED;
      home();
    }
  }

  function toggleShowHidden() {
    showHidden = !showHidden;
    notify(showHidden ? tr("Hidden games") : tr("Games"));
    if (!tiles.some((t) => t.id === focusedId)) home();
  }

  function toggleUninstalled() {
    const all = !settings.ui.show_uninstalled;
    notify(all ? tr("All games") : tr("Installed games"));
    void toAgent({ type: "set_setting", path: "/ui/show_uninstalled", value: all });
  }

  // --- Search: a letter board for the pad; a keyboard types directly ---
  const KEYS = [..."ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890", " ", "⌫", "Done"];
  /** Drawn, not written: a word outgrows its key in some languages and text sizes. */
  const KEY_ICONS: Record<string, { icon: LucideIcon; label: Key }> = {
    " ": { icon: SpaceIcon, label: "Space" },
    "⌫": { icon: DeleteIcon, label: "Delete" },
    Done: { icon: CheckIcon, label: "Done" },
  };
  const KEY_COLUMNS = 13;
  const QUERY_MAX = 30;

  function openSearch() {
    beforeSearch = focusedId;
    typing = true;
  }

  /** Done keeps the filter; cancel (or done with nothing typed) drops it and the focus goes back. */
  function closeSearch(keep: boolean) {
    typing = false;
    if (keep && query.trim()) return;
    query = "";
    focusedId = beforeSearch;
  }

  /** On to the results by mouse or arrow: the filter and the focus stay as they are. */
  function leaveSearch() {
    typing = false;
    query = query.trim();
  }

  /** `text` with `key` typed: lower case, capped, no leading or double spaces. */
  function typed(text: string, key: string): string {
    if (text.length >= QUERY_MAX || (key === " " && (!text || text.endsWith(" ")))) return text;
    return text + key.toLowerCase();
  }

  function typeText(text: string) {
    query = typed(query, text);
    home();
  }

  function backspace() {
    query = query.slice(0, -1);
    home();
  }

  /** What a letter board types into: the library search or the case editor's search. */
  type Board = { type: (key: string) => void; del: () => void; done: () => void; cancel: () => void };
  const searchBoard: Board = {
    type: typeText,
    del: backspace,
    done: () => closeSearch(true),
    cancel: () => closeSearch(false),
  };

  function boardNav(board: Board, nav: Nav) {
    switch (nav) {
      case "accept": {
        const k = KEYS[keyFocus];
        if (k === "⌫") board.del();
        else if (k === "Done") board.done();
        else board.type(k);
        return;
      }
      case "west":
        board.del();
        return;
      case "menu":
      case "search":
        board.done();
        return;
      case "back":
        board.cancel();
        return;
      default:
        keyFocus = moveFocus(keyFocus, nav, KEYS.length, KEY_COLUMNS);
    }
  }

  // --- Guide overlay (mid-game menu) ---
  let overlay = $state<Overlay | undefined>(undefined);
  let overlayFocus = $state(0);
  const POWER_MODES: PowerMode[] = ["efficiency", "balanced", "performance"];
  const POWER_LABEL: Record<PowerMode, Key> = {
    efficiency: "Best efficiency",
    balanced: "Balanced",
    performance: "Best performance",
  };
  /** `group`: a heading over this row; `value`: shown on the right. */
  type OverlayItem = { label: string; run: () => void; group?: string; value?: string };
  const SLEEP_TIMES = [30, 60, 90, 120];
  const sleepMinutes = $derived(overlay?.sleep_in == null ? undefined : Math.ceil(overlay.sleep_in / 60));
  /** The sleep timer's last minute: the agent brought the menu up to ask. */
  const sleepSoon = $derived(sleepMinutes !== undefined && sleepMinutes <= 1);
  const overlayItems = $derived.by((): OverlayItem[] => {
    const mode = overlay?.power_mode;
    const sleepNow = () => void toAgent({ type: "power", action: "sleep" });
    if (sleepSoon) {
      return [
        { label: tr("Stay awake"), run: resume, group: tr("Sleeping in a minute") },
        { label: tr("Sleep now"), run: sleepNow },
      ];
    }
    return [
      { label: tr("Resume"), run: resume, group: tr("Game") },
      {
        label: tr("Close game"),
        // The game gets the front: some ask to confirm in their own menu. sofa is the
        // backdrop behind it; the disc goes back in when the agent says the game is gone.
        run: () => void closeGame().then(() => (overlay = undefined)),
      },
      {
        label: tr("Library"),
        // The game keeps running: so does its disc. A or B goes back to it.
        run: () => (overlay = undefined),
      },
      ...(mode
        ? [
            {
              label: tr("Power mode"),
              value: tr(POWER_LABEL[mode]),
              group: "PC",
              run: () => {
                const next = POWER_MODES[(POWER_MODES.indexOf(mode) + 1) % POWER_MODES.length];
                void toAgent({ type: "set_power_mode", mode: next });
              },
            },
          ]
        : []),
      { label: tr("Swap display"), run: () => void toAgent({ type: "swap_display" }), group: mode ? undefined : "PC" },
      { label: tr("Sleep"), run: sleepNow, group: tr("Power") },
      {
        label: tr("Sleep timer"),
        value: sleepMinutes === undefined ? tr("Off") : `${sleepMinutes} min`,
        run: () => {
          const minutes = SLEEP_TIMES.find((t) => t > (sleepMinutes ?? 0)) ?? null;
          void toAgent({ type: "set_sleep_timer", minutes });
        },
      },
      { label: tr("Restart"), run: () => void toAgent({ type: "power", action: "restart" }) },
      { label: tr("Shut down"), run: () => void toAgent({ type: "power", action: "shut_down" }) },
    ];
  });

  /** Back to the game: once the button is released (or the game gets the press too) the agent
   *  hides the shell. The menu stays until then, or the library shows for a frame. */
  let resuming = false;
  function resume() {
    resuming = true;
    void toAgent({ type: "resume" });
  }

  function overlayNav(nav: Nav) {
    const count = overlayItems.length;
    if (nav === "up") overlayFocus = (overlayFocus + count - 1) % count;
    else if (nav === "down") overlayFocus = (overlayFocus + 1) % count;
    else if (nav === "accept") overlayItems[overlayFocus]?.run();
    else if (nav === "back") resume();
  }

  // --- Launchers: the store clients, to update, install or remove games there ---
  let stores = $state<{ at: number }>();
  const storeItems = $derived(launchers.map((l) => ({ label: LAUNCHER_LABEL[l], run: () => openLauncher(l) })));

  function openLauncher(l: Launcher) {
    stores = undefined;
    // Longer than other notices: a client that is not running yet takes a while.
    notify(tr("Opening {app}…", { app: LAUNCHER_LABEL[l] }), 6000);
    void toAgent({ type: "open_launcher", launcher: l });
  }

  function storesNav(s: { at: number }, nav: Nav) {
    const count = storeItems.length;
    if (nav === "back" || !count) stores = undefined;
    else if (nav === "up") s.at = (s.at + count - 1) % count;
    else if (nav === "down") s.at = (s.at + 1) % count;
    else if (nav === "accept") storeItems[clampi(s.at, count)].run();
  }

  // --- Case editor (R3): a game's cover, disc, background and logo (Steam store and
  // SteamGridDB choices) and its case colour ---
  type PickerKind = ArtKind | "case";
  const ART_KINDS: PickerKind[] = ["grid", "disc", "hero", "logo", "case"];
  const ART_LABEL: Record<PickerKind, Key> = { grid: "Cover", disc: "Disc", hero: "Background", logo: "Logo", case: "Case" };
  /** What West puts back, per tab. */
  const RESET_LABEL: Record<PickerKind, Key> = {
    grid: "Generated cover",
    disc: "The cover on the disc",
    hero: "No background",
    logo: "No logo",
    case: "Automatic colour",
  };
  type Paint = Exclude<CaseColor, "platform">;
  /** The case tab: preset colours, then any colour on the sliders below them. West puts the
   *  game back on the Settings colour. */
  const CASE_PRESETS: Paint[] = [
    "black",
    [118, 122, 130],
    [236, 236, 232],
    "red",
    [112, 22, 34],
    [236, 104, 20],
    [242, 190, 0],
    "green",
    [0, 132, 132],
    "blue",
    [96, 44, 170],
    [222, 52, 132],
  ];
  /** Hue, saturation, lightness: D-pad step each. */
  const SLIDERS = [
    { label: "Hue", max: 359, step: 6 },
    { label: "Saturation", max: 100, step: 4 },
    { label: "Lightness", max: 100, step: 3 },
  ] as const;
  /** The case tab's state: `row` 0 is the presets, then the sliders; `color` is shown and
   *  used on A. */
  type CasePaint = { row: number; hsl: Rgb; color: Paint };
  /** `search`: the name SteamGridDB is asked under instead of the game's own; `draft`: the
   *  next one, while the letter board is up. */
  type Picker = {
    id: string;
    title: string;
    kind: PickerKind;
    art?: ArtChoices;
    focus: number;
    search?: string;
    draft?: string;
    paint?: CasePaint;
  };
  let picker = $state<Picker | undefined>(undefined);
  /** What was picked since the editor opened, per tab (`null`: back to the automatic one;
   *  left out: untouched): marks the picks. Each pick goes to the agent at once (a picture
   *  starts downloading), so leaving the editor keeps everything. */
  type Edits = { [K in ArtKind]?: number | null } & { case?: Paint | null; fit?: ArtFit | null; discFit?: ArtFit | null };
  let edits = $state<Edits>({});
  /** First-run setup is up until finished or skipped (Settings > System runs it again). */
  const setup = $derived(settingsSeen && !settings.ui.setup_done && !overlay && !playing && !midGame);
  let setupPanel = $state<ReturnType<typeof SetupPanel>>();

  /** Text asked for by setup (the SteamGridDB key): the letter board, or the keyboard. */
  let entry = $state<{ text: string; note: string; done: (text: string) => void }>();
  const ENTRY_MAX = 64;
  const entryBoard: Board = {
    type: (key) => entry && (entry.text = (entry.text + key).slice(0, ENTRY_MAX)),
    del: () => entry && (entry.text = entry.text.slice(0, -1)),
    done: () => {
      const e = entry;
      entry = undefined;
      e?.done(e.text);
    },
    cancel: () => (entry = undefined),
  };

  /** Pasting into the entry (a key copied from the browser). */
  function onPaste(event: ClipboardEvent) {
    if (!entry) return;
    event.preventDefault();
    entryBoard.type((event.clipboardData?.getData("text") ?? "").trim());
  }

  /** A panel is over the library: its buttons, not the library's, are the ones to press. */
  const panel = $derived(menu || !!stores || !!picker || !!shots || trophyAt !== undefined || setup);
  /** Thumbnails that failed to load are left out. */
  let brokenThumbs = $state<Record<string, true>>({});
  const pickerChoices = $derived(picker?.art?.choices.filter((c) => artUrl(c.thumb) && !brokenThumbs[c.thumb]) ?? []);
  const pickerCount = $derived(picker?.kind === "case" ? CASE_PRESETS.length : pickerChoices.length);
  const pickerFocus = $derived(Math.max(0, Math.min(picker?.focus ?? 0, pickerCount - 1)));

  const pickerTools = $derived.by(() => {
    const p = picker;
    if (!p) return [];
    const press = (nav: Nav) => () => picker && pickerNav(picker, nav);
    return some(
      (p.kind === "grid" || p.kind === "disc") && canFit(p.id, p.kind === "disc") && tool("north", tr("Adjust"), CropIcon, press("settings")),
      p.kind === "case" && tool("south", tr("Use colour"), CheckIcon, press("accept")),
      tool("west", p.kind === "grid" ? tr("Generated cover") : p.kind === "disc" ? tr("Use the cover") : p.kind === "case" ? tr("Automatic") : tr("None"), RotateCcwIcon, press("west")),
      p.kind !== "case" && tool("rt", tr("Search"), SearchIcon, press("search")),
      tool("east", tr("Done"), XIcon, press("back")),
    );
  });

  // --- Icon rows and the D-pad between them (console style) ---------------------------
  const clampi = (i: number, n: number) => Math.max(0, Math.min(n - 1, i));
  const some = (...xs: (Tool | false | undefined)[]) => xs.filter((t): t is Tool => !!t);

  /** Where the D-pad is in the library: the games, the top bar (up from the games) or the
   *  focused game's icons (down); in Desktop also the game list (left). */
  let zone = $state<"games" | "bar" | "tools" | "list">("games");
  let barAt = $state(0);
  let toolAt = $state(0);
  let detailAt = $state(0);
  let pickerZone = $state<"strip" | "tools">("strip");
  let pickerToolAt = $state(0);

  const barTools = $derived(
    some(
      tool("rt", tr("Search"), SearchIcon, () => libraryAction("search")),
      tool("lb", tr(VIEW_LABEL[view]), ListFilterIcon, () => libraryAction("left_shoulder")),
      tool("lt", settings.ui.show_uninstalled ? tr("All games") : tr("Installed games"), settings.ui.show_uninstalled ? LibraryIcon : HardDriveIcon, toggleUninstalled),
      layoutsOn(settings.ui).length > 1 && tool("ls", tr(LAYOUT_LABEL[layout]), LAYOUT_ICON[layout], () => libraryAction("layout")),
      tool("rb", showHidden ? tr("Back to games") : tr("Hidden games"), showHidden ? ArrowLeftIcon : EyeOffIcon, () =>
        libraryAction("right_shoulder"),
      ),
      launchers.length > 0 &&
        !playing &&
        !midGame &&
        tool(undefined, launchers.length === 1 ? tr("Open {app}", { app: LAUNCHER_LABEL[launchers[0]] }) : tr("Launchers"), StoreIcon, () => {
          if (launchers.length === 1) openLauncher(launchers[0]);
          else stores = { at: 0 };
        }),
      { ...tool("north", tr("Settings"), SettingsIcon, () => libraryAction("settings")), notice: !!update?.available },
      // In a window its own close button is the one.
      (!!query || !windowed) &&
        tool("east", query ? tr("Clear search") : keys ? tr("Close · Ctrl+Alt+Home opens sofa again") : tr("Close"), XIcon, () =>
          libraryAction("back"),
        ),
    ),
  );

  const gameTools = $derived.by(() => {
    const t = focusedTile;
    if (!t) return [];
    return some(
      tool("start", t.favorite ? tr("Unfavourite") : tr("Favourite"), StarIcon, () => libraryAction("menu"), t.favorite),
      tool("select", t.hidden ? tr("Unhide") : tr("Hide"), t.hidden ? EyeIcon : EyeOffIcon, () => libraryAction("view")),
      tool("rs", tr("Case editor"), ImageIcon, () => libraryAction("art")),
      hasPadChoice(t) &&
        tool(
          "west",
          `${t.direct_pad ? tr("Controller direct") : tr("Controller as Xbox")}${t.pad_manual ? "" : ` (${tr("auto")})`}${vigemMissing && padStyle === "playstation" && !t.direct_pad ? ` · ${tr("needs ViGEmBus: winget install ViGEm.ViGEmBus")}` : ""}`,
          Gamepad2Icon,
          () => libraryAction("west"),
        ),
    );
  });

  const detailTools = $derived.by(() => {
    const t = focusedTile;
    if (!t) return [];
    return some(
      canInstall(t) &&
        tool("south", t.installed ? tr("Play") : tr("Install"), t.installed ? PlayIcon : DownloadIcon, () => detailsNav("accept")),
      tool("start", t.favorite ? tr("Unfavourite") : tr("Favourite"), StarIcon, () => detailsNav("menu"), t.favorite),
      !!t.about?.screenshots?.length && tool("north", tr("Screenshots"), ImagesIcon, () => detailsNav("settings")),
      !!trophyList.length &&
        tool("select", `${tr("Achievements")} ${trophyCount} / ${trophyList.length}`, TrophyIcon, () => detailsNav("view")),
      t.installed &&
        t.uninstall &&
        tool("west", uninstallAsk === t.id ? tr("Press again to uninstall") : tr("Uninstall"), TrashIcon, () => detailsNav("west")),
      tool("east", tr("Back"), ArrowLeftIcon, () => detailsNav("back")),
    );
  });
  // A game's details open on Play.
  $effect(() => {
    void selected;
    detailAt = 0;
    uninstallAsk = undefined;
    trophyAt = undefined;
  });

  /** D-pad along a row of icons: left / right move, A presses. False: not a row move. */
  function rowNav(tools: Tool[], at: number, nav: Nav, set: (i: number) => void): boolean {
    if (nav === "left" || nav === "right") {
      set(clampi(clampi(at, tools.length) + (nav === "left" ? -1 : 1), tools.length));
      return true;
    }
    if (nav === "accept") {
      tools[clampi(at, tools.length)]?.run();
      return true;
    }
    return false;
  }

  /** Art found since the editor opened, per game, kind and search (`undefined`: asked, no
   *  answer yet): switching tabs shows it at once. Dropped when the editor closes, so the
   *  next open looks again. */
  let artFound = new Map<string, ArtChoices | undefined>();
  const artKey = (id: string, kind: ArtKind, search?: string) => `${id}\n${kind}\n${search ?? ""}`;
  $effect(() => {
    if (!picker && !fitFrom) artFound = new Map();
  });

  /** Ask for all kinds at once (the agent looks them up side by side). */
  function findArt(id: string, search?: string) {
    for (const kind of ["grid", "disc", "hero", "logo"] as const) {
      const key = artKey(id, kind, search);
      if (artFound.has(key)) continue;
      artFound.set(key, undefined);
      void toAgent({ type: "find_art", game_id: id, kind, search });
    }
  }

  function openPicker(game: { id: string; title: string; search?: string } | undefined, kind: PickerKind) {
    if (!game) return;
    if (!picker) {
      pickerZone = "strip";
      edits = {};
    }
    const { id, title, search } = game;
    findArt(id, search);
    if (kind === "case") {
      const tile = games.find((g) => g.id === id);
      const own = edits.case !== undefined ? (edits.case ?? ui.case_color) : (tile?.case_color ?? ui.case_color);
      const color: Paint = own !== "platform" ? own : tile?.source === "xbox" ? "green" : "black";
      const hex = caseHex(color);
      const focus = Math.max(0, CASE_PRESETS.findIndex((c) => caseHex(c) === hex));
      picker = { id, title, kind, search, focus, paint: { row: 0, hsl: rgbHsl(hexRgb(hex)), color } };
      return;
    }
    picker = { id, title, kind, search, focus: 0, art: artFound.get(artKey(id, kind, search)) };
  }

  /** Slider `i` of the case tab to `value`; the colour follows. */
  function setSlider(paint: CasePaint, i: number, value: number) {
    const hsl: Rgb = [...paint.hsl];
    hsl[i] = value;
    paint.hsl = hsl;
    paint.color = hslRgb(hsl);
  }

  /** A slider's track: the colours it runs through. */
  function sliderTrack([h, s, l]: Rgb, i: number): string {
    if (i === 0) {
      const stops = [0, 60, 120, 180, 240, 300, 360].map((x) => `hsl(${x} ${s}% ${l}%)`);
      return `linear-gradient(to right, ${stops.join(", ")})`;
    }
    if (i === 1) return `linear-gradient(to right, hsl(${h} 0% ${l}%), hsl(${h} 100% ${l}%))`;
    return `linear-gradient(to right, #000, hsl(${h} ${s}% 50%), #fff)`;
  }

  /** Done asks for the typed name on all tabs; done with nothing typed, the automatic match. */
  function artBoard(p: Picker): Board {
    return {
      type: (key) => (p.draft = typed(p.draft ?? "", key)),
      del: () => (p.draft = p.draft?.slice(0, -1)),
      done: () => openPicker({ ...p, search: p.draft?.trim() || undefined }, p.kind),
      cancel: () => (p.draft = undefined),
    };
  }

  /** `null`: follow the Case colour setting again. */
  function useCase(p: Picker, color: Paint | null) {
    edits.case = color;
    void toAgent({ type: "set_case_color", game_id: p.id, color });
  }

  /** Picked images the agent is downloading, each until its game's art changes. */
  type ArtBusy = { id: string; kind: ArtKind; was?: string };
  let artBusy = $state<ArtBusy[]>([]);
  $effect(() => {
    const left = artBusy.filter((b) => games.find((g) => g.id === b.id)?.[b.kind] === b.was);
    if (left.length !== artBusy.length) artBusy = left;
  });
  /** The cover, or the print on the disc, can be placed. Not while a new one is on its way:
   *  placing the old one would be thrown away when it lands. */
  function canFit(id: string, disc: boolean): boolean {
    const game = games.find((g) => g.id === id);
    const kind = disc && (game?.disc || !game?.grid) ? "disc" : "grid"; // a disc without its own print shows the cover
    const coming = (k: ArtKind) => artBusy.some((b) => b.id === id && b.kind === k);
    // Covers are only placed under the case header; without it every cover fills.
    return !!game?.[kind] && (disc || ui.case_header) && !coming(kind) && !(disc && coming("disc"));
  }

  /** `id`: a choice's id; `null`: back to the generated cover. */
  function useArt(p: Picker, id: number | null) {
    if (p.kind === "case") return;
    const kind = p.kind;
    edits[kind] = id;
    // A placement was made for the cover being replaced.
    if (kind === "grid") delete edits.fit;
    if (kind === "disc" || (kind === "grid" && !games.find((g) => g.id === p.id)?.disc)) delete edits.discFit;
    void toAgent({ type: "set_art", game_id: p.id, kind, id });
    artBusy = artBusy.filter((b) => b.id !== p.id || b.kind !== kind);
    if (id === null) return;
    const busy: ArtBusy = { id: p.id, kind, was: games.find((g) => g.id === p.id)?.[kind] };
    artBusy = [...artBusy, busy];
    // ponytail: a failed download only shows in the agent log; the spinner just gives up.
    setTimeout(() => (artBusy = artBusy.filter((b) => b !== busy)), 30_000);
  }

  /** The case tab: up / down between the presets and the sliders, left / right along them. */
  function paintNav(p: Picker, paint: CasePaint, nav: Nav): boolean {
    if (nav === "up") {
      paint.row = Math.max(0, paint.row - 1);
      return true;
    }
    if (nav === "down") {
      paint.row = Math.min(SLIDERS.length, paint.row + 1);
      return true;
    }
    if ((nav !== "left" && nav !== "right") || paint.row === 0) return false;
    const { max, step } = SLIDERS[paint.row - 1];
    const at = paint.hsl[paint.row - 1] + (nav === "left" ? -step : step);
    // The hue goes round; the others stop at their ends.
    setSlider(paint, paint.row - 1, paint.row === 1 ? (at + 360) % 360 : Math.max(0, Math.min(max, at)));
    return true;
  }

  function pickerNav(p: Picker, nav: Nav) {
    if (p.draft !== undefined) return boardNav(artBoard(p), nav);
    if (p.paint && paintNav(p, p.paint, nav)) return;
    const kind = ART_KINDS.indexOf(p.kind);
    switch (nav) {
      case "left":
      case "right":
        p.focus = Math.max(0, Math.min(pickerCount - 1, pickerFocus + (nav === "left" ? -1 : 1)));
        if (p.paint) {
          p.paint.color = CASE_PRESETS[p.focus];
          p.paint.hsl = rgbHsl(hexRgb(caseHex(p.paint.color)));
        }
        return;
      case "left_shoulder":
      case "right_shoulder": {
        const n = ART_KINDS.length;
        openPicker(p, ART_KINDS[(kind + (nav === "left_shoulder" ? n - 1 : 1)) % n]);
        return;
      }
      case "accept": {
        if (p.paint) return useCase(p, p.paint.color);
        const choice = pickerChoices[pickerFocus];
        if (choice) useArt(p, choice.id);
        return;
      }
      case "west":
        if (p.kind === "case") useCase(p, null);
        else useArt(p, null);
        return;
      case "settings":
        if (p.kind === "grid" || p.kind === "disc") openFitEdit(p.id, p.kind === "disc");
        return;
      case "search":
        if (p.kind !== "case") p.draft = p.search ?? "";
        return;
      case "back":
      case "art":
        picker = undefined;
    }
  }

  // --- Cover editor (Y on the Cover or Disc tab): place the art in the case's window or on
  // the disc ---
  /** `fit`: where the input puts the art; `shown`: gliding after it, on the case or disc. */
  type FitEdit = { id: string; disc: boolean; fit: ArtFit; shown: ArtFit };
  let fitEdit = $state<FitEdit>();
  const FILL: ArtFit = { zoom: 100, x: 0, y: 0 };
  /** Move per D-pad / left-stick step (repeats while held), per mille; zoom per LB / RB,
   *  percent; full right stick doubles the zoom in this many seconds; glide time constant. */
  const MOVE_STEP = 20;
  const ZOOM_STEP = 8;
  const ZOOM_DOUBLE_S = 0.8;
  const GLIDE_S = 0.07;

  const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
  const clampFit = (f: ArtFit): ArtFit => ({
    zoom: clamp(f.zoom, 30, 400),
    x: clamp(f.x, -1000, 1000),
    y: clamp(f.y, -1000, 1000),
  });

  /** The case editor the cover editor was opened from: it comes back to it. */
  let fitFrom = $state<Picker>();

  function openFitEdit(id: string, disc: boolean) {
    const game = games.find((g) => g.id === id);
    if (!game || !canFit(id, disc)) return;
    fitFrom = picker;
    picker = undefined;
    const fit = (disc ? game.disc_fit : game.art_fit) ?? FILL;
    fitEdit = { id, disc, fit, shown: fit };
  }

  const discLook = (t: GameTile, fit?: ArtFit): DiscLook => ({
    hue: tileHue(t.id),
    fav: !!t.favorite,
    shell: shellHex(t, ui.case_color),
    discFit: fit,
  });

  /** Out of the cover editor, back to the case editor. */
  function closeFitEdit() {
    fitEdit = undefined;
    picker = fitFrom;
    fitFrom = undefined;
  }

  function fitNav(e: FitEdit, nav: Nav) {
    const f = e.fit;
    const move = (dx: number, dy: number, dz = 0) =>
      (e.fit = clampFit({ zoom: f.zoom + dz, x: f.x + dx, y: f.y + dy }));
    switch (nav) {
      case "left":
        return move(-MOVE_STEP, 0);
      case "right":
        return move(MOVE_STEP, 0);
      case "up":
        return move(0, -MOVE_STEP);
      case "down":
        return move(0, MOVE_STEP);
      case "left_shoulder":
        return move(0, 0, -ZOOM_STEP);
      case "right_shoulder":
        return move(0, 0, ZOOM_STEP);
      case "west":
        e.fit = FILL;
        return;
      case "accept": {
        const fit = { zoom: Math.round(f.zoom), x: Math.round(f.x), y: Math.round(f.y) };
        const fill = fit.zoom === 100 && fit.x === 0 && fit.y === 0;
        const to = fill ? null : fit;
        edits[e.disc ? "discFit" : "fit"] = to;
        void toAgent({ type: "set_art_fit", game_id: e.id, fit: to, disc: e.disc });
        closeFitEdit();
        return;
      }
      case "back":
        closeFitEdit();
    }
  }

  // While editing: the right stick zooms (up: in), and the case glides to the new placement.
  $effect(() => {
    const e = fitEdit;
    if (!e) return;
    let last = performance.now();
    let raf = requestAnimationFrame(function step(t) {
      const dt = Math.min(0.1, (t - last) / 1000);
      last = t;
      const ty = tilt[1];
      if (ty) e.fit = clampFit({ ...e.fit, zoom: e.fit.zoom * 2 ** ((-ty / 100) * (dt / ZOOM_DOUBLE_S)) });
      const [a, b] = [e.shown, e.fit];
      const k = 1 - Math.exp(-dt / GLIDE_S);
      const near = Math.abs(a.zoom - b.zoom) < 0.05 && Math.abs(a.x - b.x) < 0.5 && Math.abs(a.y - b.y) < 0.5;
      if (a.zoom !== b.zoom || a.x !== b.x || a.y !== b.y)
        e.shown = near ? { ...b } : { zoom: a.zoom + (b.zoom - a.zoom) * k, x: a.x + (b.x - a.x) * k, y: a.y + (b.y - a.y) * k };
      raf = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(raf);
  });

  /** The picker's focus, or Desktop's or Rows', came from the mouse. */
  let pointedAt = false;
  /** Pad and key presses so far: each ends the mouse's hover on the cases. */
  let presses = $state(0);

  /** What changed on screen: a press that changes nothing (L2 in Settings, Left at the
   *  first game) makes no sound. */
  let changed = false;
  const screen = new MutationObserver(() => (changed = true));
  $effect(() => {
    screen.observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
    return () => screen.disconnect();
  });

  /** Dimmed after `idle_dim` minutes without input; the 3D stage sleeps meanwhile. */
  let dimmed = $state(false);
  let idleTimer: ReturnType<typeof setTimeout> | undefined;
  /** Input came: undim and start the idle clock again. Returns whether it was dimmed. */
  function awake(): boolean {
    const was = dimmed;
    dimmed = false;
    clearTimeout(idleTimer);
    const minutes = settings.ui.idle_dim;
    if (minutes > 0) idleTimer = setTimeout(() => (dimmed = true), minutes * 60_000);
    return was;
  }
  $effect(() => {
    void settings.ui.idle_dim;
    untrack(awake);
    return () => clearTimeout(idleTimer);
  });

  function handleNav(nav: Nav) {
    // The press that wakes the screen does only that.
    if (awake()) return;
    const s = navSound(nav);
    screen.takeRecords();
    changed = false;
    runNav(nav);
    // A (accept) always answers: what it does may only show once the agent replies.
    if (s) void tick().then(() => (s === "accept" || changed || screen.takeRecords().length > 0) && sound(s));
  }

  function runNav(nav: Nav) {
    cursorHidden = true;
    pointedAt = false;
    presses++;
    if (overlay) {
      overlayNav(nav);
      return;
    }
    if (entry) {
      boardNav(entryBoard, nav);
      return;
    }
    if (setup) {
      setupPanel?.nav(nav);
      return;
    }
    if (stores) {
      storesNav(stores, nav);
      return;
    }
    if (menu) {
      menuPanel?.nav(nav);
      return;
    }
    if (picker) {
      // Down from the art to the icons under it; up or B back.
      if (picker.draft === undefined) {
        if (pickerZone === "tools") {
          if (rowNav(pickerTools, pickerToolAt, nav, (i) => (pickerToolAt = i))) return;
          if (nav === "up" || nav === "back") pickerZone = "strip";
          if (nav === "up" || nav === "down" || nav === "back") return;
        } else if (nav === "down" && !(picker.paint && picker.paint.row < SLIDERS.length)) {
          pickerZone = "tools";
          return;
        }
      }
      pickerNav(picker, nav);
      return;
    }
    if (fitEdit) {
      fitNav(fitEdit, nav);
      return;
    }
    if (playing) {
      // The game runs (Library from the Guide menu): back to it.
      if (launched && (nav === "back" || nav === "accept")) resume();
      else if (!launched && nav === "back") cancelPlay();
      return;
    }
    if (discOut) {
      carousel?.hurry();
      return;
    }
    if (shots) {
      shotsNav(shots, nav);
      return;
    }
    if (trophyAt !== undefined) {
      trophiesNav(nav);
      return;
    }
    if (selected) {
      if (!rowNav(detailTools, detailAt, nav, (i) => (detailAt = i))) detailsNav(nav);
      return;
    }
    if (listSearch) {
      if (nav === "back") closeSearch(false);
      else if (nav === "down") {
        leaveSearch();
        zone = "list";
        listKey = "search";
        listNav("down");
      }
      return;
    }
    if (typing) {
      boardNav(searchBoard, nav);
      return;
    }
    if (zone === "list" && !desk) zone = "games";
    // Where up leaves the cases for the bar, and down for the game's icons.
    const { cols } = flat;
    const atTop = lined ? spot.line === 0 : desk ? focused < cols : layout !== "wall" || focused % WALL_ROWS === 0;
    const atBottom = lined
      ? spot.line === lines.length - 1
      : desk
      ? Math.floor(focused / cols) === Math.floor((tiles.length - 1) / cols)
      : layout !== "wall" || focused % WALL_ROWS === WALL_ROWS - 1 || focused === tiles.length - 1;
    if (zone === "list") {
      if (listNav(nav)) return;
    } else if (zone !== "games") {
      const bar = zone === "bar";
      if (rowNav(bar ? barTools : gameTools, bar ? barAt : toolAt, nav, (i) => (bar ? (barAt = i) : (toolAt = i)))) return;
      if (nav === "back" || nav === (bar ? "down" : "up")) zone = "games";
      if (nav === "back" || nav === "up" || nav === "down") return;
    } else if (desk && nav === "left" && focused % cols === 0) {
      listKey = focusedTile ? `all:${focusedTile.id}` : "search";
      zone = "list";
      return;
    } else if (nav === "up" && atTop) {
      zone = "bar";
      return;
    } else if (nav === "down" && gameTools.length > 0 && atBottom) {
      zone = "tools";
      return;
    }
    libraryAction(nav);
  }

  function pressBanner(button: number) {
    if (performance.now() - bannerTurned < TURNED_MS) return;
    const tile = focusedTile;
    selected = tile?.id;
    if (button === 0) tryLaunch(tile);
  }

  /** What the library does for a pad button or key (and its icons). */
  function libraryAction(nav: Nav) {
    const tile = tiles[focused];
    switch (nav) {
      case "accept":
        if (onBanner) pressBanner(bannerButton);
        else selected = tile?.id;
        return;
      case "menu":
        if (!tile) return;
        // It leaves the Favourites row: stay there, on its neighbour.
        if (tile.favorite && lines[spot.line]?.id === "favorites" && lines[spot.line].tiles.length > 1) focusNeighbour();
        void setFavorite(tile.id, !tile.favorite);
        return;
      case "view":
        toggleHidden(tile);
        return;
      case "right_shoulder":
        toggleShowHidden();
        return;
      case "left_shoulder":
        nextView();
        return;
      case "layout":
        nextLayout();
        return;
      case "installed":
        toggleUninstalled();
        return;
      case "art":
        if (tile) openPicker({ ...tile, search: tile.art_search }, "grid");
        return;
      case "settings":
        menu = true;
        return;
      case "search":
        openSearch();
        return;
      case "west":
        if (!hasPadChoice(tile)) return;
        notify(tile.direct_pad ? tr("Controller as Xbox") : tr("Controller direct"));
        void setDirectPad(tile.id, !tile.direct_pad);
        return;
      case "back":
        if (query) query = "";
        else void hideWindow();
        return;
      default:
        if (wallStill && (nav === "left" || nav === "right")) shiftWall(nav === "left" ? -1 : 1);
        else if (layout === "rows") rowsNav(nav);
        else if (layout === "desktop") focusIndex(moveFocus(focused, nav, tiles.length, flat.cols));
        else focusIndex(moveInLayout(focused, nav, tiles.length, layout));
    }
  }

  /** Keys: the ones set in Settings (moves and one per pad button), plus the arrows,
   *  Enter, Escape, Backspace and PageUp/Down whatever is set. */
  const KEY_NAV = $derived<Record<string, Nav>>({
    ArrowUp: "up",
    ArrowDown: "down",
    ArrowLeft: "left",
    ArrowRight: "right",
    Enter: "accept",
    Escape: "back",
    Backspace: "back",
    PageUp: "left_shoulder",
    PageDown: "right_shoulder",
    ...Object.fromEntries(
      Object.entries(settings.ui.keys).map(([a, k]) => [k, a in BUTTON_NAV ? BUTTON_NAV[a as Button] : (a as Nav)]),
    ),
  });

  const REPEATABLE = new Set(["up", "down", "left", "right"]);

  function onKeydown(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    // Settings is waiting for a new key.
    if (menu && menuPanel?.capturing()) {
      event.preventDefault();
      if (!event.repeat) menuPanel.capture(event.key);
      return;
    }
    const board = overlay
      ? undefined
      : entry
        ? entryBoard
        : typing
        ? searchBoard
        : picker?.draft !== undefined
          ? artBoard(picker)
          : undefined;
    if (board) {
      const run = /^[\p{L}\p{N} ]$/u.test(event.key)
        ? () => board.type(event.key)
        : event.key === "Backspace"
          ? board.del
          : event.key === "Enter"
            ? board.done
            : undefined;
      if (run) {
        event.preventDefault();
        run();
        return;
      }
    }
    if (event.key === "g" && !isTauri()) {
      mockOverlay();
      return;
    }
    if (event.key === "F5") {
      event.preventDefault();
      if (!event.repeat) void rescan();
      return;
    }
    const nav = KEY_NAV[event.key.length === 1 ? event.key.toLowerCase() : event.key];
    if (!nav) return;
    event.preventDefault();
    keys = true;
    // Held keys repeat only for moving around, never for actions (double launches).
    if (event.repeat && !REPEATABLE.has(nav)) return;
    handleNav(nav);
  }

  /** A click on the focused case opens its details (there: plays it); on another case it
   *  focuses that one (Desktop: opens it too, as the mouse is at home there). */
  function onTileClick(index: number, line?: string) {
    if (discOut && !playing) return carousel?.hurry();
    zone = "games";
    const tile = tiles[index];
    if (desk && !selected && !playing) {
      if (!browsing()) return;
      if (listSearch) leaveSearch();
      focusedId = selected = tile?.id;
    } else if (index !== focused || (line && line !== lines[spot.line]?.id)) {
      if (selected) return;
      if (line) lineId = line;
      focusIndex(index);
    } else if (selected === tile?.id) tryLaunch(tile);
    else selected = tile?.id;
  }

  // The clock shows minutes: wake once a minute, on the minute.
  $effect(() => {
    let timer = 0;
    const tick = () => {
      const t = new Date();
      now = t;
      timer = setTimeout(tick, 60_000 - (t.getTime() % 60_000));
    };
    tick();
    return () => clearTimeout(timer);
  });

  // Coming back to the launcher (after a game) ends the launch latch and hides the cursor.
  $effect(() => {
    const onVisible = () => {
      if (document.visibilityState !== "visible") return;
      launchingUntil = 0;
      cursorHidden = true;
      tilt = [0, 0];
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => document.removeEventListener("visibilitychange", onVisible);
  });

  // sofa stays shown behind a running game, so it never becomes "visible" again. While the
  // game has the focus the stage sleeps (nothing drawn behind the game). The disc stays out
  // until the agent says the session is over (an empty overlay, see onOverlay): focus alone
  // can come before the Guide menu's message.
  $effect(() => {
    const onBlur = () => {
      if (!midGame && (!playing || !launched)) return;
      gameUp = true;
      clearTimeout(startTimer);
      // The game has the front; a moment later the menu is out of sight. Behind the game (and
      // when it closes) its disc shows, not the menu.
      if (resuming) setTimeout(() => resuming && (overlay = undefined), 300);
    };
    const onFocus = () => (gameUp = false);
    window.addEventListener("blur", onBlur);
    window.addEventListener("focus", onFocus);
    return () => {
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("focus", onFocus);
    };
  });

  $effect(() =>
    onNav((nav) => {
      keys = false;
      handleNav(nav);
    }),
  );
  $effect(() => onTilt((x, y) => (tilt = [x, y])));

  $effect(() =>
    onLibrary((list) => {
      games = list;
      if (!loaded || !tiles.some((t) => t.id === focusedId)) home();
      // A game whose details are open left the view (unfavourited, hidden, gone).
      if (selected && !tiles.some((t) => t.id === selected)) selected = undefined;
      loaded = true;
    }),
  );

  $effect(() => onWindowed((on) => (windowed = on)));
  $effect(() => void setWindowed(desk && settings.ui.desktop_window));
  $effect(() => {
    if (!windowed || !isTauri()) return;
    const win = getCurrentWindow();
    const check = () => void win.isMaximized().then((m) => (maximized = m));
    check();
    const stop = win.onResized(check);
    return () => void stop.then((f) => f());
  });

  $effect(() => setDemo(settings.ui.showcase_mode ? "showcase" : settings.ui.developer_mode ? "demo" : false));

  $effect(() =>
    onOverlay((o) => {
      // A new overlay (Guide) and the sleep warning start at the top; an update keeps the focus.
      const asked = sleepSoon;
      resuming = false;
      const fresh = !overlay;
      overlay = o.game ? o : undefined;
      if (fresh || asked !== sleepSoon) overlayFocus = 0;
      midGame = !!o.game;
      if (!o.game) gameUp = false;
      if (o.game) void overlayPainted();
      // No game (also sent when a session ends): a disc still out goes back in.
      if (o.disc && !playing) {
        // This shell was started again mid-game: take the disc out as it was.
        playing = selected = focusedId = o.disc;
        restored = true;
        launched = true;
        // Already over: let the window and library come up, then put it back.
        if (!o.game) void putBack();
      } else if (!o.game && playing && launched) endPlay();
    }),
  );

  $effect(() =>
    onArt((art) => {
      // Kept for the tabs while the editor is open; one asked before it opened is dropped.
      const key = artKey(art.game_id, art.kind, art.search);
      if (!picker || art.game_id !== picker.id || !artFound.has(key)) return;
      artFound.set(key, art);
      if (art.kind === picker.kind && art.search === picker.search) picker.art = art;
    }),
  );

  $effect(() => onScanning((active) => (scanning = active)));
  $effect(() => onLaunchers((found) => (launchers = found)));
  $effect(() =>
    onPad((s, missing, connected) => {
      padStyle = s;
      vigemMissing = missing;
      padConnected = connected;
      // A controller plugged in shows its buttons; the last one gone shows keys.
      keys = !connected;
    }),
  );
  $effect(() =>
    onSettings((s) => {
      setDutch(s.dutch);
      // The start view and layout apply once, when the first settings arrive.
      if (!settingsSeen) {
        settingsSeen = true;
        view = s.ui.default_view;
        layout = s.ui.default_layout;
        if (loaded) home();
      }
      // The layout in use was switched off.
      if (!layoutsOn(s.ui).includes(layout)) layout = s.ui.default_layout;
      settings = s;
    }),
  );
</script>

<svelte:window
  bind:innerWidth={width}
  bind:innerHeight={height}
  onkeydown={onKeydown}
  onmousemove={onMouseMove}
  onclick={onClick}
  oncontextmenu={onContextMenu}
  onmouseup={onMouseUp}
  onmousedown={(e) => {
    // A click anywhere else is done typing: the pad would get the letter board next.
    if (listSearch && !(e.target as Element).closest(".search")) leaveSearch();
  }}
  onpaste={onPaste}
/>

{#snippet key(b: Button)}
  {@const g = glyph(style, b, settings.ui.keys)}
  {#if g.url}<kbd class="glyph" data-b={b}><img src={g.url} alt={g.label} /></kbd>{:else}<kbd data-b={b}>{g.label}</kbd>{/if}
{/snippet}

<!-- One icon button (see Tool). `on`: the D-pad is on it; `hover`: the mouse moved onto it.
     Selected, it shows the pad button or key that does the same on its corner. -->
{#snippet icon(t: Tool, on = false, hover?: () => void)}
  <button
    class={["icon", { on }]}
    tabindex="-1"
    aria-label={t.label}
    onmousedown={(e) => e.preventDefault()}
    onmousemove={(e) => hover && pointerMoved(e) && hover()}
    onclick={() => {
      showCursor();
      if (listSearch) leaveSearch();
      t.run();
    }}
  >
    <t.icon fill={t.fill ? "currentColor" : "none"} aria-hidden="true" />
    {#if t.notice}<span class="notice-dot" aria-label={tr("New")}></span>{/if}
    {#if settings.ui.shortcut_badges && t.b}
      {#if style === "keyboard"}
        {@const k = t.hotkey ?? settings.ui.keys[t.b]}
        {@const KeyIcon = KEY_ICON[k]}
        <span class="badge">{#if KeyIcon}<KeyIcon aria-hidden="true" />{:else}{keyLabel(k)}{/if}</span>
      {:else}
        {@const g = glyph(style, t.b)}
        {#if g.url}<img class="badge pad" src={g.url} alt="" />{:else}<span class="badge">{g.label}</span>{/if}
      {/if}
    {/if}
  </button>
{/snippet}

<!-- An editing action (letter board, cover editor): an icon with the keyboard and
     mouse, the pad's button and the label with a pad. -->
{#snippet act(b: Button, label: string, Icon: LucideIcon, hotkey?: string)}
  {#if keys}
    {@render icon({ b, label, icon: Icon, hotkey, run: () => handleNav(BUTTON_NAV[b]) })}
  {:else}
    <span>{@render key(b)} {label}</span>
  {/if}
{/snippet}

<!-- A menu's rows (Guide menu, Launchers). -->
{#snippet menuRows(items: OverlayItem[], at: number, focus: (i: number) => void)}
  {#each items as item, i (item.label)}
    {#if item.group}<p class="menu-group">{item.group}</p>{/if}
    <button
      class={["menu-row", { focused: i === at }]}
      tabindex="-1"
      onmousemove={(e) => pointerMoved(e) && focus(i)}
      onclick={() => {
        focus(i);
        item.run();
      }}
      ><span>{item.label}</span>{#if item.value}<span class="guide-value">{item.value}</span>{/if}</button
    >
  {/each}
{/snippet}

<!-- The pad's letter board: `text` typed so far, `note` beside it. -->
{#snippet letterBoard(board: Board, text: string, note: string)}
  <p class="field">
    <span>{text}<span class="caret"></span></span>
    <span class="dim">{note}</span>
  </p>
  <!-- With a keyboard only the field: it types. -->
  {#if !keys}<div class="keys">
    {#each KEYS as k, i (k)}
      {@const drawn = KEY_ICONS[k]}
      <button
        class={["key", { focused: i === keyFocus }]}
        tabindex="-1"
        aria-label={drawn && tr(drawn.label)}
        onmousemove={(e) => pointerMoved(e) && (keyFocus = i)}
        onclick={() => {
          keyFocus = i;
          boardNav(board, "accept");
        }}>{#if drawn}<drawn.icon size="1.2em" />{:else}{k}{/if}</button
      >
    {/each}
  </div>{/if}
  <p class="hints">
    {#if keys}<span class="dim">{tr("Type on the keyboard")}</span>{:else}<span>{@render key("south")} {tr("Type")}</span>{/if}
    {@render act("west", tr("Delete"), DeleteIcon, "Backspace")}
    {@render act("start", tr("Done"), CheckIcon, "Enter")}
    {@render act("east", tr("Cancel"), XIcon)}
  </p>
{/snippet}


<!-- In a window: a thin title bar over the top edge, dragged anywhere, double-click maximises. -->
{#if windowed && !overlay}
  <div
    class="titlebar"
    class:closing={winAt === 2}
    role="presentation"
    onmouseleave={() => (winAt = -1)}
    onmousedown={(e) => {
      if (e.button !== 0 || e.target !== e.currentTarget) return;
      const win = getCurrentWindow();
      void (e.detail === 2 ? win.toggleMaximize() : win.startDragging());
    }}
  >
    <Drop at={winAt} motion={motion.fades} />
    <button class:on={winAt === 0} aria-label={tr("Minimise")} onmouseenter={() => (winAt = 0)} onclick={() => void getCurrentWindow().minimize()}><MinusIcon /></button>
    <button
      class:on={winAt === 1}
      aria-label={maximized ? tr("Restore") : tr("Maximise")}
      onmouseenter={() => (winAt = 1)}
      onclick={() => void getCurrentWindow().toggleMaximize()}
    >
      {#if maximized}<CopyIcon />{:else}<SquareIcon />{/if}
    </button>
    <button class:on={winAt === 2} aria-label={tr("Close")} onmouseenter={() => (winAt = 2)} onclick={() => void hideWindow()}><XIcon /></button>
  </div>
{/if}

<main
  class:still={!motion.fades}
  class:nocursor={cursorHidden}
  class:overlaid={!!overlay}
  style:--list="{flat.list}vh"
>
  <!-- Kept under the Guide menu (hidden), so a disc that is out stays out. -->
  {#if !(loaded && tiles.length === 0)}
  <Carousel
    bind:this={carousel}
    {tiles}
    {focused}
    {presses}
    tilt={fitEdit ? [0, 0] : tilt}
    editFit={fitEdit && !fitEdit.disc ? { id: fitEdit.id, fit: fitEdit.shown } : undefined}
    header={ui.case_header}
    {layout}
    {brokenArt}
    onbroken={(path) => (brokenArt = { ...brokenArt, [path]: true })}
    onpick={onTileClick}
    {lap}
    anchor={wallStill ? wallCol * WALL_ROWS : undefined}
    {flat}
    top={deskTop}
    rows={lined ? { lines, at: spot, top: rowsTop, starts, grid: rowsFit } : undefined}
    onhover={(i, line) => {
      // Under the banner the rows would come up from under the mouse: a click does that.
      if (!browsing() || onBanner) return;
      pointedAt = desk || lined;
      if (line) lineId = line;
      // A case at the far edge would turn the whole wall to it (a jump).
      if (wallStill && Math.abs(Math.floor(i / WALL_ROWS) - wallCol) > WALL_SEEN) return;
      zone = "games";
      focusIndex(i);
    }}
    ondisc={(out) => (discOut = out)}
    onnext={() => {
      if (!browsing() || !onBanner) return;
      bannerTurned = performance.now();
      focusSpot({ line: 0, col: (spot.col + 1) % lines[0].tiles.length });
    }}
    ondrag={(dir) => {
      if (!browsing()) return;
      if (desk) return scrollDesk(dir);
      if (lined) return scrollRow(dir);
      keys = true;
      zone = "games";
      handleNav(dir > 0 ? "right" : "left");
      showCursor();
    }}
    blur={settings.ui.background_blur}
    backlight={ui.backlight}
    reflections={ui.reflections}
    shots={settings.ui.detail_screenshots}
    logoSize={ui.logo_size}
    caseColor={ui.case_color}
    {motion}
    trailerSound={settings.ui.trailer_sound}
    {selected}
    {playing}
    {restored}
    asleep={gameUp || dimmed}
    hidden={!!overlay || menu || !!stores || !!shots || trophyAt !== undefined}
  >
    {#snippet actions(_: GameTile)}
      <div class="row down">
        <Drop at={clampi(detailAt, detailTools.length)} motion={motion.fades} />
        {#each detailTools as t, i (t.label)}{@render icon(t, i === clampi(detailAt, detailTools.length), () => (detailAt = i))}{/each}
      </div>
    {/snippet}
    {#snippet banner(_: GameTile)}
      <div class="buttons">
        <Drop at={zone === "games" ? bannerButton : -1} motion={motion.fades} />
        {#each [{ label: tr("Play"), Icon: PlayIcon }, { label: tr("More info"), Icon: InfoIcon }] as { label, Icon }, i (label)}
          <button
            class={{ on: zone === "games" && bannerButton === i }}
            tabindex="-1"
            onmousedown={(e) => e.preventDefault()}
            onmousemove={(e) => {
              if (!pointerMoved(e)) return;
              zone = "games";
              bannerButton = i;
            }}
            onclick={() => {
              showCursor();
              if (browsing()) pressBanner(i);
            }}
          >
            <Icon fill={i ? "none" : "currentColor"} aria-hidden="true" />{label}
          </button>
        {/each}
      </div>
    {/snippet}
    {#snippet tools(_: GameTile)}
      {#if !panel && !fitEdit && (!typing || listSearch)}
        <div class={["row", { down: layout === "shelf" || layout === "spotlight" }]} inert={discOut}>
          <Drop at={zone === "tools" ? clampi(toolAt, gameTools.length) : -1} motion={motion.fades} />
          {#each gameTools as t, i (t.label)}{@render icon(t, zone === "tools" && i === clampi(toolAt, gameTools.length), () => {
              zone = "tools";
              toolAt = i;
            })}{/each}
        </div>
      {/if}
    {/snippet}
  </Carousel>
  {/if}
  <!-- Mid-game the overlay floats over the game itself (the window is transparent). -->
  {#if !overlay}
  <header>
    <h1 aria-label="sofa">
      {#if settings.ui.wordmark !== "text"}
        <svg class="glyph" viewBox="0 0 64 64" aria-hidden="true">
          <rect x="19.5" y="18" width="25" height="7.5" rx="3.75" />
          <path d="M14 28v5.5q0 14.5 18 14.5t18-14.5V28" />
        </svg>
      {/if}
      {#if settings.ui.wordmark !== "icon"}<span>sofa</span>{/if}
    </h1>
    <span class="count">
      {#if query && !typing}
        <span class="query">“{query}”</span> · {tr("{n} of {total}", { n: tiles.length, total: visibleCount })}
      {:else if loaded && settings.ui.game_count}
        <!-- Showing the hidden games too: the counts take them in. -->
        {@const total = showHidden ? shown.length : visibleCount}
        {@const installed = showHidden ? shown.filter((g) => g.installed).length : installedCount}
        {trCount(total, "{n} game", "{n} games")}
        {#if installed !== total}<span class="dim">· {tr("{n} installed", { n: installed })}</span>{/if}
        {#if hiddenCount > 0}<span class="dim">· {tr("{n} hidden", { n: hiddenCount })}</span>{/if}
      {/if}
    </span>
    {#if !fitEdit && !selected && !discOut && !panel && (!typing || listSearch)}
      <nav class="row bar down">
        <Drop at={zone === "bar" ? clampi(barAt, barTools.length) : -1} motion={motion.fades} />
        {#each barTools as t, i (t.label)}{@render icon(t, zone === "bar" && i === clampi(barAt, barTools.length), () => {
            zone = "bar";
            barAt = i;
          })}{/each}
      </nav>
    {/if}
    {#if artBusy.length}
      <span class="busy"><span class="spinner"></span>{tr("Getting {what}…", { what: tr(artBusy.length > 1 ? "Art" : ART_LABEL[artBusy[0].kind]).toLowerCase() })}</span>
    {/if}
    {#if settings.ui.clock !== "off"}<span class="clock">{time}</span>{/if}
  </header>

  {#if desk}
    <GameList
      {entries}
      at={listAt}
      active={zone === "list"}
      {query}
      typing={listSearch}
      {brokenArt}
      gone={panel || !!selected || !!playing || discOut || !!fitEdit || !!entry}
      follow={() => !pointedAt}
      onbroken={(path) => (brokenArt = { ...brokenArt, [path]: true })}
      onpick={pickEntry}
      onsearch={() => {
        showCursor();
        if (!typing) openSearch();
      }}
      onclear={() => {
        showCursor();
        query = "";
      }}
    />
  {/if}
  {#if loaded && tiles.length === 0}
    <p class={["empty", { desk }]}>
      {#if scanning}
        <span class="busy"><span class="spinner"></span>{tr("Scanning…")}</span>
      {:else if query}
        {tr("No games match “{query}”", { query })}
      {:else if showHidden}
        {tr("No games — press {key} to go back", { key: glyph(style, "rb", settings.ui.keys).label })}
      {:else if view === "favorites"}
        {tr("No favourites — press {star} on a game, or {view} for all games", { star: glyph(style, "start", settings.ui.keys).label, view: glyph(style, "lb", settings.ui.keys).label })}
      {:else}
        {tr("No games found — install Steam/Epic/GOG games, then rescan in Settings")}
      {/if}
    </p>
  {/if}
  {#if typing && !listSearch}
    <div class="panel search">
      {@render letterBoard(searchBoard, query, trCount(tiles.length, "{n} game", "{n} games"))}
    </div>
  {:else if fitEdit}
    {@const game = fitEdit.disc && games.find((g) => g.id === fitEdit?.id)}
    {#if game}
      <div class="disc-edit"><Disc look={discLook(game, fitEdit.shown)} art={artUrl(game.disc ?? game.grid)} size={1024} /></div>
    {/if}
    <footer>
      <p class="hints">
        <span class="dim">{fitEdit.disc ? tr("Adjust disc") : tr("Adjust cover")}</span>
        {#if keys}
          <span><kbd>{["up", "left", "down", "right"].map((a) => keyLabel(settings.ui.keys[a as KeyAction])).join("")}</kbd> {tr("Move")}</span>
          {@render act("lb", tr("Zoom out"), ZoomOutIcon)}
          {@render act("rb", tr("Zoom in"), ZoomInIcon)}
        {:else}
          <span>{@render key("ls")} {tr("Move")}</span>
          <span>{@render key("rs")}{@render key("lb")}{@render key("rb")} {tr("Zoom")}</span>
        {/if}
        {@render act("west", tr("Fill"), ExpandIcon)}
        {@render act("south", tr("Done"), CheckIcon)}
        {@render act("east", tr("Cancel"), XIcon)}
      </p>
    </footer>
  {/if}
  {#if notice && !panel && !selected}
    {#key notice.n}
      <!-- Drops in from above, sinks away below. -->
      <p
        class={["notice", { wall: layout === "wall" || desk || lined }]}
        aria-live="polite"
        in:fly={{ y: "-1.5vh", duration: motion.fades ? 300 : 0 }}
        out:fly={{ y: "1.5vh", duration: motion.fades ? 300 : 0 }}
      >
        {notice.text}
      </p>
    {/key}
  {/if}
  <!-- The case editor shows all its buttons itself. -->
  {#if !keys && settings.ui.hints !== "hidden" && !typing && !fitEdit && !picker && !(onBanner && !selected && !playing)}
    <p class={["legend", settings.ui.hints, { beside: (desk || lined) && !selected && !playing }]}><span>{@render key("south")} {tr("Select")}</span><span>{@render key("east")} {tr("Back")}</span></p>
  {/if}
  {/if}
  {#if overlay}
    <!-- The Guide menu, over the game: the same menu look as Settings. -->
    <div class={["menu guide", { solid: overlay.minimized }]}>
      <nav class="menu-rail">
        <h2 class="menu-title">{tr("Now playing")}</h2>
        <p class="menu-subject">{overlay.game}</p>
      </nav>
      <section class="menu-page">
        <div class="guide-rows">
          {@render menuRows(overlayItems, overlayFocus, (i) => (overlayFocus = i))}
        </div>
        <p class="hints menu-hints">{@render icon(tool("east", sleepSoon ? tr("Stay awake") : tr("Resume"), PlayIcon, () => handleNav("back")))}</p>
      </section>
    </div>
  {:else if stores}
    <div class="overlay">
      <div class="menu">
        <nav class="menu-rail">
          <h2 class="menu-title">{tr("Launchers")}</h2>
        </nav>
        <section class="menu-page">
          <div class="guide-rows">
            {@render menuRows(storeItems, clampi(stores.at, storeItems.length), (i) => (stores = { at: i }))}
          </div>
          <p class="hints menu-hints">{@render icon(tool("east", tr("Back"), ArrowLeftIcon, () => handleNav("back")))}</p>
        </section>
      </div>
    </div>
  {:else if menu}
    <div class="overlay">
      <div class="menu">
        <SettingsMenu
          bind:this={menuPanel}
          {settings}
          {scanning}
          {key}
          {icon}
          {keys}
          onclose={() => (menu = false)}
          onenter={(note, done) => (entry = { text: "", note, done })}
        />
      </div>
    </div>
  {:else if shots}
    <div class="shots" transition:fade={{ duration: motion.fades ? 250 : 0 }}>
      <!-- The small copy fills the frame at once; the full-size one fades in over it. -->
      <div class="frame" in:scale|global={{ start: 0.96, duration: motion.fades ? 320 : 0, easing: cubicOut }}>
        <!-- Each screenshot crossfades into the next. -->
        {#key shots.at}
          <div class="slide" transition:fade|global={{ duration: motion.fades ? 280 : 0 }}>
            <img class="small" src={small(shots.list[shots.at])} alt="" />
            <img
              class="full"
              src={shots.list[shots.at]}
              alt={tr("Screenshot {n} of {total}", { n: shots.at + 1, total: shots.list.length })}
              decoding="async"
              style:transition={motion.fades ? null : "none"}
              onload={(e) => e.currentTarget.classList.add("loaded")}
              {@attach (el) => void (el.complete && el.classList.add("loaded"))}
            />
          </div>
        {/key}
      </div>
      <p class="hints">
        <span class="dim">{shots.at + 1} / {shots.list.length}</span>
        {@render icon(tool("lb", tr("Previous"), ChevronLeftIcon, () => handleNav("left")))}
        {@render icon(tool("rb", tr("Next"), ChevronRightIcon, () => handleNav("right")))}
        {@render icon(tool("east", tr("Back"), ArrowLeftIcon, () => handleNav("back")))}
      </p>
    </div>
  {:else if trophyAt !== undefined}
    <div class="menu trophies">
      <nav class="menu-rail">
        <h2 class="menu-title">{tr("Achievements")}</h2>
        <p class="menu-subject">{focusedTile?.title}</p>
        <p class="trophy-count">{tr("{n} / {total} earned", { n: trophyCount, total: trophyList.length })}</p>
      </nav>
      <section class="menu-page">
        <ol class="trophy-rows">
          {#each trophyList as a, i (i)}
            <li
              class={["menu-row", { focused: i === trophyAt, locked: a.unlocked === null }]}
              onmouseenter={() => {
                trophyMouse = true;
                trophyAt = i;
              }}
              {@attach (el) => {
                if (i === trophyAt && !trophyMouse) el.scrollIntoView({ block: "nearest", behavior: motion.fades ? "smooth" : "instant" });
              }}
            >
              {#if a.icon}<img src={a.icon} alt="" loading="lazy" />{:else}<span class="no-icon"><TrophyIcon /></span>{/if}
              <div>
                <strong>{a.hidden && a.unlocked === null ? tr("Hidden achievement") : a.name}</strong>
                {#if a.description}<span>{a.description}</span>{/if}
              </div>
              <span class="when">{a.unlocked === null ? "" : earnedOn(a.unlocked)}</span>
            </li>
          {/each}
        </ol>
        <p class="menu-hints">
          {@render icon(tool("east", tr("Back"), ArrowLeftIcon, () => handleNav("back")))}
        </p>
      </section>
    </div>
  {:else if picker}
    <div class="overlay">
      <div class="menu picker">
        <nav class="menu-rail">
          <h2 class="menu-title">{tr("Case editor")}</h2>
          <p class="menu-subject">{picker.title}</p>
          {#each ART_KINDS as kind (kind)}
            <button
              class={["menu-tab", { on: kind === picker.kind, edited: edits[kind] !== undefined || (kind === "grid" && edits.fit !== undefined) || (kind === "disc" && edits.discFit !== undefined) }]}
              tabindex="-1"
              onclick={() => picker && kind !== picker.kind && openPicker(picker, kind)}>{tr(ART_LABEL[kind])}</button
            >
          {/each}
          {#if !keys}<p class="menu-turn">{@render key("lb")}{@render key("rb")}</p>{/if}
        </nav>
        {#key picker.kind}
        <section class="menu-page menu-in">
        {#if picker.draft !== undefined}
          <div class="board">
            {@render letterBoard(artBoard(picker), picker.draft, tr("Search SteamGridDB · nothing typed: automatic"))}
          </div>
        {:else if picker.paint}
          {@const paint = picker.paint}
          <div class="painter">
            <span class="case-preview" style:background={caseHex(paint.color)}></span>
            <div class="paint">
              <div class="presets">
                {#each CASE_PRESETS as color, i (i)}
                  <button
                    class={["preset", { focused: paint.row === 0 && i === pickerFocus, picked: edits.case != null && caseHex(edits.case) === caseHex(color) }]}
                    tabindex="-1"
                    aria-label={tr("Colour {n}", { n: i + 1 })}
                    style:background={caseHex(color)}
                    onmousemove={(e) => {
                      if (!pointerMoved(e) || !picker) return;
                      picker.focus = i;
                      paint.row = 0;
                    }}
                    onclick={() => picker && useCase(picker, color)}
                  ></button>
                {/each}
              </div>
              {#each SLIDERS as slider, i (slider.label)}
                <label class={["slider", { focused: paint.row === i + 1 }]}>
                  <span>{tr(slider.label)}</span>
                  <input
                    type="range"
                    min="0"
                    max={slider.max}
                    value={paint.hsl[i]}
                    tabindex="-1"
                    style:background={sliderTrack(paint.hsl, i)}
                    onpointerdown={() => (paint.row = i + 1)}
                    oninput={(e) => setSlider(paint, i, +e.currentTarget.value)}
                  />
                </label>
              {/each}
            </div>
          </div>
        {:else if pickerChoices.length > 0}
          {@const game = games.find((g) => g.id === picker?.id)}
          <div class={["strip", picker.kind]}>
            {#each pickerChoices as choice, i (choice.id)}
              <button
                class={["thumb", { focused: i === pickerFocus, picked: picker.kind !== "case" && edits[picker.kind] === choice.id }]}
                tabindex="-1"
                aria-label="{tr(ART_LABEL[picker.kind])} {i + 1}"
                onclick={() => picker && useArt(picker, choice.id)}
                onmousemove={(e) => {
                  if (!pointerMoved(e) || !picker) return;
                  pointedAt = true;
                  picker.focus = i;
                }}
                {@attach (el) => {
                  // Pointed at with the mouse it is in view already; scrolling would
                  // pull the strip away under the cursor.
                  if (i === pickerFocus && !pointedAt) {
                    el.scrollIntoView({ block: "nearest", inline: "center", behavior: motion.fades ? "smooth" : "instant" });
                  }
                }}
              >
                {#if picker.kind === "disc" && game}
                  <Disc
                    look={discLook(game)}
                    art={artUrl(choice.thumb)}
                    size={512}
                    onbroken={() => (brokenThumbs = { ...brokenThumbs, [choice.thumb]: true })}
                  />
                {:else}
                  <img
                    src={artUrl(choice.thumb)}
                    alt=""
                    decoding="async"
                    onerror={() => (brokenThumbs = { ...brokenThumbs, [choice.thumb]: true })}
                  />
                {/if}
              </button>
            {/each}
          </div>
        {:else}
          <p class="status">
            {#if !picker.art}
              <span class="busy"><span class="spinner"></span>{tr("Looking up art…")}</span>
            {:else if picker.art.problem}
              {picker.art.problem}
            {:else if picker.search && !picker.art.game}
              {tr("SteamGridDB has no game called “{name}”", { name: picker.search })}
            {:else}
              {tr("SteamGridDB has no {what} for this game", { what: tr(ART_LABEL[picker.kind]).toLowerCase() })}
            {/if}
          </p>
        {/if}
        <!-- Where the art comes from on the left, the editor's buttons on the right. -->
        <div class="picker-foot">
          <p class="source">
            {#if picker.draft !== undefined}
              {tr("Search SteamGridDB under another name")}
            {:else if edits[picker.kind] === null}
              {tr(RESET_LABEL[picker.kind])}
            {:else if picker.kind !== "case" && picker.art?.game}
              SteamGridDB: {picker.art.game}
            {/if}
          </p>
          <p class={["hints", "menu-hints", { gone: picker.draft !== undefined }]}>
            {#each pickerTools as t, i (t.label)}{@render icon(t, pickerZone === "tools" && i === clampi(pickerToolAt, pickerTools.length), () => {
                pickerZone = "tools";
                pickerToolAt = i;
              })}{/each}
          </p>
        </div>
        </section>
        {/key}
      </div>
    </div>
  {/if}
  {#if setup}
    <SetupPanel
      bind:this={setupPanel}
      {settings}
      {games}
      {scanning}
      {padStyle}
      {padConnected}
      onenter={(note, done) => (entry = { text: "", note, done })}
    />
  {/if}
  {#if entry}
    <div class="panel search entry">{@render letterBoard(entryBoard, entry.text, entry.note)}</div>
  {/if}
  <div class={["idle-dim", { on: dimmed }]} aria-hidden="true"></div>
</main>

<style>
  /* Idle: the screen goes dark over a few seconds; any input brings it back. */
  .idle-dim {
    position: fixed;
    inset: 0;
    z-index: 10;
    background: #000;
    opacity: 0;
    pointer-events: none;
    transition: opacity 300ms ease-out;
  }

  .idle-dim.on {
    opacity: 0.75;
    transition-duration: 4s;
  }

  :global(body) {
    margin: 0;
    background: transparent;
    color: var(--ink);
    font-family: var(--font);
    overflow: hidden;
  }

  main.nocursor,
  main.nocursor :global(*) {
    cursor: none;
  }

  main {
    position: relative;
    background: var(--stage);
    height: 100vh;
    box-sizing: border-box;
    padding: 4vh 5vw 3vh;
    display: flex;
    flex-direction: column;
    gap: 3vh;
  }

  header {
    position: relative;
    z-index: 1;
    display: flex;
    align-items: center;
    gap: 2.5vw;
  }

  /* The wordmark: glyph and lowercase Manrope 300 (brand.md). */
  h1 {
    display: flex;
    align-items: center;
    gap: 0.3em;
    margin: 0;
    font-size: var(--text-xl);
    font-weight: 300;
    letter-spacing: 0.06em;
    color: var(--focus);
  }

  .glyph {
    width: 0.8em;
    height: 0.8em;
    fill: currentColor;
  }

  .glyph path {
    fill: none;
    stroke: currentColor;
    stroke-width: 6.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  /* Takes the free space, so the buttons end up on the right. */
  /* Wraps between the counts before it reaches the clock in the middle. */
  .count {
    max-width: 26vw;
    margin-right: auto;
    font-size: calc(2.4vh * var(--text-scale));
    line-height: 1.2;
    opacity: 0.85;
  }

  .count .dim {
    white-space: nowrap;
  }

  .dim {
    opacity: 0.6;
  }

  .hints {
    margin-left: auto;
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 1vh 1.6vw;
    font-size: calc(2vh * var(--text-scale));
    opacity: 0.75;
  }

  .hints > span,
  .clock {
    white-space: nowrap;
  }

  /* Icon buttons: just the icon; hovered, or with the D-pad on it, it lights up and
     shows its name (and the button or key that does it from anywhere). */
  .icon {
    position: relative;
    display: inline-grid;
    place-items: center;
    width: 5vh;
    height: 5vh;
    flex: none;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: none;
    color: inherit;
    opacity: 0.75;
    cursor: pointer;
    transition:
      background 120ms,
      color 120ms,
      opacity 120ms,
      transform 120ms;
  }

  .icon :global(svg) {
    width: 2.6vh;
    height: 2.6vh;
  }

  .icon:hover,
  .icon.on {
    opacity: 1;
    background: var(--focus);
    color: var(--stage);
    transform: scale(1.1);
  }

  /* The pad button or key on the selected icon's corner: a key cap or the pad's glyph,
     both with the same soft shadow. */
  .badge {
    position: absolute;
    /* Its lower-left corner on the circle's upper right, so a wide one (Esc, L3) grows
       away from the icon instead of over it. */
    left: 3.9vh;
    bottom: 3.9vh;
    display: grid;
    place-items: center;
    box-sizing: border-box;
    min-width: 2.6vh;
    height: 2.6vh;
    padding: 0 0.5vh;
    border-radius: 1.3vh;
    background: var(--focus);
    color: var(--stage);
    box-shadow: 0 0.2vh 0.6vh rgb(0 0 0 / 0.55);
    font-size: calc(1.6vh * var(--text-scale));
    font-weight: 700;
    line-height: 1;
    pointer-events: none;
    opacity: 0;
    transition: opacity 120ms;
  }

  .icon .badge :global(svg) {
    width: 1.8vh;
    height: 1.8vh;
  }

  .badge.pad {
    width: 2.8vh;
    height: 2.8vh;
    min-width: 0;
    padding: 0;
    background: none;
    box-shadow: none;
    filter: drop-shadow(0 0.2vh 0.4vh rgb(0 0 0 / 0.55));
  }

  .icon:hover .badge,
  .icon.on .badge {
    opacity: 1;
  }

  /* Something new behind this icon (an update in Settings): a small dot on its lower
     right, ringed so it reads on the focused icon's white too. */
  .notice-dot {
    position: absolute;
    right: 0.5vh;
    bottom: 0.5vh;
    width: 1.1vh;
    height: 1.1vh;
    border-radius: 50%;
    background: var(--focus);
    box-shadow: 0 0 0 0.25vh var(--stage);
  }

  .still .icon,
  .still .badge {
    transition: none;
  }

  /* The banner's buttons. */
  .buttons {
    --drop-radius: var(--radius-m);
    position: relative;
    isolation: isolate;
    display: flex;
    gap: 1.6vh;
    margin-top: 1vh;
  }

  .buttons button {
    position: relative;
    display: flex;
    align-items: center;
    gap: 1.2vh;
    height: 6.4vh;
    padding: 0 3vh;
    border: 0;
    background: none;
    color: var(--ink);
    font: inherit;
    font-size: calc(2.6vh * var(--text-scale));
    font-weight: 600;
    cursor: pointer;
    transition: color 120ms;
  }

  /* Its own surface lies under the droplet, its label over it: so no transform or opacity
     on the button itself. */
  .buttons button::before {
    content: "";
    position: absolute;
    inset: 0;
    z-index: -2;
    border-radius: var(--radius-m);
    background: rgb(40 44 54 / 0.85);
  }

  .buttons button.on {
    color: var(--stage);
  }

  .buttons :global(svg) {
    width: 2.8vh;
    height: 2.8vh;
  }

  .still .buttons button {
    transition: none;
  }

  /* A row of icons: the top bar, under a title, under the details. */
  .row {
    position: relative;
    isolation: isolate;
    display: inline-flex;
    gap: 0.6vw;
    margin-top: 1.2vh;
  }

  /* There the droplet (Drop.svelte) is the light behind the icon, and only the selected one
     has it: the mouse selects what it moves onto. */
  .row .icon {
    background: none;
  }

  .row .icon:hover:not(.on) {
    color: inherit;
    transform: none;
  }

  .row .icon:hover:not(.on) .badge {
    opacity: 0;
  }

  .bar {
    margin: 0 0 0 auto;
  }

  .hints:has(.icon) {
    opacity: 1;
    align-items: center;
  }

  /* With a pad: what A and B do, in a corner. */
  .legend {
    position: fixed;
    right: 5vw;
    /* On the line of the icons under the title (Carousel's .info). */
    bottom: 4vh;
    height: 5vh;
    z-index: 2;
    display: flex;
    align-items: center;
    gap: 1.6vw;
    margin: 0;
    font-size: calc(2vh * var(--text-scale));
    opacity: 0.7;
  }

  /* Desktop and Rows have the game's icons (up to four) in that corner: left of them. */
  .legend.beside:not(.top) {
    right: calc(5vw + 4 * 5vh + 3 * 0.6vw + 3vh);
    bottom: 4.5vh;
  }

  .legend.top {
    bottom: auto;
    top: 11vh;
  }

  /* What a switch just changed to, bottom left (mostly empty outside the wall): quiet,
     half-bright text in the wordmark's light weight, shaded so it reads over a cover. */
  .notice {
    position: fixed;
    left: 5vw;
    bottom: 5vh;
    z-index: 2;
    margin: 0;
    font-size: var(--text-l);
    font-weight: 300;
    letter-spacing: 0.04em;
    color: var(--ink);
    opacity: 0.65;
    text-shadow: 0 0.2vh 2vh rgb(0 0 0 / 0.8);
    pointer-events: none;
  }

  /* The wall keeps the game's title bottom left: there it goes bottom right, above the
     button legend. */
  .notice.wall {
    left: auto;
    right: 5vw;
    bottom: 10vh;
  }

  /* A hint with a button is clicked like the button. */
  .hints > span:has(kbd[data-b]),
  :global(kbd[data-b]) {
    cursor: pointer;
  }

  .busy {
    display: inline-flex;
    align-items: center;
    gap: 0.6em;
    white-space: nowrap;
  }

  header .busy {
    font-size: calc(2.4vh * var(--text-scale));
    opacity: 0.85;
  }

  .spinner {
    width: 1em;
    height: 1em;
    flex: none;
    box-sizing: border-box;
    border: 0.18em solid rgb(255 255 255 / 0.2);
    border-top-color: var(--focus);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }

  .still .spinner {
    animation: none;
  }

  @keyframes spin {
    to {
      transform: rotate(1turn);
    }
  }

  /* Bottom bar: the hints centred under the carousel, above the stage. */
  footer {
    position: relative;
    z-index: 1;
    margin-top: auto;
  }

  footer .hints {
    justify-content: center;
    font-size: calc(2.4vh * var(--text-scale));
  }

  kbd {
    display: inline-block;
    min-width: 2.6vh;
    padding: 0.2vh 0.5vh;
    margin-right: 0.4vw;
    border-radius: 1.3vh;
    background: rgb(255 255 255 / 0.14);
    font: inherit;
    font-weight: 600;
    text-align: center;
  }

  /* Drawn controller button: no plate, the icon itself. */
  kbd.glyph {
    min-width: 0;
    padding: 0;
    background: none;
  }

  kbd.glyph img {
    height: 1.4em;
    vertical-align: -0.35em;
  }

  /* In the middle of the top row, so the buttons sit in the corner. */
  .clock {
    position: absolute;
    left: 50%;
    top: 50%;
    translate: -50% -50%;
    font-size: calc(3.5vh * var(--text-scale-big));
    font-variant-numeric: tabular-nums;
  }

  /* The window's title bar: the strip above the header, its buttons round like the header's. */
  .titlebar {
    position: fixed;
    inset: 0 0 auto;
    z-index: 20;
    isolation: isolate;
    height: 4vh;
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 0.6vh;
    padding: 0 1vh;
  }

  .titlebar button {
    display: grid;
    place-items: center;
    width: 3.4vh;
    height: 3.4vh;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: none;
    color: var(--ink);
    opacity: 0.6;
    cursor: pointer;
    transition:
      background 120ms,
      color 120ms,
      opacity 120ms;
  }

  .titlebar button :global(svg) {
    width: 1.8vh;
    height: 1.8vh;
  }

  /* The droplet (Drop.svelte) is the light behind the button the mouse is on. */
  .titlebar button.on {
    opacity: 1;
    color: var(--stage);
  }

  .titlebar.closing {
    --focus: rgb(196 43 28);
  }

  .titlebar.closing button.on {
    color: white;
  }

  .empty {
    flex: 1;
    display: grid;
    place-items: center;
    margin: 0;
    font-size: calc(3vh * var(--text-scale));
    opacity: 0.7;
    text-align: center;
  }

  /* Beside the list. */
  .empty.desk {
    padding-left: var(--list);
  }

  main.overlaid {
    background: transparent;
  }

  .overlay {
    position: fixed;
    inset: 0;
    background: rgb(5 6 10 / 0.55);
    display: grid;
    place-items: center;
  }

  .panel {
    min-width: 30vw;
    padding: 4vh 2.5vw;
    border-radius: 2vh;
    background: #161a24;
    display: flex;
    flex-direction: column;
    gap: 1vh;
    box-shadow: 0 2vh 6vh rgb(0 0 0 / 0.6);
  }

  .item {
    all: unset;
    padding: 1.4vh 1.2vw;
    border-radius: 1vh;
    font-size: calc(2.6vh * var(--text-scale));
    cursor: pointer;
  }

  .item.focused {
    background: var(--focus);
    color: var(--stage);
  }

  .panel .hints {
    margin: 2vh 0 0;
  }

  .query {
    font-weight: 600;
  }

  /* Letter board docked under the carousel, which filters live above it. */
  /* Over setup's panel. */
  .panel.entry {
    position: fixed;
    z-index: 3;
  }

  .panel.search {
    position: absolute;
    z-index: 2;
    left: 50%;
    bottom: 2vh;
    translate: -50%;
    padding: 2vh 1.6vw;
    gap: 1.2vh;
  }

  .field {
    display: flex;
    justify-content: space-between;
    gap: 2vw;
    margin: 0;
    padding: 1.2vh 1.4vh;
    border-radius: 1vh;
    background: var(--stage);
    font-size: calc(2.6vh * var(--text-scale));
  }

  .caret {
    display: inline-block;
    width: 0.3vh;
    height: 1em;
    margin-left: 0.2vh;
    vertical-align: -0.15em;
    background: currentColor;
  }

  .keys {
    display: grid;
    grid-template-columns: repeat(13, 5vh);
    gap: 0.8vh;
  }

  .key {
    all: unset;
    height: 5vh;
    display: grid;
    place-items: center;
    border-radius: 1vh;
    background: rgb(255 255 255 / 0.06);
    font-size: calc(2.2vh * var(--text-scale));
    font-weight: 600;
    cursor: pointer;
  }

  .key.focused {
    background: var(--focus);
    color: var(--stage);
  }

  .panel.search .hints,
  .board .hints {
    margin: 0;
    justify-content: center;
  }

  /* The picker's letter board, in place of the strip (same height: the panel keeps its size). */
  .board {
    height: 36vh;
    display: grid;
    justify-content: center;
    align-content: center;
    gap: 1.2vh;
  }

  .hints.gone {
    visibility: hidden;
  }

  /* Screenshots full screen over the details. */
  .shots {
    position: fixed;
    inset: 0;
    z-index: 5;
    display: grid;
    place-items: center;
    background: rgb(5 6 9 / 0.94);
  }

  .shots .frame {
    position: relative;
    width: min(92vw, calc(82vh * 16 / 9));
    aspect-ratio: 16 / 9;
    border-radius: 1vh;
    overflow: hidden;
    box-shadow: 0 1vh 4vh rgb(0 0 0 / 0.6);
  }

  .shots .slide {
    position: absolute;
    inset: 0;
  }

  .shots img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .shots .full {
    opacity: 0;
    transition: opacity 450ms ease-out;
  }

  .shots .full:global(.loaded) {
    opacity: 1;
  }

  .shots .hints {
    position: absolute;
    bottom: 4vh;
    margin: 0;
  }

  /* A game's achievements: one column over the dimmed details, earned ones bright. */
  .trophies {
    z-index: 5;
  }

  .trophy-count {
    margin: 0;
    font-size: var(--text-m);
    color: var(--ink-muted);
  }

  /* Padding so the focus outline is not cut off by the scroll box. */
  .trophy-rows {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 0.4vh;
    margin: 0;
    /* As in Settings: fades top and bottom, with room as deep as them. */
    padding: 2.5vh 0.6vh 4.5vh;
    mask-image: linear-gradient(transparent, #000 2vh, #000 calc(100% - 4vh), transparent);
    list-style: none;
    overflow-y: auto;
    scrollbar-width: none;
  }

  .trophy-rows .menu-row {
    display: grid;
    grid-template-columns: 6vh 1fr auto;
    gap: 1.6vw;
    padding-block: 1.2vh;
    scroll-margin-block: 2.5vh 4.5vh;
  }

  .trophy-rows .locked:not(.focused) {
    opacity: 0.6;
  }

  .trophy-rows img,
  .trophy-rows .no-icon {
    width: 6vh;
    height: 6vh;
    border-radius: var(--radius-s);
  }

  .trophy-rows .no-icon {
    display: grid;
    place-items: center;
    background: var(--line);
  }

  .trophy-rows .no-icon :global(svg) {
    width: 3vh;
    height: 3vh;
  }

  .trophy-rows div {
    display: grid;
    gap: 0.3vh;
  }

  .trophy-rows strong {
    font-weight: 600;
    color: var(--ink);
  }

  .trophy-rows .focused strong {
    color: var(--focus);
  }

  .trophy-rows div span,
  .trophy-rows .when {
    font-size: var(--text-s);
  }

  .trophy-rows .when {
    white-space: nowrap;
  }

  /* Placing the print on a disc: the disc alone, over the cases. */
  .disc-edit {
    position: fixed;
    inset: 0;
    display: grid;
    place-content: center;
    grid-template-rows: 62vh;
    background: rgb(5 6 9 / 0.94);
  }

  /* The case editor's page: the art (or the letter board, or the colours) fills it. */
  .strip,
  .status,
  .board,
  .painter {
    flex: 1;
    min-height: 0;
  }

  /* The Guide menu has no sofa header above it, and lets the game show through a little. */
  .menu.guide {
    padding-top: 10vh;
    background:
      radial-gradient(ellipse 60% 50% at 50% 0%, rgb(26 34 50 / 0.85), transparent 70%),
      rgb(11 13 18 / 0.88);
  }

  /* The game minimised itself: nothing of the desktop behind it. */
  .menu.guide.solid {
    background-color: rgb(11 13 18);
  }

  .guide-rows {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 0.4vh;
    padding: 0.6vh;
    overflow-y: auto;
    scrollbar-width: none;
  }

  .guide .menu-row {
    min-height: 6vh;
  }

  .guide-value {
    font-variant-numeric: tabular-nums;
  }

  .menu-row.focused .guide-value {
    font-weight: 600;
  }

  .picker-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 3vw;
    min-height: 7vh;
    margin-top: 2vh;
  }

  .source {
    margin: 0;
    font-size: var(--text-s);
    color: var(--ink-muted);
  }

  .picker-foot .menu-hints {
    margin: 0;
  }

  /* Picked: the menu marker, under the picture or colour. */
  .thumb.picked::after,
  .preset.picked::after {
    content: "";
    position: absolute;
    left: 50%;
    bottom: -2.2vh;
    width: 3.2vh;
    height: 0.4vh;
    translate: -50%;
    border-radius: 0.2vh;
    background: var(--focus);
  }

  .preset.picked::after {
    bottom: -1.8vh;
    width: 2vh;
  }

  .strip {
    display: flex;
    align-items: center;
    gap: 1.6vw;
    /* Room for the focus outline and the picked marker. */
    padding: 0 1vw;
    overflow: hidden;
    mask-image: linear-gradient(to right, transparent, #000 1vw, #000 calc(100% - 4vw), transparent);
  }

  .thumb {
    all: unset;
    position: relative;
    flex: none;
    height: 30vh;
    border-radius: 1vh;
    outline: 0.5vh solid transparent;
    outline-offset: 0.6vh;
    transition: outline-color 120ms ease-out;
    cursor: pointer;
  }

  .disc .thumb {
    border-radius: 50%;
  }

  .hero .thumb {
    height: 22vh;
  }

  /* Logos are transparent: a dark checkerboard shows their edges. */
  .logo .thumb {
    height: 16vh;
    background: repeating-conic-gradient(#232836 0 25%, #1b1f2a 0 50%) 0 0 / 2vh 2vh;
  }

  .thumb.focused,
  .preset.focused {
    outline-color: var(--focus);
  }

  /* Case tab: the case front in miniature (the 790 x 1012 template), then the colours. */
  .painter {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 4vw;
  }

  .case-preview {
    height: 34vh;
    aspect-ratio: 790 / 1012;
    border-radius: 0.6vh;
    box-shadow: inset 0 0 0 0.2vh rgb(255 255 255 / 0.14);
  }

  .paint {
    display: grid;
    gap: 2.4vh;
    width: 32vw;
  }

  .presets {
    display: grid;
    grid-template-columns: repeat(6, 4.4vh);
    gap: 2.2vh 1.6vw;
    margin-bottom: 2vh;
  }

  .preset {
    all: unset;
    position: relative;
    width: 4.4vh;
    aspect-ratio: 1;
    border-radius: 50%;
    box-shadow: inset 0 0 0 0.2vh rgb(255 255 255 / 0.18);
    outline: 0.5vh solid transparent;
    outline-offset: 0.5vh;
    transition: outline-color 120ms ease-out;
    cursor: pointer;
  }

  .slider {
    display: grid;
    grid-template-columns: 11vw 1fr;
    align-items: center;
    font-size: calc(2.2vh * var(--text-scale));
    color: rgb(245 247 255 / 0.6);
  }

  .slider.focused {
    color: var(--focus);
  }

  .slider input {
    appearance: none;
    height: 2.4vh;
    margin: 0;
    border-radius: 1.2vh;
    outline: 0.4vh solid transparent;
    outline-offset: 0.5vh;
    cursor: pointer;
  }

  .slider.focused input {
    outline-color: var(--focus);
  }

  .slider input::-webkit-slider-thumb {
    appearance: none;
    width: 1.4vh;
    height: 3.6vh;
    border-radius: 0.7vh;
    background: var(--focus);
    box-shadow: 0 0 0 0.25vh rgb(5 6 10 / 0.7);
  }

  .thumb img {
    display: block;
    height: 100%;
    max-width: 40vw;
    object-fit: contain;
    border-radius: inherit;
  }

  .status {
    display: grid;
    place-items: center;
    margin: 0;
    font-size: calc(2.6vh * var(--text-scale));
    opacity: 0.75;
  }

  @media (prefers-reduced-motion: reduce) {
    .thumb,
    .preset {
      transition: none;
    }
  }
</style>
