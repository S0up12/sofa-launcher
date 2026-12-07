<!-- A game's disc as the stage prints it (stage.ts): the case editor's choices and placing. -->
<script lang="ts">
  import { drawDisc, type DiscLook } from "./stage";

  /** `art`: image URL (none: the generated print); `size`: pixels across. */
  let { look, art, size, onbroken }: { look: DiscLook; art?: string; size: number; onbroken?: () => void } = $props();

  let el: HTMLCanvasElement;
  let img = $state.raw<HTMLImageElement>();

  $effect(() => {
    img = undefined;
    if (!art) return;
    const next = new Image();
    let gone = false;
    next.src = art;
    next.decode().then(
      () => !gone && (img = next),
      () => !gone && onbroken?.(),
    );
    return () => (gone = true);
  });

  $effect(() => {
    // Nothing until the picture is there: no other print flashes first.
    if (art && !img) return;
    el.width = el.height = size;
    drawDisc(el, look, img);
  });
</script>

<canvas bind:this={el} width={size} height={size}></canvas>

<style>
  canvas {
    display: block;
    height: 100%;
    aspect-ratio: 1;
  }
</style>
