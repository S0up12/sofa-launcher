import assert from "node:assert/strict";
import { test } from "node:test";
import { lapsTo, layoutsOn, moveInLayout, strip } from "../src/grid.ts";

test("spotlight: goes round, but not with a few games", () => {
  assert.equal(moveInLayout(4, "right", 5, "spotlight"), 0);
  assert.equal(moveInLayout(0, "left", 5, "spotlight"), 4);
  assert.equal(moveInLayout(2, "down", 5, "spotlight"), 2);
  assert.equal(moveInLayout(3, "right", 4, "spotlight"), 3);
  assert.equal(moveInLayout(0, "left", 4, "spotlight"), 0);
  assert.equal(moveInLayout(4, "right", 5, "shelf"), 4);
});

test("spotlight: past the end every case stays the same one, a place further", () => {
  const keys = (focused: number, lap: number) => strip(focused, lap, 5, 3, 7).map((s) => `${s.lap}/${s.index}`);
  const before = keys(4, 0);
  assert.equal(new Set(before).size, 11, "each its own, also with a game in it twice");
  assert.equal(lapsTo(4, 0, 5), 1);
  assert.deepEqual(keys(0, 1).slice(0, -1), before.slice(1));
  assert.equal(lapsTo(0, 4, 5), -1);
  assert.equal(lapsTo(1, 3, 5), 0);
});

test("spotlight: the strip of a few games, or none, has ends", () => {
  assert.deepEqual(strip(1, 0, 3, 7, 14).map((s) => [s.index, s.d]), [[0, -1], [1, 0], [2, 1]]);
  assert.deepEqual(strip(0, 0, 0, 7, 14), []);
});

test("spotlight: can be switched off, but not as the start layout", () => {
  assert.ok(!layoutsOn({ default_layout: "wall", hidden_layouts: ["spotlight"] }).includes("spotlight"));
  assert.ok(layoutsOn({ default_layout: "spotlight", hidden_layouts: ["spotlight"] }).includes("spotlight"));
});
