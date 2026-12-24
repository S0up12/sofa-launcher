// Bridge to the Rust side. Every call is guarded so the UI also runs in a plain browser
// (`npm run dev` / `vite preview`), where Tauri is absent: there a small in-memory mock
// library stands in for sofa-agent.

import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { tick } from "svelte";
import type { Layout, Nav } from "./grid";
import type { ArtFit, CaseColor, GameTile, View } from "./library";

/** A state update from the Rust side; `seq` grows with every update (0 = none yet). */
type Snapshot = { seq: number };
type LibrarySnapshot = Snapshot & { games: GameTile[] };
type ScanningSnapshot = Snapshot & { active: boolean };
type LaunchersSnapshot = Snapshot & { launchers: Launcher[] };
type PadSnapshot = Snapshot & { style: PadStyle; vigem_missing: boolean; connected: boolean };
type SettingsSnapshot = Snapshot & { settings: Settings };

export type PadStyle = "xbox" | "playstation" | "nintendo" | "steam_deck";
/** What a key can stand for: a move or a pad button (see glyphs' `Button`). */
export type KeyAction = "up" | "down" | "left" | "right" | "south" | "east" | "west" | "north" | "lb" | "rb" | "ls" | "rs" | "rt" | "lt" | "start" | "select";
export type KeyMap = Record<KeyAction, string>;
/** The agent's settings as the launcher menu sees them (`sofa_core::settings`, no secrets). */
/** The look settings a layout can have its own value for (`null`: the general one). */
export type LayoutLook = {
  logo_size: number | null;
  backlight: boolean | null;
  reflections: boolean | null;
  case_header: boolean | null;
  case_color: CaseColor | null;
  glint: boolean | null;
};
const NO_LOOK: LayoutLook = {
  logo_size: null,
  backlight: null,
  reflections: null,
  case_header: null,
  case_color: null,
  glint: null,
};

export type Settings = {
  /** What `ui.language` comes down to, as the agent sees Windows' language. */
  dutch: boolean;
  ui: {
    /** Sort order and layout the launcher opens with. */
    default_view: View;
    default_layout: Layout;
    /** Layouts the layout button skips (see `layoutsOn`). */
    hidden_layouts: Layout[];
    hints: "top" | "bottom" | "hidden";
    language: "auto" | "en" | "nl";
    text_size: "normal" | "large" | "larger";
    contrast: boolean;
    clock: "off" | "h24" | "h12";
    wordmark: "both" | "icon" | "text";
    game_count: boolean;
    /** `null`: match the connected controller. */
    glyphs: PadStyle | null;
    /** Percent. */
    logo_size: number;
    /** Blur of the art behind the cases, percent (0: sharp). */
    background_blur: number;
    backlight: boolean;
    reflections: boolean;
    /** The white band with the wordmark over the covers. */
    case_header: boolean;
    case_color: CaseColor;
    // Motion, each on its own (see `Motion`).
    case_motion: boolean;
    disc_animation: boolean;
    glint: boolean;
    fades: boolean;
    trailers: boolean;
    /** The details' trailer plays its sound. */
    trailer_sound: boolean;
    /** A row of screenshots in the details (Y opens them either way). */
    detail_screenshots: boolean;
    /** The selected icon shows its pad button (or key) on its corner. */
    shortcut_badges: boolean;
    /** Soft tones when moving, choosing and going back. */
    sounds: boolean;
    /** How loud the sounds are, 0-100. */
    volume: number;
    /** Minutes without input before the launcher dims; 0 never. */
    idle_dim: number;
    /** The first-run setup was finished or skipped; off shows it again. */
    setup_done: boolean;
    /** Where missing art comes from (the case editor offers the Steam store's either way). */
    art_source: "steamgriddb" | "steam_store";
    show_uninstalled: boolean;
    /** Keyboard keys per move and pad button (`KeyboardEvent.key`, letters lower case). */
    keys: KeyMap;
    /** A demo library instead of the agent's ([`setDemo`]). */
    developer_mode: boolean;
    /** Real games with the Steam store's art instead of the agent's library ([`setDemo`]). */
    showcase_mode: boolean;
    /** Each layout's own look over the settings above; `null` follows them. */
    layouts: Record<Layout, LayoutLook>;
    /** Saved Display settings (`/ui` values by key). */
    presets: { name: string; ui: Record<string, unknown> }[];
    /** The Desktop layout in a window of its own. */
    desktop_window: boolean;
  };
  input: {
    enabled: boolean;
    mouse_stick: "left" | "right";
    deadzone: number;
    mouse_speed: number;
    /** Percent of what fits the screen, while the controller moves the pointer. */
    pointer_size: number;
    mouse_curve: number;
    scroll_speed: number;
    /** The on-screen keyboard is typed on with the pointer; off, with the D-pad. */
    osk_pointer: boolean;
  };
  startup: { run_at_logon: boolean; open_shell_at_logon: boolean };
  shell: {
    console_selector: boolean;
    keep_while_playing: boolean;
    return_after_game: boolean;
    /** Other launchers' overlays sofa turns off. */
    overlays_off: { steam: boolean; ubisoft: boolean; game_bar: boolean };
  };
  /** `null`: no TV set up. */
  tv: { ip: string; mac: string; off_on_sleep: boolean; on_on_wake: boolean } | null;
};

/** Until the agent's settings arrive (and in the browser preview, plus a TV). */
export const DEFAULT_SETTINGS: Settings = {
  dutch: navigator.language.startsWith("nl"),
  ui: {
    default_view: "title",
    default_layout: "coverflow",
    hidden_layouts: [],
    hints: "bottom",
    language: "auto",
    text_size: "normal",
    contrast: false,
    clock: "h24",
    wordmark: "both",
    game_count: true,
    glyphs: null,
    logo_size: 100,
    background_blur: 0,
    backlight: true,
    reflections: true,
    case_header: true,
    case_color: "platform",
    case_motion: true,
    disc_animation: true,
    glint: true,
    fades: true,
    trailers: true,
    trailer_sound: false,
    detail_screenshots: false,
    shortcut_badges: true,
    sounds: true,
    volume: 60,
    idle_dim: 10,
    setup_done: false,
    art_source: "steamgriddb",
    show_uninstalled: false,
    keys: {
      up: "w",
      down: "s",
      left: "a",
      right: "d",
      south: " ",
      east: "Escape",
      west: "c",
      north: "Tab",
      lb: "q",
      rb: "e",
      ls: "v",
      rs: "r",
      rt: "t",
      lt: "g",
      start: "f",
      select: "x",
    },
    developer_mode: false,
    showcase_mode: false,
    layouts: { coverflow: { ...NO_LOOK }, shelf: { ...NO_LOOK }, wall: { ...NO_LOOK }, spotlight: { ...NO_LOOK }, rows: { ...NO_LOOK }, desktop: { ...NO_LOOK } },
    presets: [],
    desktop_window: false,
  },
  input: { enabled: true, mouse_stick: "right", deadzone: 0.15, mouse_speed: 1400, pointer_size: 100, mouse_curve: 2, scroll_speed: 12, osk_pointer: false },
  startup: { run_at_logon: true, open_shell_at_logon: true },
  shell: {
    console_selector: true,
    keep_while_playing: false,
    return_after_game: true,
    overlays_off: { steam: false, ubisoft: false, game_bar: false },
  },
  tv: null,
};

/** The value at a JSON pointer like `/ui/hints`. */
export function getAt(obj: object, path: string): unknown {
  return path
    .split("/")
    .slice(1)
    .reduce<unknown>((o, k) => (o as Record<string, unknown> | null)?.[k], obj);
}

/**
 * Subscribe to a Tauri event. Resolves once the listener is registered; the returned
 * function unsubscribes (no-op outside Tauri).
 */
function subscribe<T>(event: string, handler: (payload: T) => void): { ready: Promise<void>; stop: () => void } {
  if (!isTauri()) return { ready: Promise.resolve(), stop: () => {} };
  let unlisten: (() => void) | undefined;
  let cancelled = false;
  const ready = listen<T>(event, (e) => handler(e.payload))
    .then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    })
    .catch((e: unknown) => console.error(`listen(${event}) failed`, e));
  return {
    ready,
    stop: () => {
      cancelled = true;
      unlisten?.();
    },
  };
}

/**
 * Follow a piece of state the Rust side caches and also pushes as `event`: listen first,
 * then read the cache, and hand the handler only snapshots newer than the last one seen.
 * So an update that arrives between the cache read and the listener is never lost, and
 * an older cached copy never overwrites a newer event.
 */
function follow<T extends Snapshot>(event: string, command: string, handler: (snapshot: T) => void): () => void {
  let lastSeq = 0;
  const accept = (snapshot: T) => {
    if (snapshot.seq <= lastSeq) return;
    lastSeq = snapshot.seq;
    handler(snapshot);
  };
  const sub = subscribe<T>(event, accept);
  sub.ready
    .then(() => invoke<T>(command))
    .then(accept)
    .catch((e: unknown) => console.error(`${command} failed`, e));
  return sub.stop;
}

async function call(command: string, args?: Record<string, unknown>): Promise<void> {
  try {
    await invoke(command, args);
  } catch (e: unknown) {
    console.error(`${command} failed`, e);
  }
}

/** Subscribe to nav events from sofa-agent. Returns an unsubscribe function. */
export function onNav(handler: (nav: Nav) => void): () => void {
  return subscribe<Nav>("nav", handler).stop;
}

/** Right-stick position in percent (+x right, +y down; 0 in the deadzone), on change. */
export function onTilt(handler: (x: number, y: number) => void): () => void {
  return subscribe<[number, number]>("tilt", ([x, y]) => handler(x, y)).stop;
}

// --- Library ----------------------------------------------------------------------------

/** Developer mode: the mock library (and its art, launches and overlay) stands in for the
 *  agent's, also in Tauri. Settings, input and power stay real. */
let demo = false;
const mock = () => demo || !isTauri();
/** The agent's last library, shown again when developer mode goes off. */
let realGames: GameTile[] | undefined;

/** Which stand-in library is up: developer mode's demo or showcase mode's real games. */
let demoKind: "demo" | "showcase" = "demo";

export function setDemo(kind: "demo" | "showcase" | false): void {
  const on = kind !== false;
  if (on === demo && (!on || kind === demoKind)) return;
  demo = on;
  if (on) {
    demoKind = kind;
    mockGames = kind === "showcase" ? showcaseGames : demoGames;
    mockChanged();
  } else if (realGames) for (const listener of mockListeners) listener(realGames);
}

const mockListeners = new Set<(games: GameTile[]) => void>();
const mockScanListeners = new Set<(active: boolean) => void>();
/** A real store trailer (Portal 2) for the demo games. */
const MOCK_SHOTS = [
  "f3f6787d74739d3b2ec8a484b5c994b3d31ef325",
  "6a4f5afdaa98402de9cf0b59fed27bab3256a6f4",
  "0cdd90fafc160b52d08b303d205f9fd4e83cf164",
  "ec35a739b4b33270eb170d9e561c5b016cba50a6",
  "3d13161104a04603a0524536770c5f74626db4c0",
  "8a772608d29ffd56ac013d2ac7c4388b96e87a21",
].map((h) => `https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/ss_${h}.1920x1080.jpg`);
const MOCK_TRAILER =
  "https://video.akamai.steamstatic.com/store_trailers/620/3746/0f4bee66d490b637707ac4fca3e850f2cc2d3b2a/1750108721/dash_h264.mpd?t=1682715616";
const demoGames: GameTile[] = [
  {
    id: "steam:620",
    title: "Portal 2",
    source: "steam",
    installed: true,
    uninstall: true,
    favorite: true,
    last_played: 1_790_000_000,
    playtime_secs: 12_300,
    about: {
      summary: "A first-person puzzle game about portals, physics and a very polite testing facility. Play the story alone or solve the co-op chambers with a friend.",
      developer: "Valve",
      released: "18 Apr, 2011",
      genres: ["Action", "Adventure"],
      trailer: MOCK_TRAILER,
      screenshots: MOCK_SHOTS,
    },
  },
  { id: "steam:1086940", title: "Baldur's Gate 3", source: "steam", installed: true, update_pending: true },
  { id: "epic:Fortnite", title: "Fortnite", source: "epic", installed: true, last_played: 1_791_000_000 },
  { id: "gog:1207664663", title: "The Witcher 3: Wild Hunt", source: "gog", installed: true },
  { id: "steam:228980", title: "Steamworks Common Redistributables", source: "steam", installed: false, hidden: true },
  { id: "exe:5f0e3c1a9b2d4e67", title: "DOOM", source: "manual", installed: true },
  { id: "steam:1245620", title: "ELDEN RING", source: "steam", installed: true, icon: "https://shared.akamai.steamstatic.com/community_assets/images/apps/1245620/b6e290dd5a92ce98f89089a207733c70c41a1871.jpg" },
  { id: "epic:Celeste", title: "Celeste", source: "epic", installed: false },
  { id: "xbox:9NKX70BBCDRN", title: "Forza Horizon 5", source: "xbox", installed: true },
  // Made-up titles so the preview has enough cases for the carousel and the wall.
  ...[
    "Hollow Tide", "Ninefold", "Copper Saints", "Lantern Road", "Overcast", "Paper Engines",
    "Saltmarsh", "The Quiet Orbit", "Kilnworks", "Moth & Meridian", "Ridgeback 2", "Starling Ward",
    "Vesper Lines", "Under the Glasshouse", "Brass Heron", "Northwind Express", "Gloam", "Tinderbox Tactics",
    "Echo Basin", "Last Light at Ostra", "Puddlejump", "Iron Orchard", "Wren", "Zero Gravity Golf",
  ].map((title, i): GameTile => ({
    id: `${(["steam", "epic", "gog"] as const)[i % 3]}:mock${i}`,
    title,
    source: (["steam", "epic", "gog"] as const)[i % 3],
    installed: i % 7 !== 3,
    favorite: i % 9 === 4,
    update_pending: i % 5 === 2,
    playtime_secs: (i * 7919) % 40_000,
    last_played: i % 4 === 0 ? 1_789_000_000 + i * 50_000 : undefined,
    ...(i % 4 === 1 ? { grid: mockThumb("grid", i), hero: mockThumb("hero", i), logo: mockThumb("logo", i) } : {}),
    ...(i % 5 !== 3 ? { icon: mockIcon(i) } : {}),
    ...(i % 3 !== 2
      ? {
          about: {
            summary: `${title} is a made-up game for the preview. This line stands in for the store's short description, which is usually two or three sentences about what you do in the game and why it is fun.`,
            developer: "Demo Studio",
            // One game with a background and a trailer: the trailer replaces the background.
            ...(i === 1 ? { trailer: MOCK_TRAILER } : {}),
            released: `${1 + (i % 28)} Mar, ${2015 + (i % 10)}`,
            genres: ["Adventure", "Indie"].slice(0, 1 + (i % 2)),
          },
        }
      : {}),
  })),
];

let mockGames = demoGames;

/** The Steam store's library art for `appid` (fixed paths; the CSP allows its CDN). */
const steamArt = (appid: number, file: string) =>
  `https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/${appid}/${file}`;

/** Showcase mode: real games (Steam app ids), spread over stores, looking played. */
const showcaseGames: GameTile[] = (
  [
    ["ELDEN RING", 1245620, "steam"],
    ["Baldur's Gate 3", 1086940, "steam"],
    ["Cyberpunk 2077", 1091500, "gog"],
    ["The Witcher 3: Wild Hunt", 292030, "gog"],
    ["Red Dead Redemption 2", 1174180, "rockstar"],
    ["Hades II", 1145350, "steam"],
    ["Hollow Knight", 367520, "steam"],
    ["Celeste", 504230, "epic"],
    ["Forza Horizon 5", 1551360, "xbox"],
    ["Portal 2", 620, "steam"],
    ["Half-Life: Alyx", 546560, "steam"],
    ["Stardew Valley", 413150, "steam"],
    ["Sekiro: Shadows Die Twice", 814380, "steam"],
    ["God of War", 1593500, "steam"],
    ["Ghost of Tsushima", 2215430, "steam"],
    ["FINAL FANTASY VII REBIRTH", 2909400, "steam"],
    ["Hogwarts Legacy", 990080, "epic"],
    ["Monster Hunter Wilds", 2246340, "steam"],
    ["Black Myth: Wukong", 2358720, "steam"],
    ["Starfield", 1716740, "xbox"],
    ["DOOM Eternal", 782330, "steam"],
    ["Hades", 1145360, "epic"],
    ["Disco Elysium", 632470, "gog"],
    ["It Takes Two", 1426210, "ea"],
    ["Sea of Thieves", 1172620, "xbox"],
    ["Halo Infinite", 1240440, "xbox"],
    ["Cuphead", 268910, "gog"],
    ["DEATH STRANDING", 1190460, "epic"],
    ["Resident Evil 4", 2050650, "steam"],
    ["Resident Evil Village", 1196590, "steam"],
    ["Lies of P", 1627720, "steam"],
    ["ARMORED CORE VI FIRES OF RUBICON", 1888160, "steam"],
    ["Dead Cells", 588650, "gog"],
    ["Hi-Fi RUSH", 1817230, "xbox"],
    ["Ori and the Will of the Wisps", 1057090, "xbox"],
    ["Sifu", 2138710, "epic"],
    ["Control", 870780, "epic"],
    ["Marvel's Spider-Man Remastered", 1817070, "steam"],
    ["Horizon Zero Dawn Remastered", 2561580, "steam"],
    ["Days Gone", 1259420, "steam"],
    ["The Last of Us Part I", 1888930, "steam"],
    ["Returnal", 1649240, "epic"],
    ["STAR WARS Jedi: Survivor", 1774580, "ea"],
    ["Assassin's Creed Valhalla", 2208920, "ubisoft"],
    ["Far Cry 6", 2369390, "ubisoft"],
    ["Diablo IV", 2344520, "battlenet"],
    ["Overwatch 2", 2357570, "battlenet"],
    ["Rocket League", 252950, "epic"],
    ["Grand Theft Auto V", 271590, "rockstar"],
    ["Terraria", 105600, "steam"],
    ["Subnautica", 264710, "steam"],
    ["No Man's Sky", 275850, "gog"],
    ["Valheim", 892970, "steam"],
    ["Deep Rock Galactic", 548430, "steam"],
    ["Persona 5 Royal", 1687950, "xbox"],
    ["Metaphor: ReFantazio", 2679460, "steam"],
    ["Street Fighter 6", 1364780, "steam"],
    ["TEKKEN 8", 1778820, "steam"],
    ["HELLDIVERS 2", 553850, "steam"],
    ["Balatro", 2379780, "steam"],
    ["DAVE THE DIVER", 1868140, "steam"],
    ["Cult of the Lamb", 1313140, "steam"],
    ["Outer Wilds", 753640, "epic"],
    ["TUNIC", 553420, "xbox"],
    ["Kingdom Come: Deliverance II", 1771300, "gog"],
    ["Indiana Jones and the Great Circle", 2677660, "xbox"],
    ["SILENT HILL 2", 2124490, "steam"],
    ["Split Fiction", 2001120, "ea"],
    ["Clair Obscur: Expedition 33", 1903340, "steam"],
    ["Palworld", 1623730, "xbox"],
    ["Hollow Knight: Silksong", 1030300, "steam"],
  ] as const
).map(([title, appid, source], i): GameTile => ({
  id: `steam:${appid}`, // the store game its art is looked up as
  title,
  source,
  installed: i % 9 !== 7,
  favorite: i % 5 === 0,
  playtime_secs: ((i * 7919) % 60) * 3600 + ((i * 131) % 60) * 60,
  last_played: i < 12 ? 1_796_000_000 - i * 86_400 : undefined,
  grid: steamArt(appid, "library_600x900_2x.jpg"),
  hero: steamArt(appid, "library_hero.jpg"),
  logo: steamArt(appid, "logo.png"),
}));

function mockChanged(): void {
  const snapshot = mockGames.map((g) => ({ ...g }));
  for (const listener of mockListeners) listener(snapshot);
}

function mockScanning(active: boolean): void {
  for (const listener of mockScanListeners) listener(active);
}

/**
 * Subscribe to library updates (hidden games included, flagged `hidden`). The handler
 * gets the current library once (if the agent already sent one) and then every newer
 * update. Returns an unsubscribe function.
 */
export function onLibrary(handler: (games: GameTile[]) => void): () => void {
  mockListeners.add(handler);
  if (mock()) queueMicrotask(() => handler(mockGames.map((g) => ({ ...g }))));
  const stop = isTauri()
    ? follow<LibrarySnapshot>("library", "library", (s) => {
        realGames = s.games;
        if (!demo) handler(s.games);
      })
    : () => {};
  return () => {
    mockListeners.delete(handler);
    stop();
  };
}

/** Subscribe to the agent's "store scan running" state. Returns an unsubscribe function. */
export function onScanning(handler: (active: boolean) => void): () => void {
  mockScanListeners.add(handler);
  const stop = isTauri() ? follow<ScanningSnapshot>("scanning", "scanning", (s) => !demo && handler(s.active)) : () => {};
  return () => {
    mockScanListeners.delete(handler);
    stop();
  };
}

/** A store client the agent can open. */
export type Launcher = "steam" | "epic" | "xbox" | "gog" | "ea" | "ubisoft" | "rockstar" | "battlenet";
export const LAUNCHER_LABEL: Record<Launcher, string> = {
  steam: "Steam",
  epic: "Epic Games",
  xbox: "Xbox",
  gog: "GOG Galaxy",
  ea: "EA app",
  ubisoft: "Ubisoft Connect",
  rockstar: "Rockstar Games",
  battlenet: "Battle.net",
};

/** Subscribe to the store clients on this PC. */
export function onLaunchers(handler: (launchers: Launcher[]) => void): () => void {
  if (!isTauri()) {
    queueMicrotask(() => handler(["steam", "epic", "xbox"]));
    return () => {};
  }
  return follow<LaunchersSnapshot>("launchers", "launchers", (s) => handler(s.launchers));
}

/** Subscribe to the connected controller: its button style, and whether ViGEmBus is missing. */
export function onPad(handler: (style: PadStyle, vigemMissing: boolean, connected: boolean) => void): () => void {
  if (!isTauri()) return () => {};
  return follow<PadSnapshot>("pad", "pad", (s) => handler(s.style, s.vigem_missing, s.connected));
}

const mockSettingsListeners = new Set<(settings: Settings) => void>();
const mockSettings: Settings = { ...structuredClone(DEFAULT_SETTINGS), tv: null };

/** Subscribe to the agent's settings (sent again after every change). */
export function onSettings(handler: (settings: Settings) => void): () => void {
  if (!isTauri()) {
    mockSettingsListeners.add(handler);
    queueMicrotask(() => handler(structuredClone(mockSettings)));
    return () => mockSettingsListeners.delete(handler);
  }
  return follow<SettingsSnapshot>("settings", "settings", (s) => handler(s.settings));
}

function mockSetSetting(path: string, value: unknown): void {
  const keys = path.split("/").slice(1);
  const last = keys.pop()!;
  (getAt(mockSettings, "/" + keys.join("/")) as Record<string, unknown>)[last] = value;
  const { language } = mockSettings.ui;
  mockSettings.dutch = language === "auto" ? DEFAULT_SETTINGS.dutch : language === "nl";
  for (const listener of mockSettingsListeners) listener(structuredClone(mockSettings));
}

/** Ask the agent to launch `gameId`. */
export async function launch(gameId: string): Promise<void> {
  if (mock()) {
    console.info("launch (demo):", gameId);
    const game = mockGames.find((g) => g.id === gameId);
    if (game) game.last_played = Math.floor(Date.now() / 1000);
    mockChanged();
    // As if Guide was pressed in the game, so the overlay can be tried too.
    if (game?.installed) setTimeout(() => mockOverlay(game.title), 2500);
    return;
  }
  await call("launch", { gameId });
}

/** Ask the agent to scan the stores again (it reports progress through `onScanning`). */
export async function rescan(): Promise<void> {
  if (mock()) {
    mockScanning(true);
    setTimeout(() => {
      mockChanged();
      mockScanning(false);
    }, 600);
    return;
  }
  await call("rescan");
}

export async function setFavorite(gameId: string, favorite: boolean): Promise<void> {
  if (mock()) {
    const game = mockGames.find((g) => g.id === gameId);
    if (game) game.favorite = favorite;
    mockChanged();
    return;
  }
  await call("set_favorite", { gameId, favorite });
}

/** Give a game the real controller (`true`) or sofa's virtual Xbox pad. */
export async function setDirectPad(gameId: string, directPad: boolean): Promise<void> {
  if (mock()) {
    const game = mockGames.find((g) => g.id === gameId);
    if (game) Object.assign(game, { direct_pad: directPad, pad_manual: true });
    mockChanged();
    return;
  }
  await call("set_direct_pad", { gameId, directPad });
}

/** Hide a game from the launcher (kept in the library; `setHidden(id, false)` undoes it). */
export async function setHidden(gameId: string, hidden: boolean): Promise<void> {
  if (mock()) {
    const game = mockGames.find((g) => g.id === gameId);
    if (game) game.hidden = hidden;
    mockChanged();
    return;
  }
  await call(hidden ? "hide_game" : "unhide_game", { gameId });
}

/** What may move, from the motion settings (none of it with Windows' animation effects
 *  off). */
export type Motion = { cases: boolean; disc: boolean; glint: boolean; fades: boolean; trailers: boolean };

/** Hide the launcher window (Back). */
export async function hideWindow(): Promise<void> {
  if (!isTauri()) {
    console.info("hide window (browser preview)");
    return;
  }
  await call("hide_window");
}

/** Want the launcher in a window (or full screen); the shell keeps full screen during a game. */
export async function setWindowed(on: boolean): Promise<void> {
  if (isTauri()) await call("set_windowed", { on });
}

/** Whether the launcher is in a window, now and on every change. Returns an unsubscribe. */
export function onWindowed(handler: (windowed: boolean) => void): () => void {
  if (!isTauri()) return () => {};
  const sub = subscribe<boolean>("windowed", handler);
  sub.ready
    .then(() => invoke<boolean>("windowed"))
    .then(handler)
    .catch((e: unknown) => console.error("windowed failed", e));
  return sub.stop;
}

/** Ask the running game to close, with the launcher kept behind it. */
export async function closeGame(): Promise<void> {
  if (!isTauri()) {
    console.info("close game (browser preview)");
    return;
  }
  await call("close_game");
}

/** Tell the shell the Guide menu is drawn, so it can show the window (it waits for this,
 *  or the library behind the game would show for a frame). */
export async function overlayPainted(): Promise<void> {
  if (!isTauri()) return;
  await tick();
  // A window still hidden may not run animation frames: don't wait on them for ever.
  await new Promise((done) => {
    requestAnimationFrame(() => requestAnimationFrame(done));
    setTimeout(done, 100);
  });
  await call("overlay_painted");
}

/** URL for a local art file, or `undefined` if there is none (or no Tauri to serve it). */
export function artUrl(path: string | undefined): string | undefined {
  if (path?.startsWith("data:") || path?.startsWith("https://")) return path; // the demo's and showcase's art
  return path && isTauri() ? convertFileSrc(path) : undefined;
}

// --- Guide overlay ----------------------------------------------------------------------

export type PowerMode = "efficiency" | "balanced" | "performance";
/** `game` is the running game (`null`: it is gone, close the overlay). */
export type Overlay = { game: string | null; power_mode: PowerMode | null; disc?: string | null; minimized?: boolean; /** Seconds until the sleep timer ends, if it runs. */ sleep_in?: number | null };
export type PowerAction = "sleep" | "restart" | "shut_down";
export type AgentCommand =
  | { type: "open_launcher"; launcher: Launcher }
  | { type: "resume" }
  | { type: "close_game" }
  | { type: "ready" }
  | { type: "export_diagnostics" }
  | { type: "achievements"; game_id: string }
  | { type: "update_status" }
  | { type: "install_update" }
  | { type: "reset_settings" }
  | { type: "power"; action: PowerAction }
  | { type: "set_power_mode"; mode: PowerMode }
  | { type: "set_sleep_timer"; minutes: number | null }
  | { type: "swap_display" }
  | { type: "find_art"; game_id: string; kind: ArtKind; search?: string; title?: string }
  /** `id`: one of the offered choices; `null`: back to the generated cover. */
  | { type: "set_art"; game_id: string; kind: ArtKind; id: number | null }
  | { type: "uninstall"; game_id: string }
  | { type: "set_settings"; changes: [string, unknown][] }
  /** `null`: back to the case colour setting. */
  | { type: "set_case_color"; game_id: string; color: CaseColor | null }
  /** `disc`: of the print on the disc, not the cover. */
  | { type: "set_art_fit"; game_id: string; fit: ArtFit | null; disc?: boolean }
  /** `path`: a JSON pointer into [`Settings`], e.g. `/ui/hints`. */
  | { type: "set_setting"; path: string; value: unknown }
  // First-run setup; answered through `onSetup`.
  | { type: "setup_status" }
  | { type: "find_tvs" }
  | { type: "pair_tv"; ip: string; mac: string }
  | { type: "set_art_key"; key: string }
  | { type: "open_windows_settings"; page: "bluetooth" | "sign_in" };

const mockOverlayListeners = new Set<(overlay: Overlay) => void>();

/** Subscribe to the Guide overlay (sent by the agent on Guide during a game). */
export function onOverlay(handler: (overlay: Overlay) => void): () => void {
  mockOverlayListeners.add(handler);
  const stop = isTauri() ? follow<Overlay & Snapshot>("overlay", "overlay", handler) : () => {};
  return () => {
    mockOverlayListeners.delete(handler);
    stop();
  };
}

let mockGame = "Portal 2";
let mockPowerMode: PowerMode = "balanced";
let mockSleepIn: number | null = null;

/** Browser preview and developer mode: what Guide during a game would bring up. */
export function mockOverlay(game = mockGame): void {
  mockGame = game;
  for (const listener of mockOverlayListeners) listener({ game, power_mode: mockPowerMode, sleep_in: mockSleepIn });
}

/** Commands about games, which developer mode answers itself. */
const DEMO_COMMANDS = new Set<AgentCommand["type"]>([
  "find_art",
  "set_art",
  "set_case_color",
  "set_art_fit",
  "close_game",
  "set_power_mode",
  "set_sleep_timer",
  "uninstall",
]);

/** Showcase mode's games ask the real agent for art under this prefix, so the library is
 *  never touched; picked art comes back as `showcase_art` (core's `SHOWCASE_PREFIX`). */
const SHOWCASE = "showcase:";

export async function toAgent(msg: AgentCommand): Promise<void> {
  if (isTauri() && demo && demoKind === "showcase") {
    if (msg.type === "find_art") {
      const tile = mockGames.find((g) => g.id === msg.game_id);
      if (tile && tile.art_search !== msg.search) {
        tile.art_search = msg.search;
        mockChanged();
      }
      return call("to_agent", { msg: { ...msg, game_id: SHOWCASE + msg.game_id, title: tile?.title } });
    }
    if (msg.type === "set_art" && msg.id !== null) {
      return call("to_agent", { msg: { ...msg, game_id: SHOWCASE + msg.game_id } });
    }
  }
  if (!isTauri() || (demo && DEMO_COMMANDS.has(msg.type))) {
    console.info("agent command (demo):", msg);
    if (msg.type === "find_art") mockFindArt(msg.game_id, msg.kind, msg.search);
    if (msg.type === "set_art") mockSetArt(msg.game_id, msg.kind, msg.id);
    if (msg.type === "set_case_color") {
      const game = mockGames.find((g) => g.id === msg.game_id);
      if (game) game.case_color = msg.color ?? undefined;
      mockChanged();
    }
    if (msg.type === "uninstall") {
      const game = mockGames.find((g) => g.id === msg.game_id);
      if (game) game.installed = game.uninstall = false;
      mockChanged();
    }
    if (msg.type === "set_art_fit") {
      const game = mockGames.find((g) => g.id === msg.game_id);
      if (game) game[msg.disc ? "disc_fit" : "art_fit"] = msg.fit ?? undefined;
      mockChanged();
    }
    if (msg.type === "set_power_mode") {
      mockPowerMode = msg.mode;
      mockOverlay();
    }
    if (msg.type === "set_sleep_timer") {
      mockSleepIn = msg.minutes && msg.minutes * 60;
      mockOverlay();
    }
    if (msg.type === "set_setting") mockSetSetting(msg.path, msg.value);
    if (msg.type === "set_settings") for (const [path, value] of msg.changes) mockSetSetting(path, value);
    mockSetupCommand(msg);
    if (msg.type === "reset_settings") {
      const { language, developer_mode, showcase_mode } = mockSettings.ui;
      mockSettings.ui = { ...structuredClone(DEFAULT_SETTINGS.ui), language, developer_mode, showcase_mode };
      mockSettings.input = structuredClone(DEFAULT_SETTINGS.input);
      for (const listener of mockSettingsListeners) listener(structuredClone(mockSettings));
    }
    if (msg.type === "achievements") {
      const list = msg.game_id.startsWith("steam:") ? MOCK_ACHIEVEMENTS : [];
      setTimeout(() => mockAchievementsListeners.forEach((l) => l(msg.game_id, list)), 100);
    }
    if (msg.type === "export_diagnostics") {
      const file = String.raw`C:\Users\you\Desktop\sofa-diagnostics-2026-12-03-1405.zip`;
      setTimeout(() => mockDiagnosticsListeners.forEach((l) => l(file)), 600);
    }
    return;
  }
  await call("to_agent", { msg });
}

/** One Steam achievement (from the Steam client's cache on this PC). */
export type Achievement = {
  name: string;
  /** Empty for a hidden one not yet earned. */
  description: string;
  icon: string;
  /** Unix seconds when earned (0: no time kept); null: locked. */
  unlocked: number | null;
  hidden: boolean;
};

const MOCK_ACHIEVEMENTS: Achievement[] = [
  { name: "First steps", description: "Finish the prologue.", icon: "", unlocked: 1_729_789_602, hidden: false },
  { name: "Collector", description: "Find every relic.", icon: "", unlocked: null, hidden: false },
  { name: "Secret ending", description: "", icon: "", unlocked: null, hidden: true },
];
const mockAchievementsListeners = new Set<(game: string, list: Achievement[]) => void>();

/** Subscribe to [`achievements`] answers: a game's id and its list (empty: none cached). */
export function onAchievements(handler: (game: string, list: Achievement[]) => void): () => void {
  mockAchievementsListeners.add(handler);
  const stop = isTauri()
    ? subscribe<{ game_id: string; list: Achievement[] }>("achievements", (a) => handler(a.game_id, a.list)).stop
    : () => {};
  return () => {
    mockAchievementsListeners.delete(handler);
    stop();
  };
}

const mockDiagnosticsListeners = new Set<(file: string | null) => void>();

/** Subscribe to the answer of `export_diagnostics`: the zip's path, or `null` if it failed. */
export function onDiagnostics(handler: (file: string | null) => void): () => void {
  mockDiagnosticsListeners.add(handler);
  const stop = isTauri() ? subscribe<string | null>("diagnostics", handler).stop : () => {};
  return () => {
    mockDiagnosticsListeners.delete(handler);
    stop();
  };
}

// --- Updates ----------------------------------------------------------------------------------

/** The agent's update state: `available` is a newer version found, `busy` while it downloads,
 *  `problem` why the last try failed. */
export type UpdateState = { current: string; available?: string; busy: boolean; problem?: string };

/** Follow the update state; asks the agent for it first. */
export function onUpdate(handler: (state: UpdateState) => void): () => void {
  if (!isTauri()) {
    handler({ current: "0.1.0", available: "0.1.1", busy: false });
    return () => {};
  }
  const sub = subscribe<UpdateState>("update", handler);
  void sub.ready.then(() => toAgent({ type: "update_status" }));
  return sub.stop;
}

// --- Case editor (art) -------------------------------------------------------------------------

export type ArtKind = "grid" | "disc" | "hero" | "logo";
/** SteamGridDB choices for one game and kind; `problem` says why there are none (no key,
 *  offline). `search`: the request's; `game`: the SteamGridDB game they are for. */
export type ArtChoices = {
  game_id: string;
  kind: ArtKind;
  choices: { id: number; thumb: string }[];
  search?: string;
  game?: string;
  problem?: string;
};

// --- First-run setup ----------------------------------------------------------------------

export type FoundTv = { ip: string; mac: string; name: string };
/** The agent's answers to setup commands. */
export type SetupMessage =
  | { type: "setup_status"; art_key: boolean; logon_service: boolean }
  | { type: "tvs"; tvs: FoundTv[] }
  | { type: "tv_paired"; problem?: string }
  | { type: "art_key_saved"; problem?: string };

const mockSetupListeners = new Set<(msg: SetupMessage) => void>();

export function onSetup(handler: (msg: SetupMessage) => void): () => void {
  mockSetupListeners.add(handler);
  const stop = isTauri() ? subscribe<SetupMessage>("setup", handler).stop : () => {};
  return () => {
    mockSetupListeners.delete(handler);
    stop();
  };
}

let mockArtKey = false;

/** The preview's agent for setup: two TVs, pairing works, a key of 20+ characters is good. */
function mockSetupCommand(msg: AgentCommand): void {
  const answer = (m: SetupMessage, ms: number): void => {
    setTimeout(() => mockSetupListeners.forEach((l) => l(m)), ms);
  };
  const status = () => answer({ type: "setup_status", art_key: mockArtKey, logon_service: false }, 100);
  switch (msg.type) {
    case "setup_status":
      return status();
    case "find_tvs":
      return answer(
        {
          type: "tvs",
          tvs: [
            { ip: "192.168.1.50", mac: "AA:BB:CC:DD:EE:01", name: "Samsung 6 Series (55)" },
            { ip: "192.168.1.62", mac: "AA:BB:CC:DD:EE:02", name: "Bedroom TV" },
          ],
        },
        1500,
      );
    case "pair_tv":
      setTimeout(() => {
        mockSettings.tv = { ip: msg.ip, mac: msg.mac, off_on_sleep: true, on_on_wake: true };
        for (const listener of mockSettingsListeners) listener(structuredClone(mockSettings));
      }, 2000);
      return answer({ type: "tv_paired" }, 2000);
    case "set_art_key":
      if (msg.key.length < 20) return answer({ type: "art_key_saved", problem: "SteamGridDB did not accept this key" }, 800);
      mockArtKey = true;
      answer({ type: "art_key_saved" }, 800);
      return status();
  }
}

const mockArtListeners = new Set<(art: ArtChoices) => void>();

/** Subscribe to art-picker choices (the answer to a `find_art` command). */
export function onArt(handler: (art: ArtChoices) => void): () => void {
  mockArtListeners.add(handler);
  const real = (art: ArtChoices) => handler({ ...art, game_id: art.game_id.replace(SHOWCASE, "") });
  const stop = isTauri() ? subscribe<ArtChoices>("art", real).stop : () => {};
  return () => {
    mockArtListeners.delete(handler);
    stop();
  };
}

/** A list icon for the browser preview: a ring on a colour. */
function mockIcon(i: number): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="hsl(${i * 67} 55% 30%)"/><circle cx="32" cy="32" r="${12 + (i % 4) * 3}" fill="none" stroke="#fff" stroke-width="7"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

/** A flat SVG standing in for a SteamGridDB image in the browser preview. */
function mockThumb(kind: ArtKind, i: number): string {
  const [w, h] = kind === "grid" ? [200, 300] : kind === "disc" ? [300, 300] : kind === "hero" ? [384, 124] : [300, 100];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}"><rect width="100%" height="100%" fill="hsl(${i * 47} 45% ${kind === "logo" ? 0 : 35}%)" fill-opacity="${kind === "logo" ? 0 : 1}"/><text x="50%" y="55%" font-family="sans-serif" font-size="${h / 4}" font-weight="700" fill="#fff" text-anchor="middle">${kind} ${i + 1}</text></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

function mockFindArt(gameId: string, kind: ArtKind, search?: string): void {
  const tile = mockGames.find((g) => g.id === gameId);
  if (tile && tile.art_search !== search) {
    tile.art_search = search;
    mockChanged();
  }
  // A search finds a game unless it has "zz" in it; its art starts further round the hues.
  const game = search ? (search.includes("zz") ? undefined : search) : mockGames.find((g) => g.id === gameId)?.title;
  const from = search ? 3 : 0;
  const choices = game ? Array.from({ length: 7 }, (_, i) => ({ id: from + i + 1, thumb: mockThumb(kind, from + i) })) : [];
  setTimeout(() => {
    for (const listener of mockArtListeners) listener({ game_id: gameId, kind, choices, search, game });
  }, 400);
}

// Art the agent downloaded for a showcase game: shown from its file, like library art.
subscribe<{ game_id: string; kind: ArtKind; file: string }>("showcase_art", ({ game_id, kind, file }) => {
  const game = showcaseGames.find((g) => SHOWCASE + g.id === game_id);
  if (!game) return;
  game[kind] = file;
  if (demo && demoKind === "showcase") mockChanged();
});

function mockSetArt(gameId: string, kind: ArtKind, id: number | null): void {
  const game = mockGames.find((g) => g.id === gameId);
  if (game) game[kind] = id === null ? undefined : mockThumb(kind, id - 1);
  mockChanged();
}
