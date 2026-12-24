// Every text the launcher and the setup window show is there in English and in Dutch.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";
import { nl } from "../src/nl.ts";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");

/** The literals of `tr("…")`, `trCount(n, "…", "…")` and the setup's `failed("…", …)`. */
function used(source: string): Set<string> {
  const found = new Set<string>();
  for (const m of source.matchAll(/\b(?:tr|failed)\(\s*"((?:[^"\\]|\\.)*)"/g)) found.add(JSON.parse(`"${m[1]}"`));
  for (const m of source.matchAll(/\btrCount\([^"]*"([^"]*)", "([^"]*)"/g)) found.add(m[1]).add(m[2]);
  return found;
}

function check(source: string, table: Record<string, string>) {
  const dutchMissing = [...used(source)].filter((text) => !table[text]?.trim());
  assert.deepEqual(dutchMissing, [], "no Dutch for these");
  // Tables such as LAYOUT_LABEL hold the text and `tr` gets a variable: any mention counts.
  const englishMissing = Object.keys(table).filter((text) => !source.includes(JSON.stringify(text)));
  assert.deepEqual(englishMissing, [], "these are not in the English source any more");
  const names = (s: string) => (s.match(/\{\w*\}/g) ?? []).sort();
  for (const [en, dutch] of Object.entries(table)) assert.deepEqual(names(dutch), names(en), en);
}

test("launcher: no text without Dutch, no Dutch without a text", () => {
  const files = readdirSync(new URL("../src/", import.meta.url)).filter((f) => /\.(svelte|ts)$/.test(f) && f !== "nl.ts");
  check(files.map((f) => read(`../src/${f}`)).join("\n"), nl);
});

test("setup window: the same", () => {
  const table = new Function(`${read("../../setup/ui/nl.js")}; return NL`)() as Record<string, string>;
  check(read("../../setup/ui/setup.js") + read("../../setup/src/main.rs"), table);
});
