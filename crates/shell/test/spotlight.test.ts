import assert from "node:assert/strict";
import { test } from "node:test";
import { layoutsOn, moveInLayout } from "../src/grid.ts";

test("spotlight: one row that stops at its ends", () => {
  assert.equal(moveInLayout(3, "right", 5, "spotlight"), 4);
  assert.equal(moveInLayout(4, "right", 5, "spotlight"), 4);
  assert.equal(moveInLayout(0, "left", 5, "spotlight"), 0);
  assert.equal(moveInLayout(2, "down", 5, "spotlight"), 2);
});

test("spotlight: can be switched off, but not as the start layout", () => {
  assert.ok(!layoutsOn({ default_layout: "wall", hidden_layouts: ["spotlight"] }).includes("spotlight"));
  assert.ok(layoutsOn({ default_layout: "spotlight", hidden_layouts: ["spotlight"] }).includes("spotlight"));
});
