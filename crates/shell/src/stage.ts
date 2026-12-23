// The carousel's 3D stage: every game is a real case (three.js) built after a PS5 case: an
// insert with a coloured frame round the cover, a tray with the disc hub
// behind a lid on the spine, a thumb recess in the opening edge, image-based lighting and
// floor reflections. Launching opens the lid a little, slides the disc out and stands it in
// front of the case, spinning. World units are vh with y up. The camera reproduces the CSS
// scene the overlays were laid out for: perspective 150vh from 50% / 40% of the stage, cases
// standing on the --floor line.
import * as THREE from "three";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
import { WALL_ROWS, type StageLayout } from "./grid";
import type { ArtFit } from "./library";

/** The front insert in px (the PS5 template's rims, narrowed so the cover window is 2:3 like
 *  SteamGridDB grids), and the case in vh: 50 tall. */
const FW = 657;
const FH = 1012;
/** Shifts the template's right-rim columns (measured on its 790 px width). */
const RX = FW - 790;
const H = 50;
const W = (H * FW) / FH;
/** Insert px per vh. */
const U = FH / H;
/** Depth, lid thickness, spine width; the tray is the rest of the depth. */
const D = 2.6;
const LID = 0.4;
const SP = 0.25;
const SPW = D - LID;
/** The cover window in the insert, and the height of the optional header over its top. */
const ART = { x: 0, y: 28, w: FW - 20, h: 956 };
const HEAD_H = 104;
/** The disc just fits the tray. */
const DISC_R = (W - SP) / 2 - 0.8;
/** The thumb recess in the middle of the opening edge, vh: depth, half height, ramp. */
const NOTCH = { depth: 0.55, half: 0.19 * H, ramp: 1.6 };
/** The seam groove round the top, bottom and opening edge, mid-depth, vh: half width, depth. */
const SEAM = { half: 0.08, depth: 0.14 };
/** Launch sequence, s: lid opens a little, disc slides out and stands in front. */
const OPEN_S = 1.6;
const LID_OPEN = 15;
/** A new case starts this much lower (vh) and smaller. */
const ENTER_RISE = 3;
const ENTER_SCALE = 0.94;
/** Seconds between cases coming in, and the most the last one waits. */
const ENTER_STEP = 0.03;
const ENTER_SPREAD = 0.21;
/** Turns per second of the standing disc. */
const SPIN = 1.5;
/** Where the standing disc rests (case coordinates), leaning back a little. */
const REST = { x: W / 2 - 0.2 * DISC_R, z: D / 2 + 3, lean: 8 };
const GOLD = "#d9b866";
const RAD = Math.PI / 180;

/** Cases kept on each side of the focus; the outermost slot is transparent. */
const COVER_SPAN = 9;
const SHELF_SPAN = 11;
const WALL_SPAN = 6;
const WALL_SCALE = 17.5 / 50;
const WALL_GAP = 1.5;
const WALL_RADIUS = 120;
/** Radians between wall columns on the cylinder. */
const WALL_STEP = (W * WALL_SCALE + WALL_GAP) / WALL_RADIUS;
/** Spotlight, in vh: the large case's middle from the screen's (its spot in the strip stays
 *  open under it), and the strip's covers, the gap between them and their foot under the floor
 *  line. `back` and `ahead`: covers either side of it, enough for a 21:9 screen. */
const SPOT = { x: -44, caseH: 16, gap: 1.8, foot: 21, back: 7, ahead: 14 };
/** Degrees of turn per percent of right stick: 25° at full tilt. */
const TILT = 0.25;

/** `straight`: seen from right in front wherever it stands, so it shows no side (see `animate`). */
export type Place = {
  x: number;
  y: number;
  z: number;
  ry: number;
  s: number;
  opacity: number;
  reflect: boolean;
  straight?: boolean;
};

/** The case being launched: case and standing disc centred on the stage, the spine showing. */
const PLAY: Place = {
  x: -((REST.x + DISC_R - W / 2) / 2) * 0.92,
  y: 0,
  z: 10,
  ry: 8 * RAD,
  s: 0.92,
  opacity: 1,
  reflect: true,
};

/** The case whose details are open: alone on the left, its centre at this share of the
 *  width (the details panel sits beside it, see Carousel); x is set by `measure`. */
const DETAILS: Place = { x: 0, y: 0, z: 10, ry: 14 * RAD, s: 0.92, opacity: 1, reflect: true };
const DETAILS_AT = 0.24;

/** Where case `i` stands (bottom centre, on the floor line) for this layout and focus.
 *  The wall turns to `anchor`'s column (the focus's with a pad; with the mouse it stays
 *  put and the focus only comes forward). */
export function place(i: number, focused: number, layout: StageLayout, anchor = focused): Place {
  const d = i - focused;
  const sg = Math.sign(d);
  const n = Math.abs(d);
  if (layout === "wall") {
    const dc = Math.floor(i / WALL_ROWS) - Math.floor(anchor / WALL_ROWS);
    const row = i % WALL_ROWS;
    // The bottom row stands 4vh below the floor line so the top row clears the header.
    const y = (WALL_ROWS - 1 - row) * (H * WALL_SCALE + WALL_GAP) - 4;
    const a = -dc * WALL_STEP;
    const r = (d === 0 ? 9 : 0) - WALL_RADIUS;
    return {
      x: r * Math.sin(a),
      y,
      z: WALL_RADIUS + r * Math.cos(a),
      ry: a,
      s: WALL_SCALE * (d === 0 ? 1.22 : 1),
      opacity: Math.abs(dc) >= WALL_SPAN ? 0 : 1,
      reflect: row === WALL_ROWS - 1,
    };
  }
  if (layout === "shelf") {
    if (d === 0) return { x: -48, y: 0, z: 6, ry: 16 * RAD, s: 1.04, opacity: 1, reflect: true };
    if (d < 0) return { x: -95, y: 0, z: -30, ry: 30 * RAD, s: 0.8, opacity: 0, reflect: true };
    return {
      x: -12 + (d - 1) * 12.5,
      y: 0,
      z: -12 - (d - 1) * 8,
      ry: -40 * RAD,
      s: 0.8,
      opacity: d >= SHELF_SPAN ? 0 : 1,
      reflect: true,
    };
  }
  if (layout === "spotlight") {
    // No reflection: it would lie over the strip.
    if (d === 0) return { x: SPOT.x, y: 0, z: 6, ry: 12 * RAD, s: 0.92, opacity: 1, reflect: false };
    const s = SPOT.caseH / H;
    return {
      x: SPOT.x + d * (W * s + SPOT.gap),
      y: -SPOT.foot,
      z: 0,
      ry: 0,
      s,
      straight: true,
      opacity: d <= -SPOT.back || d >= SPOT.ahead ? 0 : 1,
      reflect: false,
    };
  }
  const k = 0.92;
  if (d === 0) return { x: 0, y: 0, z: 10, ry: 0, s: k, opacity: 1, reflect: true };
  return {
    x: sg * W * k * (0.9 + (n - 1) * 0.3),
    y: 0,
    z: -14,
    ry: -sg * 62 * RAD,
    s: k,
    opacity: n >= COVER_SPAN ? 0 : 1,
    reflect: true,
  };
}

/** Indices [lo, hi) that have a case on stage (the wall's around `anchor`). */
export function span(focused: number, layout: StageLayout, anchor = focused): [number, number] {
  if (layout === "wall") {
    const col = Math.floor(anchor / WALL_ROWS);
    return [Math.max(0, (col - WALL_SPAN) * WALL_ROWS), (col + WALL_SPAN + 1) * WALL_ROWS];
  }
  if (layout === "spotlight") return [Math.max(0, focused - SPOT.back), focused + SPOT.ahead + 1];
  const back = layout === "shelf" ? 1 : COVER_SPAN;
  return [Math.max(0, focused - back), focused + (layout === "shelf" ? SHELF_SPAN : COVER_SPAN) + 1];
}

/** The flat wall (Desktop) between the header and the title bar, and its floor line (as
 *  `.desktop` in Carousel), in vh from the top; the narrowest case, the most per row (a wider
 *  window gets larger cases) and the gaps, in vh. */
const FLAT = { top: 15, bottom: 88, floor: 73, minW: 11.6, maxCols: 8, gapX: 2, gapY: 2.6 };
/** The focused case stands this far forward, clear of its neighbours, and this much larger. */
const FLAT_POP = { z: 6, s: 1.1 };

/** The flat wall for a window, in vh: the game list's width and where the wall starts beside
 *  it, the case size, and the whole rows in view (a part of the next one shows under them). */
export type Flat = {
  list: number;
  left: number;
  cols: number;
  rows: number;
  colStep: number;
  rowStep: number;
  caseH: number;
  /** The window's width. */
  width: number;
};

/** As many cases per row as fit (at most `maxCols`), filling the width left of the list. `width` in vh. */
export function flatGrid(width: number): Flat {
  const margin = 0.05 * width; // the safe area, as the header
  const list = Math.max(26, Math.min(38, 0.19 * width));
  const left = margin + list + 3;
  const room = width - margin - left + FLAT.gapX;
  const cols = Math.min(FLAT.maxCols, Math.max(2, Math.floor(room / (FLAT.minW + FLAT.gapX))));
  const colStep = room / cols;
  const caseH = ((colStep - FLAT.gapX) * H) / W;
  const rowStep = caseH + FLAT.gapY;
  const rows = Math.max(1, Math.floor((FLAT.bottom - FLAT.top + FLAT.gapY) / rowStep));
  return { list, left, cols, rows, colStep, rowStep, caseH, width };
}

/** Where case `i` stands on the flat wall scrolled to row `top`. */
export function placeFlat(i: number, focused: number, top: number, g: Flat): Place {
  const row = Math.floor(i / g.cols) - top;
  return placeStraight(
    i === focused,
    g.left + (i % g.cols) * g.colStep + (g.colStep - FLAT.gapX) / 2 - g.width / 2,
    FLAT.top + row * g.rowStep + g.caseH / 2,
    g.caseH,
    // A row either side is ready, unseen, for the next step.
    row >= 0 && row <= g.rows,
  );
}

/** A case seen from right in front: its middle at `x` from the screen's, `middle` from the top. */
function placeStraight(on: boolean, x: number, middle: number, caseH: number, seen: boolean): Place {
  const pop = on ? FLAT_POP.s : 1;
  // Nearer the eye (150 away) a case looks larger: undone, so `pop` is what it grows.
  const z = on ? FLAT_POP.z : 0;
  const h = caseH * pop * ((150 - z) / 150);
  return {
    x,
    y: FLAT.floor - middle - h / 2,
    z,
    ry: 0,
    s: h / H,
    straight: true,
    opacity: seen ? 1 : 0,
    reflect: false,
  };
}

/** As `span`, for the flat wall. */
export function spanFlat(top: number, g: Flat): [number, number] {
  return [Math.max(0, (top - 1) * g.cols), (top + g.rows + 2) * g.cols];
}

/** The Rows layout, in vh: the first row's name from the top, the cases under it, the next
 *  row, and the whole rows in view (the name and a part of the next one show under them). */
export const ROWS = { top: 14, head: 4.5, caseH: 25, step: 32, seen: 2, gapX: 2 };

/** The rows for a window, in vh: the whole cases in view per row (a part of the next one shows
 *  in the margin either side), from `left`. */
export type RowsGrid = { left: number; cols: number; colStep: number; width: number };

/** `width` in vh. */
export function rowsGrid(width: number): RowsGrid {
  const left = 0.05 * width; // the safe area, as the header
  const caseW = (ROWS.caseH * W) / H;
  const room = width - 2 * left + ROWS.gapX;
  const cols = Math.max(1, Math.floor(room / (caseW + ROWS.gapX)));
  return { left, cols, colStep: room / cols, width };
}

/** With the banner up, the first row under it is this many rows further down. */
export const ROWS_LOW = 62 / ROWS.step;

/** The banner's game has its case ready, unseen, for its details and the start. */
export const FEATURED_PLACE: Place = { x: 0, y: 0, z: -14, ry: 0, s: 0.8, opacity: 0, reflect: true };

/** Where a case stands, `row` rows under the first in view and `col` cases from its row's first. */
export function placeRows(row: number, col: number, on: boolean, g: RowsGrid): Place {
  return placeStraight(
    on,
    g.left + col * g.colStep + (ROWS.caseH * W) / H / 2 - g.width / 2,
    ROWS.top + row * ROWS.step + ROWS.head + ROWS.caseH / 2,
    ROWS.caseH,
    row >= 0 && row <= ROWS.seen,
  );
}

/** What is printed on a case. */
export type Look = {
  title: string;
  store: string;
  hue: number;
  /** Cover image URL; none draws the generated cover. */
  art?: string;
  /** Art path, reported back when the image fails. */
  artPath?: string;
  /** Where the art sits in the window; none: filling it. */
  fit?: ArtFit;
  /** The disc's own print (image URL; none: the cover), and where it sits on the disc. */
  disc?: string;
  discFit?: ArtFit;
  /** The white band with the wordmark over the top of the cover. */
  header: boolean;
  fav: boolean;
  /** Plastic and frame colour (favourites are gold). */
  shell: string;
  dim: boolean;
  hidden: boolean;
  update: boolean;
  installed: boolean;
};

/** What a disc's print depends on besides its picture. */
export type DiscLook = Pick<Look, "hue" | "fav" | "shell" | "discFit">;

export type Item = { key: string; look: Look; place: Place; focused: boolean };
export type Options = {
  backlight: boolean;
  reflections: boolean;
  /** Cases jump instead of gliding, and do not tilt. */
  still: boolean;
  /** At launch the lid opens and the disc slides out and spins (default on). */
  disc?: boolean;
  /** The light sweeping across the focused case (default on). */
  glint?: boolean;
  /** Key of the game whose details are open: only its case stays, at the left. */
  selected?: string;
  /** Key of the game being launched: its case opens and the disc spins. */
  playing?: string;
  /** `playing`'s disc was already out (a shell started again mid-game): no launch sequence,
   *  it stands there spinning. */
  restored?: boolean;
  /** Nothing to draw (a game in front, or the Guide menu over it): no frames, everything
   *  stays as it is until woken. */
  asleep?: boolean;
};

/** One animated value: springs (with a little overshoot) or eases toward `to`. */
class Ch {
  vel = 0;
  to: number;
  constructor(public v: number) {
    this.to = v;
  }
  snap() {
    this.v = this.to;
    this.vel = 0;
  }
  get done() {
    return Math.abs(this.v - this.to) < 1e-3 && Math.abs(this.vel) < 1e-3;
  }
}

/** The glint sweeps the focused case in the last quarter of every 7 s. */
const GLINT_EVERY = 7000;
const GLINT_START = 0.75 * GLINT_EVERY;

// Spring: settles in ~0.4s with ~3% overshoot, like the old cubic-bezier(0.2, 1.15, ...).
const OMEGA = 14;
const ZETA = 0.75;

/** A case's parts: the tray, the spine, and the lid that turns to open. */
type Hinge = {
  root: THREE.Group;
  /** Pivots on the front edge of the spine. */
  lid: THREE.Group;
  lidMesh: THREE.Mesh;
  tray: THREE.Mesh;
  meshes: THREE.Mesh[];
};

type Case = {
  key: string;
  sig: string;
  /** Transforms still to apply (targets changed, or snapped). */
  pending: boolean;
  /** Printed for its current game: hidden until then. */
  painted: boolean;
  /** The `sig` its print and its backlight show. */
  printed?: string;
  lit?: string;
  /** Seconds before a new case starts to come in (it also waits for its print). */
  wait: number;
  look?: Look;
  img?: HTMLImageElement;
  root: THREE.Group;
  tilt: THREE.Group;
  body: Hinge;
  mirror: THREE.Group;
  mirrorTilt: THREE.Group;
  ghost: Hinge;
  glow: THREE.Mesh;
  spineCanvas: HTMLCanvasElement;
  glowCanvas: HTMLCanvasElement;
  textures: THREE.CanvasTexture[];
  frontMat: THREE.MeshBasicMaterial;
  frontR: THREE.MeshBasicMaterial;
  /** Tinted by the case colour. */
  plastics: THREE.MeshStandardMaterial[];
  /** The seam groove: the case colour, darker and matte. */
  seams: THREE.MeshStandardMaterial[];
  mats: THREE.Material[];
  glowMat: THREE.MeshBasicMaterial;
  /** Its carousel slot (it stays at PLAY while its disc is out). */
  home: Place;
  /** Springs: position, turn, scale. */
  x: Ch;
  y: Ch;
  z: Ch;
  ry: Ch;
  s: Ch;
  /** Eased: how far it is seen `straight`, fade, darkening when unfocused, backlight, stick tilt. `open` runs the launch
   *  sequence at a steady pace (0 closed, 1 disc standing in front). */
  straight: Ch;
  op: Ch;
  dark: Ch;
  glowOp: Ch;
  tx: Ch;
  ty: Ch;
  open: Ch;
};

/** The tilt highlight: a radial blob this many vh across. */
const SHEEN = 40;
/** Backlight canvas: px per vh, and the room it gets round the case for the blur. */
const GLOW_PX = 3;
const GLOW_PAD = 15;
/** Cases kept for reuse, with their print. */
const POOL = 40;
/** Fade-out rate (per second) of cases leaving the stage; fading in stays at 10. */
const FADE_OUT = 30;

export class Stage {
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera();
  private world = new THREE.Group();
  // The tray's middle sits at -LID / 2, so the case's mid-depth is LID / 2 in it.
  private trayGeo = notched(W - SP, SPW, LID / 2);
  private spineGeo = new THREE.BoxGeometry(SP, H, SPW);
  private lidGeo = notched(W, LID);
  private faceGeo = new THREE.PlaneGeometry(W, H);
  private glowGeo = new THREE.PlaneGeometry(W + 2 * GLOW_PAD, H + 2 * GLOW_PAD);
  // Round, so the turning texture is never sampled past its edge.
  private discGeo = new THREE.CircleGeometry(DISC_R, 96);
  private env: THREE.Texture;
  private fade: THREE.CanvasTexture;
  /** The reflected underside: as bright as the reflection at the floor. */
  private floorFade: THREE.CanvasTexture;
  private trayTex: THREE.CanvasTexture;
  private lidTex: THREE.CanvasTexture;
  private hidden = new THREE.MeshBasicMaterial({ visible: false });
  /** Case geometries with their faces grouped by material (see `mesh`). */
  private merged = new Map<string, THREE.BufferGeometry>();
  private glint: THREE.Mesh<THREE.PlaneGeometry, THREE.MeshBasicMaterial>;
  private sheen: THREE.Mesh<THREE.PlaneGeometry, THREE.MeshBasicMaterial>;
  /** One disc (and its reflection), with the case being launched. It spins by turning its
   *  texture, so the reflection's fade stays put. */
  private disc = new THREE.Group();
  private discR = new THREE.Group();
  private discMats: THREE.MeshBasicMaterial[];
  private discTex: THREE.CanvasTexture;
  private discCanvas = canvas(768, 768);
  /** Every case's front is drawn here and goes to the GPU at once: only its texture stays, not
   *  a 2.7 MB canvas per case. `frontOf` says whose front it holds now (for the backlight). */
  private front = canvas(FW, FH);
  private frontOf?: Case;
  private discOn?: string;
  /** The disc goes back in quickly (see `hurry`). */
  private rush = false;
  private get discMoves(): boolean {
    return this.opts.disc !== false;
  }
  /** Key of the case whose disc is out; `onDisc` hears when one goes out or is back in. */
  private get discKey(): string | undefined {
    return this.discOn;
  }
  private set discKey(key: string | undefined) {
    const changed = !key !== !this.discOn;
    this.discOn = key;
    if (changed) this.onDisc(!!key);
  }
  /** Turns per second, and the turn so far. */
  private spin = new Ch(0);
  private angle = 0;
  private cases = new Map<string, Case>();
  /** Cases that left the stage, kept for the next ones: making and dropping cases (each with
   *  canvases of a few MB) made the garbage collector stall frames. */
  private pool: Case[] = [];
  private details = DETAILS;
  /** Cases waiting for their print, painted a few per frame nearest the focus first, so a
   *  layout switch does not paint thirty at once. */
  private toPaint = new Set<Case>();
  private focusedKey?: string;
  private opts: Options = { backlight: true, reflections: true, still: false };
  private stick: [number, number] = [0, 0];
  private size = "";
  private dirty = true;
  /** The pending frame, 0 when the loop sleeps; `nap` wakes it for the next glint. */
  private raf = 0;
  private nap = 0;
  private last = 0;
  private resized = new ResizeObserver(() => this.wake());
  private ray = new THREE.Raycaster();
  private shear = new THREE.Matrix4();

  constructor(
    private el: HTMLCanvasElement,
    /** An element from the top to var(--floor): the cases stand on its bottom edge. */
    private floor: HTMLElement,
    private onBroken: (path: string) => void,
    private onDisc: (out: boolean) => void = () => {},
  ) {
    // MSAA's buffers grow with the screen: on 4K they hold ~350 MB of GPU memory, without
    // ~130 MB, and at that pixel density the edges look the same. So only up to 1440p.
    // ponytail: decided once, from the screen sofa starts on (the renderer is made once).
    const px = screen.width * screen.height * Math.min(devicePixelRatio, 2) ** 2;
    this.renderer = new THREE.WebGLRenderer({ canvas: el, antialias: px <= 2560 * 1440, alpha: true });
    this.renderer.setClearColor(0x000000, 0);
    const pmrem = new THREE.PMREMGenerator(this.renderer);
    this.env = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
    pmrem.dispose();
    this.scene.environment = this.env;
    this.scene.add(this.world);

    // Reflections fade from 20% at the floor to nothing a third of the way up the case.
    const f = canvas(1, 64);
    const g = f.getContext("2d")!;
    const grad = g.createLinearGradient(0, 64, 0, 0);
    grad.addColorStop(0, "rgb(51 51 51)");
    grad.addColorStop(0.36, "#000");
    g.fillStyle = grad;
    g.fillRect(0, 0, 1, 64);
    this.fade = new THREE.CanvasTexture(f);
    const ff = canvas(1, 1);
    const fg = ff.getContext("2d")!;
    fg.fillStyle = "rgb(51 51 51)";
    fg.fillRect(0, 0, 1, 1);
    this.floorFade = new THREE.CanvasTexture(ff);
    this.trayTex = this.texture(trayInside());
    this.lidTex = this.texture(lidInside());

    this.glint = new THREE.Mesh(
      this.faceGeo,
      new THREE.MeshBasicMaterial({ map: glintTexture(), transparent: true, depthWrite: false }),
    );
    this.glint.position.z = LID / 2 + 0.05;
    this.glint.renderOrder = 2;
    this.glint.material.map!.repeat.x = 1 / 3;
    this.sheen = new THREE.Mesh(
      this.faceGeo,
      new THREE.MeshBasicMaterial({ map: sheenTexture(), transparent: true, depthWrite: false }),
    );
    this.sheen.position.z = LID / 2 + 0.06;
    this.sheen.renderOrder = 3;
    this.sheen.material.map!.repeat.set(W / SHEEN, H / SHEEN);

    // The printed disc catches the room a little more than the sleeve.
    this.discTex = this.texture(this.discCanvas);
    this.discTex.center.set(0.5, 0.5);
    this.discMats = [
      new THREE.MeshBasicMaterial({
        map: this.discTex,
        envMap: this.env,
        combine: THREE.AddOperation,
        reflectivity: 0.15,
        transparent: true,
      }),
      new THREE.MeshBasicMaterial({ map: this.discTex, alphaMap: this.fade, transparent: true, depthWrite: false }),
    ];
    for (const [holder, mat] of [
      [this.disc, this.discMats[0]],
      [this.discR, this.discMats[1]],
    ] as const) {
      const m = new THREE.Mesh(this.discGeo, mat);
      m.renderOrder = 1;
      holder.add(m);
    }

    this.resized.observe(el);
    this.resized.observe(floor);
    // A lost GPU context comes back with every front read again from the one shared canvas:
    // paint them all anew.
    el.addEventListener("webglcontextrestored", this.repaintAll);
    addEventListener("resize", this.wake);
    document.addEventListener("visibilitychange", this.wake);
    window.addEventListener("focus", this.wake);
    this.wake();
  }

  /** Runs the loop until nothing moves; it sleeps (no frames, no GPU work) in between. */
  private wake = () => {
    clearTimeout(this.nap);
    if (this.raf || document.hidden || this.opts.asleep) return;
    this.last = 0;
    this.raf = requestAnimationFrame(this.tick);
  };

  /** Puts the given cases on stage (by key); cases not listed leave. */
  update(items: Item[], opts: Options) {
    this.opts = opts;
    // Another game starts while a disc is out: that case just closes.
    if (opts.playing && this.discKey !== opts.playing) this.discKey = undefined;
    const seen = new Set<string>();
    this.focusedKey = undefined;
    const entering: Case[] = [];
    const sigs = items.map((it) => JSON.stringify(it.look));
    const wanted = new Set(sigs);
    // Until the disc is back in its case, that one stays alone (`turn` brings back the rest).
    const returning = this.discMoves && items.some((it) => it.key === this.discKey) ? this.discKey : undefined;
    const alone = opts.playing ?? returning ?? opts.selected;
    for (const [i, it] of items.entries()) {
      seen.add(it.key);
      let c = this.cases.get(it.key);
      const fresh = !c;
      c ??= this.make(it.key, sigs[i], wanted);
      this.restyle(c, it.look, sigs[i]);
      const mine = it.key === alone;
      c.home = it.place;
      // The case whose disc is out stays put until the disc is back in (see turn).
      const disc = it.key === opts.playing || (it.key === this.discKey && this.discMoves);
      const p = disc ? PLAY : mine ? this.details : it.place;
      aim(c, p);
      // In the details and while a game starts only its case stays.
      c.op.to = alone && !mine ? 0 : p.opacity;
      if (!disc) c.open.to = 0;
      if (it.key === opts.playing && this.discMoves) c.open.to = 1;
      c.dark.to = it.focused || mine ? 0 : 1;
      c.glowOp.to = it.focused && opts.backlight && !opts.playing ? 0.85 : 0;
      c.mirror.visible = opts.reflections && p.reflect;
      if (it.focused) {
        this.focusedKey = it.key;
        if (c.painted) this.light(c);
      }
      // The lid belongs to the disc animation, which runs even when cases jump.
      if (fresh || opts.still) for (const ch of channels(c)) if (ch !== c.open || !this.discMoves) ch.snap();
      if (opts.restored && it.key === opts.playing) c.open.snap();
      // New cases rise and fade into place instead of popping up.
      if (fresh) c.wait = 0;
      if (fresh && !opts.still && !disc) {
        c.op.v = 0;
        c.y.v -= ENTER_RISE;
        c.s.v *= ENTER_SCALE;
        entering.push(c);
      }
      c.pending = true;
    }
    for (const [key, c] of this.cases) if (!seen.has(key)) this.drop(c);
    // A new view or filter: they come in one after another from the focus outwards. A
    // single case entering while browsing does not wait.
    if (entering.length > items.length / 2) {
      entering.sort((a, b) => distance(a.home) - distance(b.home));
      entering.forEach((c, i) => (c.wait = Math.min(ENTER_SPREAD, i * ENTER_STEP)));
    }
    const f = this.focusedKey ? this.cases.get(this.focusedKey) : undefined;
    if (f && opts.glint !== false && !opts.playing) f.body.lidMesh.add(this.glint, this.sheen);
    else {
      this.glint.removeFromParent();
      this.sheen.removeFromParent();
    }
    const pc = opts.playing ? this.cases.get(opts.playing) : undefined;
    if (pc && this.discMoves && this.discKey !== pc.key) {
      this.discKey = pc.key;
      this.rush = false;
      this.paintDisc(pc);
      pc.tilt.add(this.disc);
      pc.mirrorTilt.add(this.discR);
      // A restored disc is already at speed, so it is seen slowing down when the game ended.
      this.spin.v = opts.restored ? SPIN : 0;
    }
    this.setTilt(...this.stick);
    this.dirty = true;
    this.wake();
  }

  /** Someone wants to go on: a disc on its way back gets there in under a second. */
  hurry() {
    this.rush = true;
  }

  /** Right stick in percent (+x right, +y down): turns the focused case. */
  setTilt(x: number, y: number) {
    this.stick = [x, y];
    for (const c of this.cases.values()) {
      const on = c.key === this.focusedKey && !this.opts.still && !this.opts.playing;
      c.tx.to = on ? y * TILT * RAD : 0;
      c.ty.to = on ? x * TILT * RAD : 0;
    }
    this.wake();
  }

  /** Where a case's front is on screen (client px), untilted, so turning it under the
   *  mouse does not move the box. */
  box(key: string): { x: number; y: number; w: number; h: number } | undefined {
    const c = this.cases.get(key);
    if (!c || !c.root.visible) return;
    const r = this.el.getBoundingClientRect();
    c.root.updateWorldMatrix(true, false);
    const pts = [
      [-W / 2, 0],
      [W / 2, H],
    ].map(([x, y]) => new THREE.Vector3(x, y, D / 2).applyMatrix4(c.root.matrixWorld).project(this.camera));
    const [a, b] = pts.map((p) => [r.left + ((p.x + 1) / 2) * r.width, r.top + ((1 - p.y) / 2) * r.height]);
    return { x: Math.min(a[0], b[0]), y: Math.min(a[1], b[1]), w: Math.abs(b[0] - a[0]), h: Math.abs(b[1] - a[1]) };
  }

  /** The key of the case under a client point, if any. */
  pick(clientX: number, clientY: number): string | undefined {
    const r = this.el.getBoundingClientRect();
    this.ray.setFromCamera(
      new THREE.Vector2(((clientX - r.left) / r.width) * 2 - 1, -((clientY - r.top) / r.height) * 2 + 1),
      this.camera,
    );
    const shown = [...this.cases.values()].filter((c) => c.op.to > 0 && c.op.v > 0.05).flatMap((c) => c.body.meshes);
    return this.ray.intersectObjects(shown, false)[0]?.object.userData.key;
  }

  destroy() {
    cancelAnimationFrame(this.raf);
    clearTimeout(this.nap);
    this.resized.disconnect();
    this.el.removeEventListener("webglcontextrestored", this.repaintAll);
    removeEventListener("resize", this.wake);
    document.removeEventListener("visibilitychange", this.wake);
    window.removeEventListener("focus", this.wake);
    for (const c of [...this.cases.values(), ...this.pool]) this.dispose(c);
    for (const g of [this.trayGeo, this.spineGeo, this.lidGeo, this.faceGeo, this.glowGeo, this.discGeo]) g.dispose();
    for (const g of this.merged.values()) g.dispose();
    for (const m of [this.glint.material, this.sheen.material, ...this.discMats]) {
      m.map?.dispose();
      m.dispose();
    }
    this.floorFade.dispose();
    this.trayTex.dispose();
    this.lidTex.dispose();
    this.hidden.dispose();
    this.fade.dispose();
    this.env.dispose();
    this.renderer.dispose();
  }

  private texture(cv: HTMLCanvasElement): THREE.CanvasTexture {
    const t = new THREE.CanvasTexture(cv);
    t.colorSpace = THREE.SRGBColorSpace;
    t.anisotropy = this.renderer.capabilities.getMaxAnisotropy();
    return t;
  }

  /** A mesh drawing `geo` with `mats` (one per group) in one draw call per distinct material
   *  instead of one per face: faces that share a material are put next to each other, and
   *  hidden ones dropped. Every case has the same pattern, so the geometry is shared. */
  private mesh(geo: THREE.BufferGeometry, mats: THREE.Material[]): THREE.Mesh {
    const used = [...new Set(mats)].filter((m) => m.visible);
    const key = `${geo.uuid}:${mats.map((m) => used.indexOf(m))}`;
    let g = this.merged.get(key);
    if (!g) {
      g = new THREE.BufferGeometry();
      for (const [name, a] of Object.entries(geo.attributes)) g.setAttribute(name, a);
      const index = geo.index!;
      const tris: number[][] = used.map(() => []);
      for (const grp of geo.groups) {
        const to = tris[used.indexOf(mats[grp.materialIndex!])];
        for (let i = grp.start; i < grp.start + grp.count; i++) to?.push(index.getX(i));
      }
      g.setIndex(tris.flat());
      let start = 0;
      tris.forEach((t, m) => {
        g!.addGroup(start, t.length, m);
        start += t.length;
      });
      this.merged.set(key, g);
    }
    return new THREE.Mesh(g, used);
  }

  /** The tray, and the spine with the lid on it. Faces: [+x, -x, +y, -y, +z, -z]. */
  private hinge(tray: THREE.Material[], spine: THREE.Material[], lid: THREE.Material[]): Hinge {
    const t = this.mesh(this.trayGeo, tray);
    t.position.set(SP / 2, 0, -LID / 2);
    const sp = new THREE.Group();
    sp.position.set(-W / 2, 0, -D / 2);
    const s = this.mesh(this.spineGeo, spine);
    s.position.set(SP / 2, 0, SPW / 2);
    const lp = new THREE.Group();
    lp.position.z = SPW;
    const l = this.mesh(this.lidGeo, lid);
    l.position.set(W / 2, 0, LID / 2);
    lp.add(l);
    sp.add(s, lp);
    const root = new THREE.Group();
    root.add(t, sp);
    return { root, lid: lp, lidMesh: l, tray: t, meshes: [t, s, l] };
  }

  /** A case for `key`: one put away with this very print, or the longest unused one whose
   *  print is not `wanted` now, or a new one. */
  private make(key: string, sig: string, wanted: Set<string>): Case {
    let i = this.pool.findIndex((c) => c.printed === sig);
    if (i < 0) i = this.pool.findIndex((c) => !wanted.has(c.printed ?? ""));
    const reused = i < 0 ? undefined : this.pool.splice(i, 1)[0];
    if (reused) {
      if (reused.printed !== sig) {
        reused.img = undefined;
        reused.sig = "";
        reused.painted = false;
      }
      reused.key = key;
      for (const m of reused.body.meshes) m.userData.key = key;
      this.world.add(reused.root);
      this.cases.set(key, reused);
      return reused;
    }
    const spineCanvas = canvas(Math.round(SPW * U), FH);
    const glowCanvas = canvas(Math.round((W + 2 * GLOW_PAD) * GLOW_PX), Math.round((H + 2 * GLOW_PAD) * GLOW_PX));
    const [frontTex, spineTex, glowTex] = [this.front, spineCanvas, glowCanvas].map((cv) => this.texture(cv));

    const std = (o: THREE.MeshStandardMaterialParameters = {}) =>
      new THREE.MeshStandardMaterial({ envMap: this.env, transparent: true, ...o });
    const ghost = { alphaMap: this.fade, depthWrite: false };
    const plastic = std();
    const plasticR = std(ghost);
    const trayIn = std({ map: this.trayTex });
    const trayInR = std({ map: this.trayTex, ...ghost });
    const lidIn = std({ map: this.lidTex });
    const lidInR = std({ map: this.lidTex, ...ghost });
    const printed = { map: spineTex, roughness: 0.32, envMapIntensity: 0.3 };
    const spine = std(printed);
    const spineR = std({ ...printed, ...ghost });
    // The insert behind the clear sleeve shows its own colours, plus a faint reflection of the room.
    const frontMat = new THREE.MeshBasicMaterial({
      map: frontTex,
      envMap: this.env,
      combine: THREE.AddOperation,
      reflectivity: 0.06,
      transparent: true,
    });
    const frontR = new THREE.MeshBasicMaterial({ map: frontTex, transparent: true, ...ghost });
    // The reflection shows the underside too, next to the floor.
    const under = std({ alphaMap: this.floorFade, depthWrite: false });
    // The seam groove's faces come after the six box faces, in the same order (see notched).
    const seams = [std(), std(ghost), std({ alphaMap: this.floorFade, depthWrite: false })];
    const [p, q, u, h] = [plastic, plasticR, under, this.hidden];
    const [s, sq, su] = seams;
    const body = this.hinge(
      [p, p, p, p, trayIn, p, s, s, s, s, s, s],
      [p, spine, p, p, p, p],
      [p, p, p, p, frontMat, lidIn],
    );
    const ghostH = this.hinge(
      [q, q, h, u, trayInR, q, sq, sq, h, su, sq, sq],
      [q, spineR, h, u, q, q],
      [q, q, h, u, frontR, lidInR],
    );
    for (const m of body.meshes) m.userData.key = key;

    const glowMat = new THREE.MeshBasicMaterial({ map: glowTex, transparent: true, depthWrite: false, opacity: 0 });
    const glow = new THREE.Mesh(this.glowGeo, glowMat);
    glow.position.z = -2;
    glow.scale.setScalar(1.04);

    const root = new THREE.Group();
    root.matrixAutoUpdate = false; // set in animate
    const tilt = new THREE.Group();
    tilt.rotation.order = "YXZ";
    tilt.add(body.root, glow);
    // Mirrored about the floor under the case, 1.6vh down.
    const mirror = new THREE.Group();
    mirror.scale.y = -1;
    mirror.position.y = -1.6;
    const mirrorTilt = new THREE.Group();
    mirrorTilt.rotation.order = "YXZ";
    mirrorTilt.add(ghostH.root);
    mirror.add(mirrorTilt);
    root.add(tilt, mirror);
    this.world.add(root);

    const c: Case = {
      key,
      sig: "",
      pending: true,
      painted: false,
      wait: 0,
      root,
      tilt,
      body,
      mirror,
      mirrorTilt,
      ghost: ghostH,
      glow,
      spineCanvas,
      glowCanvas,
      textures: [frontTex, spineTex, glowTex],
      frontMat,
      frontR,
      plastics: [plastic, plasticR, under, trayIn, trayInR, lidIn, lidInR],
      seams,
      mats: [plastic, plasticR, under, trayIn, trayInR, lidIn, lidInR, spine, spineR, frontMat, frontR, ...seams],
      glowMat,
      home: { x: 0, y: 0, z: 0, ry: 0, s: 1, opacity: 0, reflect: true },
      x: new Ch(0),
      y: new Ch(0),
      z: new Ch(0),
      ry: new Ch(0),
      s: new Ch(1),
      straight: new Ch(0),
      op: new Ch(0),
      dark: new Ch(1),
      glowOp: new Ch(0),
      tx: new Ch(0),
      ty: new Ch(0),
      open: new Ch(0),
    };
    this.cases.set(key, c);
    return c;
  }

  private drop(c: Case) {
    if (this.glint.parent === c.body.lidMesh) {
      this.glint.removeFromParent();
      this.sheen.removeFromParent();
    }
    if (this.discKey === c.key) this.discKey = undefined;
    if (this.disc.parent === c.tilt) {
      this.disc.removeFromParent();
      this.discR.removeFromParent();
    }
    c.root.removeFromParent();
    // Kept with its print, so a game that comes back (another view, scrolling back) is there
    // at once: drawing one and getting it to the GPU costs a frame.
    if (this.toPaint.delete(c) || c.printed !== c.sig) {
      c.img = undefined;
      c.printed = undefined;
    }
    this.cases.delete(c.key);
    this.pool.push(c);
    if (this.pool.length > POOL) this.dispose(this.pool.shift()!);
  }

  /** Frees a case's textures and materials (its geometry is shared). */
  private dispose(c: Case) {
    for (const t of c.textures) t.dispose();
    for (const m of [...c.mats, c.glowMat]) m.dispose();
  }

  /** Redraws the printed parts when what is printed changed. */
  private restyle(c: Case, look: Look, sig: string) {
    if (sig === c.sig) return;
    c.sig = sig;
    c.look = look;
    let loading = false;
    if (c.img?.dataset.src !== look.art) {
      c.img = undefined;
      if (look.art) {
        const img = new Image();
        img.crossOrigin = "anonymous";
        img.dataset.src = look.art;
        img.src = look.art;
        c.img = img;
        loading = true;
        // Decoded off the main thread, then painted. A case that moved on ignores it.
        img.decode().then(
          () => c.img === img && this.queue(c),
          () => {
            if (c.img !== img) return;
            this.queue(c);
            if (look.artPath) this.onBroken(look.artPath);
          },
        );
      }
    }
    // Favourites: the same case in gold foil. Otherwise gloss plastic that reflects the room
    // only faintly. (Material envMap: scene.environment ignores envMapIntensity.)
    for (const m of c.plastics) {
      m.color.set(look.fav ? GOLD : look.shell);
      m.metalness = look.fav ? 1 : 0;
      m.roughness = look.fav ? 0.28 : 0.32;
      m.envMapIntensity = look.fav ? 1 : 0.3;
    }
    for (const m of c.seams) {
      m.color.set(look.fav ? GOLD : look.shell).multiplyScalar(0.25);
      m.roughness = 0.9;
      m.envMapIntensity = 0.05;
    }
    c.frontMat.reflectivity = look.fav ? 0.12 : 0.06;
    // New art paints once decoded (no generated cover flashing first).
    if (!loading) this.queue(c);
  }

  private repaintAll = () => {
    for (const c of this.cases.values()) this.queue(c);
  };

  private queue(c: Case) {
    this.toPaint.add(c);
    this.wake();
  }

  /** Paints the waiting case nearest the focus; true if more wait. One per frame: with two,
   *  a new view dropped several times as many frames. */
  private paintSome(): boolean {
    // Those out of sight last.
    const far = (c: Case) => distance(c.home) + (c.home.opacity ? 0 : 1e6);
    const [next] = [...this.toPaint].sort((a, b) => far(a) - far(b));
    if (next) {
      this.toPaint.delete(next);
      this.paint(next);
    }
    return this.toPaint.size > 0;
  }

  private paint(c: Case) {
    const look = c.look!;
    const img = c.img?.complete && c.img.naturalWidth ? c.img : undefined;
    drawFront(this.front, look, img);
    this.frontOf = c;
    drawSpine(c.spineCanvas, look);
    // To the GPU now: left to the first frame that shows them, a row painted while out of
    // sight would go up all at once.
    const [front, spine] = c.textures;
    this.upload(front);
    this.upload(spine);
    // Art still on its way: this is not the print to keep.
    c.printed = c.img && !c.img.complete ? undefined : c.sig;
    c.lit = undefined;
    if (c.key === this.focusedKey) this.light(c);
    if (this.discKey === c.key) this.paintDisc(c);
    // Shown from now on (animate checks again).
    c.painted = true;
    c.pending = true;
    this.dirty = true;
  }

  /** The backlight, from the front's colours: only the focused case needs one. */
  private light(c: Case) {
    if (!this.opts.backlight || (c.lit && c.lit === c.printed)) return;
    const g = c.glowCanvas.getContext("2d")!;
    g.clearRect(0, 0, c.glowCanvas.width, c.glowCanvas.height);
    g.filter = `blur(${5 * GLOW_PX}px) saturate(1.8) brightness(1.25)`;
    const pad = GLOW_PAD * GLOW_PX;
    // Its front, if the shared canvas holds another's by now.
    if (this.frontOf !== c) {
      drawFront(this.front, c.look!, c.img?.complete && c.img.naturalWidth ? c.img : undefined);
      this.frontOf = c;
    }
    g.drawImage(this.front, ART.x, ART.y, ART.w, ART.h, pad, pad, W * GLOW_PX, H * GLOW_PX);
    this.upload(c.textures[2]);
    c.lit = c.printed;
  }

  private upload(t: THREE.Texture) {
    t.needsUpdate = true;
    this.renderer.initTexture(t);
  }

  private paintDisc(c: Case) {
    const look = c.look!;
    const print = (img?: HTMLImageElement) => {
      drawDisc(this.discCanvas, look, img);
      this.discTex.needsUpdate = true;
    };
    // The cover, also until the disc's own print is there (the lid is still closed then) and
    // when that cannot be read.
    print(c.img?.complete && c.img.naturalWidth ? c.img : undefined);
    if (!look.disc) return;
    const own = new Image();
    own.crossOrigin = "anonymous";
    own.src = look.disc;
    own.decode().then(
      () => {
        if (this.discKey !== c.key || c.look !== look) return;
        print(own);
        this.dirty = true;
        this.wake();
      },
      () => {},
    );
  }

  /** Matches canvas, camera and floor to the stage; true when anything moved. */
  private measure(): boolean {
    const w = this.el.clientWidth;
    const h = this.el.clientHeight;
    const vh = innerHeight / 100;
    const floor = this.floor.offsetHeight;
    const size = `${w}x${h}x${vh}x${floor}x${devicePixelRatio}`;
    if (size === this.size || !w || !h) return false;
    this.size = size;
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    this.renderer.setSize(w, h, false);
    // Eye 150vh in front of the point at 50% / 40% of the stage, as the CSS perspective.
    const near = 1;
    const k = near / 150;
    const [wv, hv] = [w / vh, h / vh];
    this.camera.position.set(0, 0, 150);
    this.camera.projectionMatrix.makePerspective((-wv / 2) * k, (wv / 2) * k, 0.4 * hv * k, -0.6 * hv * k, near, 3000);
    this.camera.projectionMatrixInverse.copy(this.camera.projectionMatrix).invert();
    this.world.position.y = -(floor - 0.4 * h) / vh;
    for (const c of this.cases.values()) c.pending = true; // the eye moved
    // Screen offset from the middle, back to the case's depth (the eye is 150 away).
    this.details = { ...DETAILS, x: (DETAILS_AT - 0.5) * wv * ((150 - DETAILS.z) / 150) };
    const c = this.opts.selected ? this.cases.get(this.opts.selected) : undefined;
    if (c && c.key !== this.discKey) {
      aim(c, this.details);
      c.pending = true;
    }
    return true;
  }

  private tick = (now: number) => {
    this.raf = 0;
    if (this.opts.asleep) return;
    // Real time even when frames come slowly (a game shutting down): a short cap made the
    // spin-down crawl. The springs are sub-stepped, so a long step stays stable.
    const dt = Math.min(0.25, (now - (this.last || now)) / 1000);
    this.last = now;
    if (this.measure()) this.dirty = true;
    const painting = this.paintSome();
    let moving = false;
    for (const c of this.cases.values()) moving = this.animate(c, dt) || moving;
    // Behind a running game (sofa stays shown as its backdrop) the glint rests.
    const glinting = this.sweep(document.hasFocus() ? now : 0);
    const spinning = this.turn(dt);
    if (moving || glinting || spinning || painting || this.dirty) {
      this.renderer.render(this.scene, this.camera);
      this.dirty = false;
    }
    if (document.hidden) return;
    if (moving || glinting || spinning || painting) this.raf = requestAnimationFrame(this.tick);
    // Asleep until the next glint (see sweep).
    else if (this.glint.parent && document.hasFocus()) this.nap = setTimeout(this.wake, GLINT_START - (now % GLINT_EVERY));
  };

  get drawn(): boolean {
    return this.cases.size > 0 && [...this.cases.values()].every((c) => c.painted);
  }

  private animate(c: Case, dt: number): boolean {
    if (c.wait > 0) {
      if (c.painted) c.wait -= dt;
      c.root.visible = false;
      return true;
    }
    const all = channels(c);
    if (all.every((ch) => ch.done)) {
      if (!c.pending) return false;
      all.forEach((ch) => ch.snap());
      c.pending = false;
    } else {
      c.pending = true;
      const steps = Math.ceil(dt * 120);
      const h = dt / steps;
      for (let i = 0; i < steps; i++)
        for (const ch of [c.x, c.y, c.z, c.ry, c.s]) {
          ch.vel += (-OMEGA * OMEGA * (ch.v - ch.to) - 2 * ZETA * OMEGA * ch.vel) * h;
          ch.v += ch.vel * h;
        }
      for (const [ch, rate] of [
        // Leaving cases go quickly (about 0.15 s): slower, they hung half-seen behind the
        // details while the one case came forward.
        [c.op, c.op.to < c.op.v ? FADE_OUT : 10],
        [c.straight, 10],
        [c.dark, 10],
        [c.glowOp, 10],
        [c.tx, 18],
        [c.ty, 18],
      ] as const)
        ch.v += (ch.to - ch.v) * (1 - Math.exp(-rate * dt));
      const step = (dt / OPEN_S) * (this.rush && !this.opts.playing ? 3 : 1);
      c.open.v = Math.max(Math.min(c.open.to, c.open.v + step), c.open.v - step);
    }
    c.root.position.set(c.x.v, c.y.v, c.z.v);
    c.root.rotation.y = c.ry.v;
    c.root.scale.setScalar(c.s.v);
    c.root.updateMatrix();
    // Sheared with depth toward the eye's own axis, by as much as the perspective spreads it:
    // off to a side it then looks just as it would in the middle.
    const lean = c.straight.v / 150;
    const up = c.y.v + (H / 2) * c.s.v + this.world.position.y;
    c.root.matrix.premultiply(this.shear.set(1, 0, -c.x.v * lean, 0, 0, 1, -up * lean, 0, 0, 0, 1, 0, 0, 0, 0, 1));
    c.root.matrixWorldNeedsUpdate = true;
    c.root.visible = c.op.v > 0.002 && c.painted;
    // Come forward as far as the back corners swing away, so a tilted case never cuts
    // into its neighbours.
    const lift = (W / 2) * Math.abs(Math.sin(c.ty.v)) + (H / 2) * Math.abs(Math.sin(c.tx.v));
    for (const g of [c.tilt, c.mirrorTilt]) {
      g.position.set(0, H / 2, lift);
      g.rotation.set(c.tx.v, c.ty.v, 0);
    }
    // The lid opens a little for the disc to slide out, and closes once it is clear.
    const o = c.open.v;
    const lid = LID_OPEN * RAD * (ss(o, 0, 0.2) - ss(o, 0.55, 0.72));
    for (const hg of [c.body, c.ghost]) hg.lid.rotation.y = -lid;
    const op = c.op.v;
    for (const m of c.mats) m.opacity = op;
    c.frontMat.color.setScalar(1 - 0.45 * c.dark.v);
    c.frontR.color.copy(c.frontMat.color);
    c.glowMat.opacity = c.glowOp.v * op;
    c.glow.visible = c.glowMat.opacity > 0.002;
    return true;
  }

  /** Moves the disc along the launch sequence and spins it up once it stands; after the game
   *  it spins down, goes back in and the case returns to its slot. True while it turns. */
  private turn(dt: number): boolean {
    const c = this.discKey ? this.cases.get(this.discKey) : undefined;
    if (!c) {
      this.discKey = undefined;
      return false;
    }
    const playing = this.opts.playing === c.key;
    // Disc animation switched off while a disc is out: it goes straight back in.
    const off = !this.discMoves;
    this.spin.to = playing && c.open.v >= 1 && !off ? SPIN : 0;
    this.spin.v += (this.spin.to - this.spin.v) * (1 - Math.exp(-(this.rush && !playing ? 8 : 1.5) * dt));
    if ((!playing || off) && (off || this.spin.v < 0.05)) {
      this.spin.v = off ? 0 : this.spin.v;
      c.open.to = 0;
      if (off) c.open.snap();
    }
    if ((!playing || off) && c.open.v <= 0) {
      this.disc.removeFromParent();
      this.discR.removeFromParent();
      this.discKey = undefined;
      if (!playing) {
        const { selected, still } = this.opts;
        aim(c, c.key === selected ? this.details : c.home);
        for (const o of this.cases.values()) {
          o.op.to = !selected ? o.home.opacity : o.key === selected ? 1 : 0;
          if (still) o.op.snap();
          o.pending = true;
        }
        // The others may have been at rest: one more frame starts them.
        this.wake();
      }
      c.pending = true;
      this.dirty = true;
      return false;
    }
    // Out of the tray to the opening side, forward clear of the lid, then down to stand on
    // the floor in front of the case, leaning back a little.
    const o = c.open.v;
    const lean = REST.lean * RAD;
    const out = W / 2 + DISC_R + 0.6;
    const [a, b, k] = [ss(o, 0.12, 0.45), ss(o, 0.45, 0.6), ss(o, 0.72, 1)];
    const x = lerp(lerp(SP / 2, out, a), REST.x, k);
    const y = lerp(0, -H / 2 + DISC_R * Math.cos(lean), k);
    const z = lerp(D / 2 - LID + 0.06, REST.z, b);
    for (const g of [this.disc, this.discR]) {
      g.position.set(x, y, z);
      g.rotation.x = -lean * k;
    }
    this.angle = (this.angle + this.spin.v * 2 * Math.PI * dt) % (2 * Math.PI);
    this.discTex.rotation = -this.angle;
    for (const m of this.discMats) m.opacity = c.op.v;
    return this.spin.v > 1e-3;
  }

  /** The glint across the focused case: a sweep in the last quarter of every 7s. */
  private sweep(now: number): boolean {
    const f = this.glint.parent && this.focusedKey ? this.cases.get(this.focusedKey) : undefined;
    if (!f) return false;
    const m = this.glint.material;
    m.color.set(f.look?.fav ? "rgb(255 238 190)" : "#fff");
    m.opacity = (f.look?.fav ? 0.28 : 0.14) * f.op.v;
    const p = Math.max(0, ((now % GLINT_EVERY) - GLINT_START) / (GLINT_EVERY - GLINT_START));
    const e = p * p * (3 - 2 * p);
    m.map!.offset.x = (2 / 3) * (1 - e);
    // A soft highlight that slides against the stick's tilt (stick in percent again).
    const [sx, sy] = [f.ty.v / (TILT * RAD), f.tx.v / (TILT * RAD)];
    const sh = this.sheen.material;
    sh.opacity = Math.min(1, Math.hypot(sx, sy) / 100) * 0.16 * f.op.v;
    sh.map!.offset.set(0.5 - (W / 2 - sx * 0.006 * W) / SHEEN, 0.5 - (H / 2 + sy * 0.006 * H) / SHEEN);
    return p > 0;
  }
}

function channels(c: Case): Ch[] {
  return [c.x, c.y, c.z, c.ry, c.s, c.straight, c.op, c.dark, c.glowOp, c.tx, c.ty, c.open];
}

function aim(c: Case, p: Place) {
  c.x.to = p.x;
  c.y.to = p.y;
  c.z.to = p.z;
  c.ry.to = p.ry;
  c.s.to = p.s;
  c.straight.to = p.straight ? 1 : 0;
}

/** Smoothstep of v from a to b, clamped. */
function ss(v: number, a: number, b: number): number {
  const t = Math.min(1, Math.max(0, (v - a) / (b - a)));
  return t * t * (3 - 2 * t);
}

const lerp = (a: number, b: number, t: number) => a + (b - a) * t;

/** A w x H x d box with the thumb recess pressed into its +x side: the last column (20 px of
 *  the insert) moves in by NOTCH.depth over the middle, ramping smoothly at both ends. With
 *  `seam` (z of its middle), a square groove runs round the +x, +y and -y sides there. */
function notched(w: number, d: number, seam?: number): THREE.BoxGeometry {
  // Ten depth rows: flat, groove wall, bottom, wall, flat. The zero-width steps between them
  // keep each part's normals its own, so the groove's walls catch the light.
  const [a, b] = seam === undefined ? [0, 0] : [seam - SEAM.half, seam + SEAM.half];
  const rows = [-d / 2, a, a, a, a, b, b, b, b, d / 2];
  // Two columns: the flat face, and the notch column (1/29 of the width) along +x. Only that
  // one bends, so only it needs the 120 rows; the middle line moves over to its inner edge,
  // and its u to match (u runs against x on the -z face).
  const geo = new THREE.BoxGeometry(w, H, d, 2, 120, seam === undefined ? 1 : 9);
  const pos = geo.attributes.position;
  const uv = geo.attributes.uv;
  const normal = geo.attributes.normal;
  const col = 1 / 29;
  const inGroove: boolean[] = [];
  for (let i = 0; i < pos.count; i++) {
    if (Math.abs(pos.getX(i)) < 1e-4) {
      pos.setX(i, w / 2 - col * w);
      uv.setX(i, 0.5 + (normal.getZ(i) < -0.5 ? -1 : 1) * (0.5 - col));
    }
    const [x, y] = [pos.getX(i), pos.getY(i)];
    const edge = x > w / 2 - 1e-4;
    let inset = 0;
    if (seam !== undefined) {
      const k = Math.round(((pos.getZ(i) + d / 2) * 9) / d);
      pos.setZ(i, rows[k]);
      if (k >= 3 && k <= 6) inset = SEAM.depth;
    }
    inGroove[i] = inset > 0;
    if (edge) pos.setX(i, x - inset - NOTCH.depth * (1 - ss(Math.abs(y), NOTCH.half, NOTCH.half + NOTCH.ramp)));
    if (Math.abs(y) > H / 2 - 1e-4) pos.setY(i, y - Math.sign(y) * inset);
  }
  geo.computeVertexNormals();
  if (seam === undefined) return geo;
  // Groove triangles move to groups 6-11 (face index + 6), for the darker seam material.
  const index = geo.index!;
  const tris: number[][] = Array.from({ length: 12 }, () => []);
  for (const g of geo.groups)
    for (let i = g.start; i < g.start + g.count; i += 3) {
      const t = [index.getX(i), index.getX(i + 1), index.getX(i + 2)];
      tris[g.materialIndex! + (t.some((v) => inGroove[v]) ? 6 : 0)].push(...t);
    }
  geo.setIndex(tris.flat());
  geo.clearGroups();
  let start = 0;
  tris.forEach((t, m) => {
    geo.addGroup(start, t.length, m);
    start += t.length;
  });
  return geo;
}

/** How far a place is from the focused case's (for painting nearest first). */
function distance(p: Place): number {
  return Math.hypot(p.x, p.y, p.z - 10);
}

function canvas(w: number, h: number): HTMLCanvasElement {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  return c;
}

let font: string | undefined;
function family(): string {
  return (font ??= getComputedStyle(document.body).fontFamily || "sans-serif");
}

const grey = (v: number) => `rgb(${v} ${v} ${v})`;

/** White (a > 0) or black (a < 0) over a rect at opacity |a|. */
function tint(g: CanvasRenderingContext2D, a: number, x: number, y: number, w: number, h: number) {
  g.fillStyle = a > 0 ? `rgb(255 255 255 / ${a})` : `rgb(0 0 0 / ${-a})`;
  g.fillRect(x, y, w, h);
}

/** A CSS-style linear gradient (angle in degrees, clockwise from up) over a w x h box. */
function cssGradient(g: CanvasRenderingContext2D, w: number, h: number, deg: number, stops: [number, string][]) {
  const a = deg * RAD;
  const [dx, dy] = [Math.sin(a), -Math.cos(a)];
  const len = Math.abs(w * dx) + Math.abs(h * dy);
  const grad = g.createLinearGradient(
    w / 2 - (dx * len) / 2,
    h / 2 - (dy * len) / 2,
    w / 2 + (dx * len) / 2,
    h / 2 + (dy * len) / 2,
  );
  for (const [at, color] of stops) grad.addColorStop(at, color);
  return grad;
}

/** "sofa" as the app's title sets it, fit into w x h with its baseline at y. */
function wordmark(
  g: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  align: "left" | "center",
  color: string,
) {
  g.save();
  g.font = `300 100px ${family()}`;
  g.letterSpacing = "10px";
  const m = g.measureText("sofa");
  const k = Math.min(w / m.width, h / m.actualBoundingBoxAscent);
  g.font = `300 ${100 * k}px ${family()}`;
  g.letterSpacing = `${10 * k}px`;
  g.textAlign = align;
  g.textBaseline = "alphabetic";
  g.fillStyle = color;
  // The spacing trails the last letter too: centre the letters, not the advance.
  g.fillText("sofa", align === "center" ? x + 5 * k : x, y);
  g.restore();
}

// The PS5 front template (790 x 1012), measured: tints over the frame colour, per row
// [y0, y1, a] or per column [x0, x1, a]; a > 0 white, a < 0 black.
const TOP_RIM = [
  [0, 0, 0.84],
  [1, 2, 0.16],
  [3, 4, -0.05],
  [5, 6, 0.32],
  [7, 11, 0.2],
  [12, 17, 0.3],
  [18, 19, 0.18],
  [20, 21, 0.04],
  [22, 26, 0.33],
  [27, 27, 0.22],
];
const BOTTOM_RIM = [
  [984, 984, 0.45],
  [985, 985, -1],
  [986, 989, 0.45],
  [990, 992, -0.04],
  [993, 993, 0.26],
  [994, 999, 0.35],
  [1000, 1000, 0.14],
  [1001, 1001, 0.08],
  [1002, 1002, 0.03],
  [1011, 1011, 0.57],
];
const RIGHT_RIM = [
  [770, 778, 0.37],
  [779, 781, 0.28],
  [782, 783, 0.5],
  [784, 785, -0.02],
  [786, 788, 0.45],
  [789, 789, 0.5],
];
/** The sleeve's hinge edge over the cover, per column from the left: [grey, alpha 0-255]. */
const STRIP = [
  [255, 255],
  [255, 255],
  [232, 120],
  [173, 59],
  ...[90, 102, 116, 129, 139, 144, 143, 136, 124, 110, 96, 82, 67, 53, 41, 30, 20, 12, 6, 3, 1].map((a) => [191, a]),
];

const frames = new Map<string, HTMLCanvasElement>();

/** The insert without its cover: the frame in the case colour with the template's rims,
 *  ticks, notches and finger bump. */
function frame(color: string): HTMLCanvasElement {
  const cached = frames.get(color);
  if (cached) return cached;
  const c = canvas(FW, FH);
  const g = c.getContext("2d")!;
  const plain = (x: number, y: number, w: number, h: number) => {
    g.fillStyle = color;
    g.fillRect(x, y, w, h);
  };
  plain(0, 0, FW, FH);
  for (const [y0, y1, a] of [...TOP_RIM, ...BOTTOM_RIM]) tint(g, a, 0, y0, FW, y1 - y0 + 1);
  for (let y = 1003; y <= 1010; y++) tint(g, 0.03 - (0.3 * (y - 1002)) / 8, 0, y, FW, 1);
  for (const [x0, x1, a] of RIGHT_RIM) tint(g, a, x0 + RX, 28, x1 - x0 + 1, 956);
  // Ticks along the top and bottom, spaced over the narrower insert.
  const sx = FW / 790;
  for (const [x, w] of [
    [84, 8],
    [291, 6],
    [497, 6],
    [704, 6],
  ])
    plain(Math.round(x * sx), 7, w, 18);
  for (const x of [84, 289, 495, 701]) plain(Math.round(x * sx), 990, 7, 14);
  // Right rim: notches, slots, the finger bump's caps.
  for (const [y0, y1] of [
    [84, 90],
    [922, 928],
    [110, 170],
    [840, 902],
    [306, 316],
    [696, 704],
  ])
    plain(771 + RX, y0, 11, y1 - y0 + 1);
  plain(777 + RX, 317, 5, 379);
  tint(g, 0.15, 777 + RX, 317, 5, 379);
  plain(783 + RX, 317, 2, 379);
  tint(g, 0.1, 770 + RX, 428, 20, 137);
  frames.set(color, c);
  return c;
}

function drawFront(c: HTMLCanvasElement, look: Look, img?: HTMLImageElement) {
  const g = c.getContext("2d")!;
  g.drawImage(frame(look.fav ? GOLD : look.shell), 0, 0);
  g.save();
  g.translate(ART.x, ART.y);
  g.beginPath();
  g.rect(0, 0, ART.w, ART.h);
  g.clip();
  drawArt(g, ART.w, ART.h, look, img, look.header ? HEAD_H : 0);
  if (look.header) {
    // Like a PS5 case's: a white band over the art, the wordmark at the left.
    g.filter = "none";
    g.fillStyle = "#f4f4f2";
    g.fillRect(0, 0, ART.w, HEAD_H);
    g.fillStyle = "rgb(0 0 0 / 0.18)";
    g.fillRect(0, HEAD_H, ART.w, 2);
    wordmark(g, 44, HEAD_H * 0.7, ART.w * 0.3, HEAD_H * 0.44, "left", "#111");
  }
  g.restore();
  STRIP.forEach(([v, a], x) => {
    g.fillStyle = `rgb(${v} ${v} ${v} / ${a / 255})`;
    g.fillRect(ART.x + x, ART.y, 1, ART.h);
  });
}

/** First letter or digit of a title, for the generated cover. */
function initial(title: string): string {
  return title.match(/[\p{L}\p{N}]/u)?.[0]?.toUpperCase() ?? "?";
}

/** Words into at most `max` lines of `width`; long words break anywhere. */
function wrap(g: CanvasRenderingContext2D, text: string, width: number, max: number): string[] {
  const lines: string[] = [];
  let line = "";
  for (const word of text.split(/\s+/)) {
    let next = line ? `${line} ${word}` : word;
    while (g.measureText(next).width > width) {
      if (line && next !== line) {
        lines.push(line);
        next = word;
        line = "";
        continue;
      }
      let cut = next.length - 1;
      while (cut > 1 && g.measureText(next.slice(0, cut)).width > width) cut--;
      lines.push(next.slice(0, cut));
      next = next.slice(cut);
    }
    line = next;
  }
  if (line) lines.push(line);
  if (lines.length > max) {
    lines.length = max;
    let last = lines[max - 1];
    while (last && g.measureText(`${last}…`).width > width) last = last.slice(0, -1);
    lines[max - 1] = `${last.trimEnd()}…`;
  }
  return lines;
}

const FILL: ArtFit = { zoom: 100, x: 0, y: 0 };

/** The cover in the insert's window (w x h px): the art, or a generated cover, and badges.
 *  `top`: the header's height; the art fills the window under it, top edge first. */
function drawArt(g: CanvasRenderingContext2D, w: number, h: number, look: Look, img?: HTMLImageElement, top = 0) {
  const u = U;
  g.filter = look.dim ? "saturate(0.3)" : "none";
  if (img) {
    // Filling the window, or where the user put it; window left uncovered shows a blurred
    // fill of the art.
    const [nw, nh] = [img.naturalWidth, img.naturalHeight];
    // The user's placement is for the art under the header; without it, the art fills.
    const f = top ? (look.fit ?? FILL) : FILL;
    const ah = h - top;
    const cover = Math.max(w / nw, ah / nh);
    const k = (cover * f.zoom) / 100;
    const [dw, dh] = [nw * k, nh * k];
    // Under a header, art taller than the window keeps its top (heads, titles) and loses
    // its bottom.
    const y0 = top && dh > ah ? top : top + (ah - dh) / 2;
    const [dx, dy] = [(w - dw) / 2 + (f.x / 1000) * w, y0 + (f.y / 1000) * ah];
    if (dx > 0.5 || dy > 0.5 || dx + dw < w - 0.5 || dy + dh < h - 0.5) {
      g.filter = `blur(${2 * u}px) brightness(0.7)${look.dim ? " saturate(0.3)" : ""}`;
      const kb = cover * 1.1;
      g.drawImage(img, (w - nw * kb) / 2, (h - nh * kb) / 2, nw * kb, nh * kb);
      g.filter = look.dim ? "saturate(0.3)" : "none";
    }
    g.drawImage(img, dx, dy, dw, dh);
  } else {
    // Generated cover: a store band, a huge cropped initial, the title.
    g.fillStyle = cssGradient(g, w, h, 165, [
      [0, `hsl(${look.hue} 50% 34%)`],
      [1, `hsl(${look.hue + 35} 55% 13%)`],
    ]);
    g.fillRect(0, 0, w, h);
    g.fillStyle = `hsl(${look.hue} 70% 75% / 0.2)`;
    g.font = `900 ${40 * u}px ${family()}`;
    g.textAlign = "right";
    g.textBaseline = "top";
    g.fillText(initial(look.title), w + 5 * u, 1 * u);
    g.textAlign = "left";
    g.fillStyle = "rgb(0 0 0 / 0.4)";
    g.fillRect(0, 0, w, 4.4 * u);
    g.fillStyle = "rgb(255 255 255 / 0.85)";
    g.font = `700 ${1.8 * u}px ${family()}`;
    g.letterSpacing = `${0.16 * 1.8 * u}px`;
    g.textBaseline = "middle";
    g.fillText(look.store.toUpperCase(), 2 * u, 2.2 * u);
    g.letterSpacing = "0px";
    g.font = `800 ${4.2 * u}px ${family()}`;
    g.textBaseline = "alphabetic";
    g.fillStyle = "#fff";
    g.shadowColor = "rgb(0 0 0 / 0.5)";
    g.shadowOffsetY = 0.3 * u;
    g.shadowBlur = 1 * u;
    // A long word gets smaller type (down to 60%) rather than a break inside it.
    const room = w - 4.4 * u;
    const longest = Math.max(...look.title.split(/\s+/).map((word) => g.measureText(word).width));
    const size = 4.2 * u * Math.max(0.6, Math.min(1, (0.97 * room) / longest));
    g.font = `800 ${size}px ${family()}`;
    const lines = wrap(g, look.title, room, 4);
    const lh = size * 1.05;
    lines.forEach((l, i) => g.fillText(l, 2.2 * u, h - 2.6 * u - (lines.length - 1 - i) * lh - 1 * u));
    g.shadowColor = "transparent";
  }
  g.filter = "none";

  // Badges, right-aligned under the band, wrapping to more rows.
  const badges: [string, string][] = [];
  if (look.hidden) badges.push(["Hidden", "rgb(0 0 0 / 0.65)"]);
  // Neutral like the rest (no accent colour, brand.md); the label says it.
  if (look.update) badges.push(["Update", "rgb(0 0 0 / 0.65)"]);
  if (!look.installed) badges.push(["Not installed", "rgb(0 0 0 / 0.65)"]);
  g.font = `600 ${2 * u}px ${family()}`;
  g.textBaseline = "middle";
  const [pad, gap, bh] = [0.8 * u, 0.6 * u, 3.2 * u];
  const rows: [string, string, number][][] = [[]];
  let rowW = 0;
  for (const [text, bg] of badges) {
    const bw = g.measureText(text).width + 2 * pad;
    if (rowW && rowW + gap + bw > w - 2.8 * u) {
      rows.push([]);
      rowW = 0;
    }
    rows.at(-1)!.push([text, bg, bw]);
    rowW += (rowW ? gap : 0) + bw;
  }
  rows.forEach((row, r) => {
    let x = w - 1.4 * u - row.reduce((sum, [, , bw], i) => sum + bw + (i ? gap : 0), 0);
    const y = 5.5 * u + r * (bh + gap);
    for (const [text, bg, bw] of row) {
      g.fillStyle = bg;
      g.beginPath();
      g.roundRect(x, y, bw, bh, 0.8 * u);
      g.fill();
      g.fillStyle = "#fff";
      g.fillText(text, x + pad, y + bh / 2);
      x += bw + gap;
    }
  });
}

/** The spine as on a PS5 case: colour caps, a white band with the wordmark, then the title
 *  in white on black, reading top to bottom. */
function drawSpine(c: HTMLCanvasElement, look: Look) {
  const g = c.getContext("2d")!;
  const [w, h] = [c.width, c.height];
  const cap = 0.027 * h;
  const band = cap + 0.21 * h;
  const body = band + 0.25 * U;
  g.fillStyle = look.fav ? GOLD : look.shell;
  g.fillRect(0, 0, w, h);
  g.fillStyle = "#fff";
  g.fillRect(0, cap, w, band - cap);
  tint(g, -0.3, 0, band, w, body - band);
  g.fillStyle = "#0b0b0c";
  g.fillRect(0, body, w, h - cap - body);
  g.save();
  g.translate(w / 2, (cap + band) / 2);
  g.rotate(Math.PI / 2);
  wordmark(g, 0, 0.25 * w, 0.6 * (band - cap), 0.5 * w, "center", "#000");
  g.restore();
  g.save();
  g.translate(w / 2, (body + h - cap) / 2);
  g.rotate(Math.PI / 2);
  g.font = `700 ${1.15 * U}px ${family()}`;
  g.textAlign = "center";
  g.textBaseline = "middle";
  g.fillStyle = "#fff";
  let t = look.title;
  while (t.length > 1 && g.measureText(t).width > h - cap - body - 3 * U) t = t.slice(0, -2) + "…";
  g.fillText(t, 0, 0);
  g.restore();
}

/** The disc as printed: a silver rim, a white label with the cover above a line in the case
 *  colour, the wordmark under it, and the clear hub round the hole. */
export function drawDisc(c: HTMLCanvasElement, look: DiscLook, img?: HTMLImageElement) {
  const g = c.getContext("2d")!;
  const R = c.width / 2;
  const at = (r: number) => {
    g.beginPath();
    g.arc(R, R, r * R, 0, 2 * Math.PI);
  };
  const ring = (outer: number, inner: number) => {
    at(outer);
    g.moveTo(R + inner * R, R);
    g.arc(R, R, inner * R, 0, 2 * Math.PI, true);
  };
  g.clearRect(0, 0, c.width, c.height);
  at(1);
  g.fillStyle = "rgb(155 152 147)";
  g.fill();
  at(0.96);
  g.fillStyle = "#fff";
  g.fill();
  const line = R + 0.55 * R;
  g.save();
  ring(0.94, 0.22);
  g.clip();
  g.beginPath();
  g.rect(0, 0, 2 * R, line - 0.015 * R);
  g.clip();
  const s = 2 * 0.94 * R;
  if (img) {
    // Filling the disc, or where the user put it; what that leaves open shows a blurred fill.
    const f = look.discFit ?? FILL;
    const cover = Math.max(s / img.naturalWidth, s / img.naturalHeight);
    const put = (k: number, x = 0, y = 0) => {
      const [iw, ih] = [img.naturalWidth * k, img.naturalHeight * k];
      g.drawImage(img, R - iw / 2 + x, R - ih / 2 + y, iw, ih);
    };
    if (look.discFit) {
      g.filter = `blur(${0.04 * R}px) brightness(0.7)`;
      put(cover * 1.1);
      g.filter = "none";
    }
    put((cover * f.zoom) / 100, (f.x / 1000) * s, (f.y / 1000) * s);
  } else {
    g.fillStyle = cssGradient(g, 2 * R, 2 * R, 165, [
      [0, `hsl(${look.hue} 50% 34%)`],
      [1, `hsl(${look.hue + 35} 55% 13%)`],
    ]);
    g.fillRect(0, 0, 2 * R, 2 * R);
  }
  g.restore();
  g.save();
  at(0.96);
  g.clip();
  g.fillStyle = look.fav ? GOLD : look.shell;
  g.fillRect(0, line - 0.015 * R, 2 * R, 0.03 * R);
  g.restore();
  wordmark(g, R, R + 0.71 * R, 0.6 * R, 0.13 * R, "center", "#000");
  g.globalCompositeOperation = "destination-out";
  at(0.21);
  g.fill();
  g.globalCompositeOperation = "source-over";
  ring(0.21, 0.115);
  g.fillStyle = "rgb(255 255 255 / 0.58)";
  g.fill();
  at(0.13);
  g.strokeStyle = "rgb(0 0 0 / 0.15)";
  g.lineWidth = 2;
  g.stroke();
}

/** Inside of the case, IN px per vh, in greys: the plastic colour tints it. */
const IN = 16;
function inside(w: number, draw: (g: CanvasRenderingContext2D, sx: number) => void): HTMLCanvasElement {
  const c = canvas(Math.round(w * IN), H * IN);
  const g = c.getContext("2d")!;
  const sx = c.width / w;
  g.scale(sx, IN);
  g.fillStyle = grey(205);
  g.fillRect(0, 0, w, H);
  // The rim wall, lit on top, its shadow inside.
  g.strokeStyle = grey(240);
  g.lineWidth = 0.5;
  g.strokeRect(0.25, 0.25, w - 0.5, H - 0.5);
  g.strokeStyle = grey(140);
  g.lineWidth = 0.15;
  g.strokeRect(0.6, 0.6, w - 1.2, H - 1.2);
  draw(g, sx);
  return c;
}

/** The tray: the disc well's rings, ribs above and below, the hub with its push button. */
function trayInside(): HTMLCanvasElement {
  const w = W - SP;
  return inside(w, (g, sx) => {
    const [cx, cy] = [w / 2, H / 2];
    const circle = (r: number) => {
      g.beginPath();
      g.arc(cx, cy, r, 0, 2 * Math.PI);
    };
    for (const [r, v, lw] of [
      [DISC_R + 0.35, 245, 0.5],
      [DISC_R + 0.7, 150, 0.2],
      [DISC_R - 0.05, 160, 0.15],
    ]) {
      circle(r);
      g.strokeStyle = grey(v);
      g.lineWidth = lw;
      g.stroke();
    }
    for (const y0 of [2.2, H - 4])
      for (let i = 0; i < 5; i++) {
        const y = y0 + i * 0.4;
        g.fillStyle = grey(235);
        g.fillRect(cx - 7, y, 14, 0.18);
        g.fillStyle = grey(150);
        g.fillRect(cx - 7, y + 0.18, 14, 0.08);
      }
    circle(2.4);
    g.fillStyle = grey(225);
    g.fill();
    g.strokeStyle = grey(150);
    g.lineWidth = 0.12;
    for (let i = 0; i < 12; i++) {
      const a = (i * Math.PI) / 6;
      g.beginPath();
      g.moveTo(cx + Math.cos(a), cy + Math.sin(a));
      g.lineTo(cx + 2.4 * Math.cos(a), cy + 2.4 * Math.sin(a));
      g.stroke();
    }
    circle(1);
    g.fillStyle = grey(190);
    g.fill();
    g.strokeStyle = grey(140);
    g.lineWidth = 0.08;
    g.stroke();
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.font = `700 ${0.42 * IN}px ${family()}`;
    g.fillStyle = grey(110);
    g.textAlign = "center";
    g.textBaseline = "middle";
    g.fillText("PUSH", cx * sx, cy * IN);
  });
}

/** The lid: two booklet clips along its outer edge (the texture's left, seen from inside). */
function lidInside(): HTMLCanvasElement {
  return inside(W, (g) => {
    for (const y of [0.18 * H, 0.82 * H]) {
      g.beginPath();
      g.roundRect(0.7, y - 2, 1.1, 4, 0.3);
      g.fillStyle = grey(240);
      g.fill();
      g.strokeStyle = grey(130);
      g.lineWidth = 0.12;
      g.stroke();
    }
  });
}

/** White fading out to the edge of a circle: the tilt highlight. */
function sheenTexture(): THREE.CanvasTexture {
  const c = canvas(256, 256);
  const g = c.getContext("2d")!;
  const grad = g.createRadialGradient(128, 128, 0, 128, 128, 127);
  grad.addColorStop(0, "#fff");
  grad.addColorStop(1, "rgb(255 255 255 / 0)");
  g.fillStyle = grad;
  g.fillRect(0, 0, 256, 256);
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  return t;
}

/** A soft bright band at 105° in the middle of a 3:1 strip, slid across the front. */
function glintTexture(): THREE.CanvasTexture {
  const c = canvas(768, 128);
  const g = c.getContext("2d")!;
  // The strip is 3 case widths by 1 case height.
  const [bw, bh] = [3 * W, H];
  g.scale(c.width / bw, c.height / bh);
  g.fillStyle = cssGradient(g, bw, bh, 105, [
    [0.42, "rgb(255 255 255 / 0)"],
    [0.5, "#fff"],
    [0.58, "rgb(255 255 255 / 0)"],
  ]);
  g.fillRect(0, 0, bw, bh);
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  return t;
}
