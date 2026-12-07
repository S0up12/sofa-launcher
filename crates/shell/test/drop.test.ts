import assert from "node:assert/strict";
import { test } from "node:test";
import { dropHeight, still, stepDrop, type Drop } from "../src/drop.ts";

/** Frames of 1/60 s until it rests. */
function run(from: Drop, to: Drop, dir: number): Drop[] {
  const out = [from];
  while (out.at(-1) !== to && out.length < 200) out.push(stepDrop(out.at(-1)!, to, dir, 1 / 60));
  return out;
}

test("stretches on its way, is pressed together on landing, and rests in time", () => {
  for (const dir of [1, -1]) {
    const to = still(60 * dir, 60 * dir + 50);
    const frames = run(still(0, 50), to, dir);
    const widths = frames.map((d) => d.right - d.left);
    assert.ok(Math.max(...widths) > 65, `stretch ${Math.max(...widths)}`);
    assert.ok(Math.min(...widths) < 48, `squash ${Math.min(...widths)}`);
    assert.ok(frames.length < 30, `${frames.length} frames`);
    assert.equal(frames.at(-1), to);
  }
});

test("turning round halfway goes on from where it is", () => {
  const half = run(still(0, 50), still(60, 110), 1)[4];
  const next = stepDrop(half, still(0, 50), -1, 1 / 60);
  assert.ok(Math.abs(next.right - half.right) < 20);
  assert.equal(run(half, still(0, 50), -1).at(-1)!.left, 0);
});

test("a slow frame does not throw it off", () => {
  const d = stepDrop(still(0, 50), still(600, 650), 1, 0.5);
  assert.ok(Math.abs(d.left - 600) < 5 && Math.abs(d.right - 650) < 5);
  assert.equal(dropHeight({ ...still(0, 500), rest: 50 }), 0.6);
});

test("off to a wider button it does not swell first", () => {
  const first = stepDrop(still(0, 114), still(120, 280), 1, 1 / 60);
  assert.ok(dropHeight(first) <= 1, `${dropHeight(first)}`);
});
