<!-- The focus in a row of buttons: one droplet behind them that flows from button to button
     (drop.ts). Put it in the row (positioned, its own stacking context) before the buttons. -->
<script lang="ts">
  import { dropHeight, still, stepDrop, type Drop } from "./drop";

  /** The focused button's place in the row, -1: none. `motion` off: it is there at once. */
  let { at, motion }: { at: number; motion: boolean } = $props();

  let el: HTMLElement;
  let now: Drop | undefined;
  let to = still(0, 0);
  let dir = 1;
  let frame = 0;
  let box = { top: 0, height: 0 };

  function paint() {
    if (!now) return;
    const height = box.height * dropHeight(now);
    el.style.left = `${now.left}px`;
    el.style.width = `${Math.max(1, now.right - now.left)}px`;
    el.style.top = `${box.top + (box.height - height) / 2}px`;
    el.style.height = `${height}px`;
  }

  /** Go to the focused button; `jump`: be there at once. */
  function go(jump: boolean) {
    const button = el.parentElement!.querySelectorAll<HTMLElement>(":scope > button")[at];
    if (!button) {
      now = undefined; // shrinks away where it is; next time it comes up on the button
      cancelAnimationFrame(frame);
      return;
    }
    // Laid-out places (not on-screen ones): the row or the button may be scaled.
    const over = button.offsetHeight * 0.05;
    to = still(button.offsetLeft - over, button.offsetLeft + button.offsetWidth + over);
    box = { top: button.offsetTop - over, height: button.offsetHeight + 2 * over };
    cancelAnimationFrame(frame);
    if (jump || !now) {
      now = to;
      return paint();
    }
    dir = to.left + to.right - now.left - now.right;
    let last = performance.now();
    const tick = (t: number) => {
      now = stepDrop(now!, to, dir, Math.min(0.05, Math.max(0.001, (t - last) / 1000)));
      last = t;
      paint();
      if (now !== to) frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
  }

  $effect(() => {
    void at;
    go(!motion);
  });
  $effect(() => {
    // Another screen size, or a row that changed.
    const seen = new ResizeObserver(() => go(true));
    seen.observe(el.parentElement!);
    return () => {
      seen.disconnect();
      cancelAnimationFrame(frame);
    };
  });
</script>

<span bind:this={el} class={["drop", { on: at >= 0, motion }]} aria-hidden="true"></span>

<style>
  .drop {
    position: absolute;
    z-index: -1;
    border-radius: var(--drop-radius, 100vh);
    background: var(--focus);
    pointer-events: none;
    opacity: 0;
    scale: 0.6;
  }

  .drop.on {
    opacity: 1;
    scale: 1;
  }

  .drop.motion {
    transition:
      opacity 120ms ease-out,
      scale 200ms cubic-bezier(0.3, 1.6, 0.5, 1);
  }
</style>
