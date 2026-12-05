// UI sounds: short soft tones made with Web Audio (no files, nothing to license).
import type { Nav } from "./grid";

/** One tone: pitch from → to (Hz), length, loudness at full volume, wave. */
type Tone = { from: number; to?: number; ms: number; gain: number; wave?: OscillatorType };

export type Sound = "move" | "tab" | "accept" | "back" | "open" | "toggle" | "launch";

const SOUNDS: Record<Sound, Tone[]> = {
  // A light tick for each step.
  move: [{ from: 880, to: 820, ms: 40, gain: 0.1 }],
  // LB/RB: a lower, rounder pair, like turning a page.
  tab: [
    { from: 520, to: 560, ms: 45, gain: 0.1, wave: "triangle" },
    { from: 620, to: 660, ms: 55, gain: 0.08, wave: "triangle" },
  ],
  accept: [
    { from: 660, ms: 60, gain: 0.14 },
    { from: 990, ms: 90, gain: 0.14 },
  ],
  back: [
    { from: 740, ms: 60, gain: 0.12 },
    { from: 494, ms: 90, gain: 0.12 },
  ],
  // Settings, search, the Guide menu, the case editor: three rising notes.
  open: [
    { from: 523, ms: 50, gain: 0.1, wave: "triangle" },
    { from: 659, ms: 50, gain: 0.1, wave: "triangle" },
    { from: 784, ms: 110, gain: 0.1, wave: "triangle" },
  ],
  // A switch flipped (view, layout, hidden, installed, favourite): one bright blip.
  toggle: [{ from: 1175, to: 1320, ms: 50, gain: 0.09, wave: "triangle" }],
  // A game starts: a rising sweep, then a chord's notes going up.
  launch: [
    { from: 392, to: 784, ms: 260, gain: 0.12 },
    { from: 784, ms: 90, gain: 0.1 },
    { from: 988, ms: 90, gain: 0.1 },
    { from: 1175, ms: 260, gain: 0.1 },
  ],
};

const NAV_SOUND: Partial<Record<Nav, Sound>> = {
  up: "move",
  down: "move",
  left: "move",
  right: "move",
  left_shoulder: "tab",
  right_shoulder: "tab",
  accept: "accept",
  back: "back",
  settings: "open",
  search: "open",
  menu: "open",
  guide: "open",
  art: "open",
  layout: "toggle",
  view: "toggle",
  installed: "toggle",
  west: "toggle",
};

let ctx: AudioContext | undefined;

/** Play `sound` at `volume` (0-100); 0 or `undefined` plays nothing. */
export function play(sound: Sound | undefined, volume: number) {
  if (!sound || volume <= 0) return;
  ctx ??= new AudioContext();
  // Loudness is heard logarithmically: a square curve makes the slider feel even.
  const v = (Math.min(volume, 100) / 100) ** 2;
  let t = ctx.currentTime;
  for (const tone of SOUNDS[sound]) {
    const osc = ctx.createOscillator();
    const amp = ctx.createGain();
    const end = t + tone.ms / 1000;
    osc.type = tone.wave ?? "sine";
    osc.frequency.setValueAtTime(tone.from, t);
    osc.frequency.linearRampToValueAtTime(tone.to ?? tone.from, end);
    // A quick rise and an exponential fall: no click at either end.
    amp.gain.setValueAtTime(0.0001, t);
    amp.gain.exponentialRampToValueAtTime(Math.max(tone.gain * v, 0.0002), t + 0.005);
    amp.gain.exponentialRampToValueAtTime(0.0001, end);
    osc.connect(amp).connect(ctx.destination);
    osc.start(t);
    osc.stop(end + 0.01);
    t = end;
  }
}

/** The sound for a pad/keyboard step, if it has one. */
export const navSound = (nav: Nav): Sound | undefined => NAV_SOUND[nav];
