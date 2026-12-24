// Button glyphs for the controller in use: SVGs in ./glyphs/<style>/<button>.svg (Kenney's
// Input Prompts, CC0), or a text label where there is no file.
import type { LucideIcon } from "@lucide/svelte";
import ArrowDownIcon from "@lucide/svelte/icons/arrow-down";
import ArrowLeftIcon from "@lucide/svelte/icons/arrow-left";
import ArrowRightIcon from "@lucide/svelte/icons/arrow-right";
import ArrowRightToLineIcon from "@lucide/svelte/icons/arrow-right-to-line";
import ArrowUpIcon from "@lucide/svelte/icons/arrow-up";
import CornerDownLeftIcon from "@lucide/svelte/icons/corner-down-left";
import DeleteIcon from "@lucide/svelte/icons/delete";
import SpaceIcon from "@lucide/svelte/icons/space";
import type { KeyMap, PadStyle } from "./agent";
import { tr } from "./i18n.svelte";

/** An icon button: pressed with A when the D-pad is on it, or clicked. `b` is the pad
 *  button (or key) that does the same from anywhere, shown in its label. */
/** `b`: the pad button that does the same; none for an icon only reached with the D-pad or mouse. */
/** `notice`: something new behind it (a dot, until dealt with). */
export type Tool = { label: string; icon: LucideIcon; b?: Button; run: () => void; fill?: boolean; hotkey?: string; notice?: boolean };

export function tool(b: Button | undefined, label: string, icon: LucideIcon, run: () => void, fill = false): Tool {
  return { b, label, icon, run, fill };
}

export type Button = "south" | "east" | "west" | "north" | "lb" | "rb" | "ls" | "rs" | "rt" | "lt" | "start" | "select";

const FILES = import.meta.glob<string>("./glyphs/*/*.svg", { eager: true, query: "?url", import: "default" });

const LABEL: Record<PadStyle, Record<Button, string>> = {
  xbox: { south: "A", east: "B", west: "X", north: "Y", lb: "LB", rb: "RB", ls: "LS", rs: "RS", rt: "RT", lt: "LT", start: "☰", select: "⧉" },
  playstation: { south: "✕", east: "○", west: "□", north: "△", lb: "L1", rb: "R1", ls: "L3", rs: "R3", rt: "R2", lt: "L2", start: "☰", select: "⧉" },
  // Positional, as SDL reports Nintendo pads: the bottom button (accept) is labelled B.
  nintendo: { south: "B", east: "A", west: "Y", north: "X", lb: "L", rb: "R", ls: "LS", rs: "RS", rt: "ZR", lt: "ZL", start: "+", select: "−" },
  steam_deck: { south: "A", east: "B", west: "X", north: "Y", lb: "L1", rb: "R1", ls: "L3", rs: "R3", rt: "R2", lt: "L2", start: "☰", select: "⧉" },
};

/** The Steam Deck has Xbox's A/B/X/Y, ☰ and ⧉ and PlayStation's L1/R1, L2/R2, L3/R3:
 *  drawn with those sets' glyphs. */
const DECK_FROM: Record<Button, "xbox" | "playstation"> = {
  south: "xbox", east: "xbox", west: "xbox", north: "xbox", start: "xbox", select: "xbox",
  lb: "playstation", rb: "playstation", lt: "playstation", rt: "playstation", ls: "playstation", rs: "playstation",
};

/** How a `KeyboardEvent.key` reads in a hint. */
export function keyLabel(key: string | undefined): string {
  // Settings saved before a key existed have none for it.
  if (!key) return "";
  if (key === " ") return tr("Space");
  if (key === "Escape") return "Esc";
  const arrow = { ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→" }[key];
  return arrow ?? (key.length === 1 ? key.toUpperCase() : key);
}

/** Keys drawn as a symbol on a key badge (the rest as their `keyLabel`). */
export const KEY_ICON: Record<string, LucideIcon> = {
  " ": SpaceIcon,
  Enter: CornerDownLeftIcon,
  Tab: ArrowRightToLineIcon,
  Backspace: DeleteIcon,
  ArrowUp: ArrowUpIcon,
  ArrowDown: ArrowDownIcon,
  ArrowLeft: ArrowLeftIcon,
  ArrowRight: ArrowRightIcon,
};

/** Hints show the pad's buttons, or with "keyboard" the keys set for them (`keys`). */
export type GlyphStyle = PadStyle | "keyboard";

export function glyph(style: GlyphStyle, button: Button, keys?: KeyMap): { url?: string; label: string } {
  if (style === "keyboard") return { label: keyLabel(keys?.[button] ?? "") };
  const dir = style === "steam_deck" ? DECK_FROM[button] : style;
  return { url: FILES[`./glyphs/${dir}/${button}.svg`], label: LABEL[style][button] };
}
