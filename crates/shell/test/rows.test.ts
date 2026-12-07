// Run with `npm test` (node strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";
import { moveInRows, topFor } from "../src/grid.ts";
import { caseKey, libraryLines, spotOf, type GameTile, type Source } from "../src/library.ts";

const game = (id: string, source: Source, more: Partial<GameTile> = {}): GameTile => ({
  id,
  title: id,
  source,
  installed: true,
  ...more,
});
const tiles = [
  game("a", "steam", { last_played: 1 }),
  game("b", "epic", { last_played: 2, favorite: true }),
  game("c", "folder"),
  game("d", "manual"),
  game("e", "steam", { last_played: 3, installed: false }),
];

test("rows: last played, favourites, then each store once", () => {
  const lines = libraryLines(tiles, false);
  assert.deepEqual(
    lines.map((l) => [l.name, l.tiles.map((t) => t.id).join("")]),
    [
      ["Continue playing", "ba"],
      ["Favourites", "b"],
      ["Steam", "ae"],
      ["Epic", "b"],
      ["PC", "cd"],
    ],
  );
  const keys = lines.flatMap((l) => l.tiles.map((t) => caseKey(l, t)));
  assert.equal(new Set(keys).size, keys.length, "a case per place");
  assert.deepEqual(libraryLines(tiles, true).map((l) => l.name), ["Steam", "Epic", "PC"]);
  assert.deepEqual(libraryLines([], false), []);
});

test("the focus stays in its row, else goes to the game's store", () => {
  const lines = libraryLines(tiles, false);
  assert.deepEqual(spotOf(lines, "favorites", "b"), { line: 1, col: 0 });
  assert.deepEqual(spotOf(lines, "favorites", "a"), { line: 2, col: 0 });
  assert.deepEqual(spotOf(lines, "gone", "d"), { line: 4, col: 1 });
  assert.deepEqual(spotOf([], "recent", undefined), { line: 0, col: 0 });
});

test("up and down keep the place on screen, edges stop", () => {
  const sizes = [20, 3, 30];
  const starts = [10, 0, 5];
  assert.deepEqual(moveInRows({ line: 0, col: 11 }, "down", sizes, starts), { line: 1, col: 1 });
  assert.deepEqual(moveInRows({ line: 0, col: 16 }, "down", sizes, starts), { line: 1, col: 2 });
  assert.deepEqual(moveInRows({ line: 1, col: 2 }, "down", sizes, starts), { line: 2, col: 7 });
  assert.deepEqual(moveInRows({ line: 2, col: 7 }, "down", sizes, starts), { line: 2, col: 7 });
  assert.deepEqual(moveInRows({ line: 0, col: 3 }, "up", sizes, starts), { line: 0, col: 3 });
  assert.deepEqual(moveInRows({ line: 1, col: 2 }, "right", sizes, starts), { line: 1, col: 2 });
  assert.deepEqual(moveInRows({ line: 1, col: 0 }, "left", sizes, starts), { line: 1, col: 0 });
  // A row scrolls just far enough.
  assert.equal(topFor(8, 0, 20, 1, 8), 1);
  assert.equal(topFor(7, 0, 20, 1, 8), 0);
});
