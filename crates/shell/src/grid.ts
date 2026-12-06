// Tile-by-tile focus movement for the launcher grid (console selector style).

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
export const LAYOUTS = ["coverflow", "shelf", "wall"] as const;
export type Layout = (typeof LAYOUTS)[number];
export const LAYOUT_LABEL: Record<Layout, string> = { coverflow: "Coverflow", shelf: "Shelf", wall: "Wall" };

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

/**
 * A mouse or finger drag over the cases, in whole steps. `started` from the first real
 * movement on: its release is then no click, however short the drag.
 */
export class Drag {
  static readonly SLOP = 8;
  started = false;
  constructor(
    private from: number,
    /** Pixels per step. */
    private readonly step: number,
  ) {}
  /** Steps since the last call: + to the next cases (dragged left), - back. */
  to(x: number): number {
    if (Math.abs(x - this.from) >= Drag.SLOP) this.started = true;
    const n = Math.trunc((this.from - x) / this.step);
    this.from -= n * this.step;
    return n;
  }
}

const TRANSPOSE: Partial<Record<Nav, Nav>> = { up: "left", down: "right", left: "up", right: "down" };

/**
 * New focus index in a carousel `layout`: coverflow and shelf are one row (Left/Right);
 * the wall is columns of WALL_ROWS, i.e. a transposed grid.
 */
export function moveInLayout(index: number, nav: Nav, count: number, layout: Layout): number {
  if (layout === "wall") return moveFocus(index, TRANSPOSE[nav] ?? nav, count, WALL_ROWS);
  return moveFocus(index, nav, count, count);
}
