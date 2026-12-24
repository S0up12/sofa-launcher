// Tile-by-tile focus movement for the launcher grid (console selector style).
import type { Key } from "./nl";

/** Navigation input forwarded by sofa-agent (`sofa_core::ipc::Nav`, snake_case). */
export type Nav =
  | "up"
  | "down"
  | "left"
  | "right"
  | "accept"
  | "back"
  | "menu"
  | "guide"
  | "view"
  | "right_shoulder"
  | "left_shoulder"
  | "west"
  | "layout"
  | "art"
  | "settings"
  | "search"
  | "installed";

/**
 * New focus index after a directional `nav` in a grid of `count` tiles laid out
 * `columns` per row. Moves stop at the edges; Down from the second-to-last row lands on
 * the last tile when the row below is shorter. Non-directional input keeps the index.
 */
export function moveFocus(index: number, nav: Nav, count: number, columns: number): number {
  if (count <= 0) return 0;
  const col = index % columns;
  switch (nav) {
    case "left":
      return col > 0 ? index - 1 : index;
    case "right":
      return col < columns - 1 && index + 1 < count ? index + 1 : index;
    case "up":
      return index - columns >= 0 ? index - columns : index;
    case "down": {
      const lastRow = Math.floor((count - 1) / columns);
      if (Math.floor(index / columns) >= lastRow) return index;
      return Math.min(index + columns, count - 1);
    }
    default:
      return index;
  }
}

let lastPointer = { x: -1, y: -1 };
/** The mouse really moved: Chromium also sends mousemove when content (a list scrolling
 *  to the selection) shifts under a still cursor, which must not move the selection. */
export function pointerMoved(e: MouseEvent): boolean {
  if (e.screenX === lastPointer.x && e.screenY === lastPointer.y) return false;
  lastPointer = { x: e.screenX, y: e.screenY };
  return true;
}

/** Carousel layouts, cycled with L3 (`layout`). */
export const STAGE_LAYOUTS = ["coverflow", "shelf", "wall", "spotlight"] as const;
export type StageLayout = (typeof STAGE_LAYOUTS)[number];
/** Rows: one under the other, by what is in them (`libraryLines`, `rowsGrid` in stage.ts).
 *  Desktop: a game list beside a flat wall that scrolls up and down (`flatGrid`). */
export const LAYOUTS = [...STAGE_LAYOUTS, "rows", "desktop"] as const;
export type Layout = (typeof LAYOUTS)[number];
export const LAYOUT_LABEL: Record<Layout, Key> = {
  coverflow: "Coverflow",
  shelf: "Shelf",
  wall: "Wall",
  spotlight: "Spotlight",
  rows: "Rows",
  desktop: "Desktop",
};

/** The layouts to switch between. The start layout is always one, so there is never none. */
export function layoutsOn(ui: { default_layout: Layout; hidden_layouts: Layout[] }): Layout[] {
  return LAYOUTS.filter((l) => l === ui.default_layout || !ui.hidden_layouts.includes(l));
}

/** The wall fills columns top to bottom, this many cases high. */
export const WALL_ROWS = 3;

/**
 * The still wall (middle column `col`) moved a column: the focus goes along, so the same
 * spot stays in front. `undefined` at the end.
 */
export function shiftedWall(
  focused: number,
  col: number,
  dir: 1 | -1,
  count: number,
): { col: number; focused: number } | undefined {
  // Clamped, not just checked: `col` can be past the end once the library shrank.
  const next = Math.max(0, Math.min(Math.floor((count - 1) / WALL_ROWS), col + dir));
  if (next === col) return undefined;
  return { col: next, focused: Math.max(0, Math.min(count - 1, focused + dir * WALL_ROWS)) };
}

/** The flat wall's first row in view, of `count` cases with `rows` whole rows on screen. */
export function lastTop(count: number, cols: number, rows: number): number {
  return Math.max(0, Math.ceil(count / cols) - rows);
}

/**
 * The flat wall (first row in view `top`) scrolled a row: the focus goes along, so the same
 * spot stays in front. `undefined` at the end.
 */
export function scrolledWall(
  focused: number,
  top: number,
  dir: 1 | -1,
  count: number,
  cols: number,
  rows: number,
): { top: number; focused: number } | undefined {
  const next = Math.max(0, Math.min(lastTop(count, cols, rows), top + dir));
  if (next === top) return undefined;
  return { top: next, focused: Math.max(0, Math.min(count - 1, focused + (next - top) * cols)) };
}

/**
 * `top` moved just enough to have the focused row among the `rows` from it, and no further
 * than the end.
 */
export function topFor(focused: number, top: number, count: number, cols: number, rows: number, seen = rows): number {
  const row = Math.floor(focused / cols);
  return Math.max(0, Math.min(lastTop(count, cols, rows), row, Math.max(top, row - seen + 1)));
}

/** A case in the Rows layout: which row, and which case in it. */
export type Spot = { line: number; col: number };

/**
 * `spot` moved in rows of `sizes` cases, each scrolled to its own `starts`. Up and down go to
 * the case on the same place on screen (a shorter row: its last one); all edges stop.
 */
export function moveInRows({ line, col }: Spot, nav: Nav, sizes: number[], starts: number[]): Spot {
  if (nav === "left" || nav === "right") return { line, col: moveFocus(col, nav, sizes[line], sizes[line]) };
  const to = moveFocus(line, nav, sizes.length, 1);
  if (to === line) return { line, col };
  return { line: to, col: Math.max(0, Math.min(sizes[to] - 1, starts[to] + col - starts[line])) };
}

/**
 * A mouse or finger drag over the cases, in whole steps. `started` from the first real
 * movement on: its release is then no click, however short the drag.
 */
export class Drag {
  static readonly SLOP = 8;
  started = false;
  private from: number;
  private readonly step: number;
  /** `step`: pixels per step. */
  constructor(from: number, step: number) {
    this.from = from;
    this.step = step;
  }
  /** Steps since the last call: + to the next cases (dragged left, or up), - back. */
  to(x: number): number {
    if (Math.abs(x - this.from) >= Drag.SLOP) this.started = true;
    const n = Math.trunc((this.from - x) / this.step);
    this.from -= n * this.step;
    return n;
  }
}

const TRANSPOSE: Partial<Record<Nav, Nav>> = { up: "left", down: "right", left: "up", right: "down" };

/** Spotlight goes round from this many games on; fewer would mostly show the same ones again. */
const LOOP_MIN = 5;
export const loops = (count: number) => count >= LOOP_MIN;

/** Rounds of the loop (+1, 0 or -1) a move from game `from` to `to` adds, the short way. */
export function lapsTo(from: number, to: number, count: number): number {
  if (!loops(count) || Math.abs(to - from) <= count / 2) return 0;
  return to < from ? 1 : -1;
}

/**
 * Spotlight's strip: the games from `back` before the focus to `ahead` past it (`d` from it),
 * going round. With few games one shows more than once, so each has the `lap` it is in.
 */
export function strip(focused: number, lap: number, count: number, back: number, ahead: number) {
  const slots: { index: number; lap: number; d: number }[] = [];
  for (let d = -back; d <= ahead; d++) {
    const i = focused + d;
    const round = Math.floor(i / count);
    if (round === 0 || loops(count)) slots.push({ index: i - round * count, lap: lap + round, d });
  }
  return slots;
}

/**
 * New focus index in a carousel `layout`: coverflow, shelf and spotlight are one row (Left/Right),
 * spotlight's going round; the wall is columns of WALL_ROWS, i.e. a transposed grid.
 */
export function moveInLayout(index: number, nav: Nav, count: number, layout: StageLayout): number {
  if (layout === "wall") return moveFocus(index, TRANSPOSE[nav] ?? nav, count, WALL_ROWS);
  if (layout === "spotlight" && loops(count)) {
    if (nav === "left") return (index + count - 1) % count;
    if (nav === "right") return (index + 1) % count;
  }
  return moveFocus(index, nav, count, count);
}
