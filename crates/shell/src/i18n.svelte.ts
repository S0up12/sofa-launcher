// The launcher's language. Texts are written in English in the code; `tr` gives the Dutch
// (nl.ts) when Dutch is on, also in text already on screen. The agent says which it is.
import { nl, type Key } from "./nl";

let dutch = $state(navigator.language.startsWith("nl"));

export function setDutch(on: boolean): void {
  dutch = on;
  document.documentElement.lang = on ? "nl" : "en";
}

/** `text` in the language in use (English where there is no Dutch), its {names} filled in. */
export function tr(text: Key, values: Record<string, string | number> = {}): string {
  const shown: string = (dutch && nl[text]) || text;
  return shown.replace(/\{(\w+)\}/g, (all, name: string) => String(values[name] ?? all));
}

/** `tr` for a number of things: `one` for 1, else `many`. */
export function trCount(n: number, one: Key, many: Key): string {
  return tr(n === 1 ? one : many, { n });
}

/** For dates and times: the user's own variant of the language (en-GB, nl-BE) if there is one. */
export function locale(): string {
  const code = dutch ? "nl" : "en";
  return navigator.languages.find((l) => l.startsWith(code)) ?? code;
}
