/** The droplet that marks the focused button of a row (Drop.svelte): each end is on its own
 *  spring. The end in front is quick, the one behind follows, so it stretches on its way and
 *  is pressed together where it lands. `rest`: its width at rest, which goes over from one
 *  button's to the next's. */
export type Drop = { left: number; right: number; vLeft: number; vRight: number; rest: number };

/** Spring speed (rad/s) and damping (1: no overshoot) of the end in front and behind. */
const LEAD = { w: 70, z: 0.9 };
const TRAIL = { w: 25, z: 0.6 };
/** Longest spring step (s): longer ones are cut up, so a slow frame cannot blow it up. */
const STEP = 0.004;

export const still = (left: number, right: number): Drop => ({ left, right, vLeft: 0, vRight: 0, rest: right - left });

/** `dt` seconds on towards `to`; `dir`: the way it is going (> 0 right). Exactly `to` once
 *  it has settled. */
export function stepDrop(d: Drop, to: Drop, dir: number, dt: number): Drop {
  let { left, right, vLeft, vRight, rest } = d;
  const [l, r] = dir > 0 ? [TRAIL, LEAD] : [LEAD, TRAIL];
  const n = Math.ceil(dt / STEP);
  const h = dt / n;
  for (let i = 0; i < n; i++) {
    vLeft += (l.w * l.w * (to.left - left) - 2 * l.z * l.w * vLeft) * h;
    vRight += (r.w * r.w * (to.right - right) - 2 * r.z * r.w * vRight) * h;
    left += vLeft * h;
    right += vRight * h;
    rest += (to.rest - rest) * LEAD.w * 0.5 * h;
  }
  const rests = (x: number, at: number, v: number) => Math.abs(x - at) < 0.2 && Math.abs(v) < 8;
  return rests(left, to.left, vLeft) && rests(right, to.right, vRight) ? to : { left, right, vLeft, vRight, rest };
}

/** How high it is, 1 at rest: as if it holds the same amount of water. */
export const dropHeight = (d: Drop) =>
  Math.min(1.15, Math.max(0.6, Math.sqrt(d.rest / Math.max(1, d.right - d.left))));
