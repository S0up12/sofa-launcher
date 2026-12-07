// Library data as sent by sofa-agent (`sofa_core::library::GameTile`) and display order.

export type Source =
  | "steam"
  | "epic"
  | "gog"
  | "rockstar"
  | "ea"
  | "ubisoft"
  | "battlenet"
  | "xbox"
  | "folder"
  | "manual";

/** Case plastic: the platform's colour, or one for all. */
/** A named colour, or any colour from the case editor (`[r, g, b]`). */
export type CaseColor = "platform" | "black" | "blue" | "green" | "red" | Rgb;
export type Rgb = [number, number, number];

/** One tile. Optional fields are left out by the agent when empty/false. */
export type GameTile = {
  id: string;
  title: string;
  source: Source;
  installed: boolean;
  update_pending?: boolean;
  /** The store or Windows can uninstall it (asked for with `uninstall`). */
  uninstall?: boolean;
  favorite?: boolean;
  /** Hidden by the user: shown only in the "hidden games" view. */
  hidden?: boolean;
  /** The game reads the real controller: no virtual Xbox pad. */
  direct_pad?: boolean;
  /** The user picked the controller; otherwise it was set from the game's looked-up support. */
  pad_manual?: boolean;
  /** Unix seconds of the last launch. */
  last_played?: number;
  /** Seconds played. */
  playtime_secs?: number;
  /** Local path of the portrait art. */
  grid?: string;
  /** Local path of the wide background art. */
  hero?: string;
  /** Local path of the transparent title logo. */
  logo?: string;
  /** Local path of the disc's own print; none prints the cover. */
  disc?: string;
  /** The user's placement of the disc's print. */
  disc_fit?: ArtFit;
  /** Local path of the square list icon. */
  icon?: string;
  /** The user's case colour for this game; none follows the setting. */
  case_color?: CaseColor;
  /** The user's placement of the cover under the case header; without the header it fills. */
  art_fit?: ArtFit;
  /** The case editor's saved SteamGridDB search; none: the automatic match. */
  art_search?: string;
  /** Store blurb and facts for the details view; none when unknown. */
  about?: About;
};

export type About = {
  summary?: string;
  developer?: string;
  released?: string;
  genres?: string[];
  /** DASH manifest of the store's main trailer. */
  trailer?: string;
  /** The store's screenshots, full size. */
  screenshots?: string[];
};

/** Cover placement: `zoom` in percent of the whole image just fitting the window; `x`, `y`
 *  the image centre's offset from the window centre, per mille of its width / height. */
export type ArtFit = { zoom: number; x: number; y: number };

const collator = new Intl.Collator(undefined, { sensitivity: "base", numeric: true });

/** Games that get sofa's virtual Xbox pad unless set to direct (Steam has Steam Input). */
export function hasPadChoice(tile: GameTile | undefined): tile is GameTile {
  return tile !== undefined && tile.source !== "steam";
}

/** Grid orders / views, cycled with LB. */
export const VIEWS = ["recent", "title", "played", "favorites"] as const;
export type View = (typeof VIEWS)[number];
export const VIEW_LABEL: Record<View, string> = {
  recent: "Recent",
  title: "A–Z",
  played: "Most played",
  favorites: "Favourites",
};

const byTitle = (a: GameTile, b: GameTile) => collator.compare(a.title, b.title) || a.id.localeCompare(b.id);

/** Installed first, then the view's order (recent: last played; played: playtime), then title. */
export function compareTiles(a: GameTile, b: GameTile, view: View = "recent"): number {
  if (a.installed !== b.installed) return a.installed ? -1 : 1;
  const key = (t: GameTile) => (view === "played" ? (t.playtime_secs ?? 0) : view === "title" ? 0 : (t.last_played ?? 0));
  return key(b) - key(a) || byTitle(a, b);
}

/** The tiles to show, sorted: hidden games only when `showHidden` is on (then every view lists them all). */
export function shownTiles(games: readonly GameTile[], showHidden: boolean, view: View = "recent"): GameTile[] {
  const shown = showHidden ? games : games.filter((g) => !g.hidden && (view !== "favorites" || g.favorite));
  return [...shown].sort((a, b) => compareTiles(a, b, view));
}

/** Lowercase, no accents, words split on anything but letters and digits. */
const normalize = (s: string) =>
  s
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();

/** Tiles whose title holds every word of `query`, or whose word initials start with it ("gta"). */
export function searchTiles(tiles: GameTile[], query: string): GameTile[] {
  const q = normalize(query);
  if (!q) return tiles;
  const words = q.split(" ");
  const squashed = q.replaceAll(" ", "");
  return tiles.filter((t) => {
    const title = normalize(t.title);
    if (words.every((w) => title.includes(w))) return true;
    return squashed.length > 1 && title.split(" ").map((w) => w[0]).join("").startsWith(squashed);
  });
}

/** "3 h 20 min played" style label; empty under a minute. */
export function playtimeLabel(secs: number | undefined): string {
  const min = Math.floor((secs ?? 0) / 60);
  if (min < 1) return "";
  const h = Math.floor(min / 60);
  return h > 0 ? `${h} h ${min % 60} min played` : `${min} min played`;
}

/** Plastic colour per case colour choice ("platform" depends on the game). */
export const CASE_COLOR: Record<Exclude<CaseColor, "platform" | Rgb>, string> = {
  black: "#08090b",
  blue: "#004be0",
  green: "#107c10",
  red: "#e60012",
};

/** Install hands the game to its store's install dialog (the agent asks Steam and Epic). */
export const canInstall = (t: GameTile) => t.installed || t.source === "steam" || t.source === "epic";

/** A case colour as `#rrggbb` (the stage's and CSS's). */
export function caseHex(c: Exclude<CaseColor, "platform">): string {
  return typeof c === "string" ? CASE_COLOR[c] : `#${c.map((v) => v.toString(16).padStart(2, "0")).join("")}`;
}

/** The plastic of a game's case: its own colour, else the setting's. */
export function shellHex(t: GameTile, setting: CaseColor): string {
  const c = t.case_color ?? setting;
  if (c !== "platform") return caseHex(c);
  return t.source === "xbox" ? CASE_COLOR.green : CASE_COLOR.black;
}

export function hexRgb(hex: string): Rgb {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** Hue 0-359, saturation and lightness 0-100. */
export function hslRgb([h, s, l]: Rgb): Rgb {
  const a = (s / 100) * Math.min(l / 100, 1 - l / 100);
  const f = (n: number) => {
    const k = (n + h / 30) % 12;
    return Math.round(255 * (l / 100 - a * Math.max(-1, Math.min(k - 3, 9 - k, 1))));
  };
  return [f(0), f(8), f(4)];
}

export function rgbHsl([r, g, b]: Rgb): Rgb {
  const [R, G, B] = [r / 255, g / 255, b / 255];
  const max = Math.max(R, G, B);
  const d = max - Math.min(R, G, B);
  const l = max - d / 2;
  const s = d === 0 ? 0 : d / (1 - Math.abs(2 * l - 1));
  const h = d === 0 ? 0 : max === R ? ((G - B) / d) % 6 : max === G ? (B - R) / d + 2 : (R - G) / d + 4;
  return [Math.round((h * 60 + 360) % 360), Math.round(s * 100), Math.round(l * 100)];
}

/** Stable hue (0-359) for a tile's generated gradient. */
export function tileHue(id: string): number {
  let hash = 0;
  for (let i = 0; i < id.length; i++) hash = (hash * 31 + id.charCodeAt(i)) >>> 0;
  return hash % 360;
}

/** A store's name as shown (own folders and manual entries read "PC"). */
export const SOURCE_LABEL: Record<Source, string> = {
  steam: "Steam",
  epic: "Epic",
  gog: "GOG",
  rockstar: "Rockstar",
  ea: "EA",
  ubisoft: "Ubisoft",
  battlenet: "Battle.net",
  xbox: "Xbox",
  folder: "PC",
  manual: "PC",
};

/** Most games in the banner over the rows. */
const FEATURED_MAX = 5;

/**
 * The games for the banner over the rows: the last played, then favourites, games not played
 * yet and others in turn. Installed ones with background art; those with a trailer go first,
 * and the rest of the order changes with `day`.
 */
export function featuredTiles(tiles: GameTile[], day: number): GameTile[] {
  const able = tiles.filter((t) => t.installed && !t.hidden && t.hero);
  const last = able.reduce<GameTile | undefined>(
    (a, t) => ((t.last_played ?? 0) > (a?.last_played ?? 0) ? t : a),
    undefined,
  );
  // 359 is prime: every day another order.
  const rank = (t: GameTile) => (t.about?.trailer ? 0 : 1000) + ((tileHue(t.id) * ((day % 358) + 1)) % 359);
  const rest = able.filter((t) => t !== last).sort((a, b) => rank(a) - rank(b) || a.id.localeCompare(b.id));
  const groups = (["Favourite", "Not played yet", "Play again"] as const).map((why) =>
    rest.filter((t) => featuredWhy(t) === why),
  );
  const mixed = rest.flatMap((_, i) => groups.flatMap((g) => g.slice(i, i + 1)));
  return [...(last ? [last] : []), ...mixed].slice(0, FEATURED_MAX);
}

/** Why a game is in the banner (the last played one says so itself). */
export function featuredWhy(t: GameTile): "Favourite" | "Not played yet" | "Play again" {
  return t.favorite ? "Favourite" : t.last_played || t.playtime_secs ? "Play again" : "Not played yet";
}

/** Id of the banner among the rows: always the first. */
export const FEATURED = "featured";

/** A row of the Rows layout. `extra`: its games are in their store's row too. */
export type Line = { id: string; name: string; tiles: GameTile[]; extra?: boolean };

/** Most games under Continue playing. */
const RECENT_MAX = 12;

/**
 * `tiles` as rows: the last played, the favourites and one per store (own folders and manual
 * entries are both "PC"), in the order of `tiles`; no empty ones. Every game is in exactly one
 * store row, the last it is in. `storesOnly`: for a search or a list of favourites.
 */
export function libraryLines(tiles: GameTile[], storesOnly: boolean): Line[] {
  const recent = tiles
    .filter((t) => t.installed && t.last_played)
    .sort((a, b) => b.last_played! - a.last_played!)
    .slice(0, RECENT_MAX);
  const extras: Line[] = storesOnly
    ? []
    : [
        { id: "recent", name: "Continue playing", tiles: recent, extra: true },
        { id: "favorites", name: "Favourites", tiles: tiles.filter((t) => t.favorite), extra: true },
      ];
  const stores = [...new Set(Object.values(SOURCE_LABEL))].map(
    (name): Line => ({ id: name, name, tiles: tiles.filter((t) => SOURCE_LABEL[t.source] === name) }),
  );
  return [...extras, ...stores].filter((l) => l.tiles.length > 0);
}

/** A game's case in `line`. In its store's row it is the same case as in the other layouts. */
export const caseKey = (line: Line, tile: GameTile) => (line.extra ? `${line.id}/${tile.id}` : tile.id);

/** Where game `id` is: in row `lineId`, or else in its store's. */
export function spotOf(lines: Line[], lineId: string, id: string | undefined): { line: number; col: number } {
  const has = (l: Line) => l.tiles.some((t) => t.id === id);
  const own = lines.findIndex((l) => l.id === lineId && has(l));
  const line = own >= 0 ? own : Math.max(0, lines.map(has).lastIndexOf(true));
  return { line, col: Math.max(0, lines[line]?.tiles.findIndex((t) => t.id === id) ?? 0) };
}
