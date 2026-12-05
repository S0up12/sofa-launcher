<script lang="ts">
  import Glyph from "./Glyph.svelte";
  let scrolled = $state(false);
</script>

<svelte:window onscroll={() => (scrolled = scrollY > 24)} />

<header>
  <nav class="wrap" class:solid={scrolled} aria-label="Main">
    <a class="brand" href="#top" aria-label="sofa, home"><Glyph size="1.4rem" /><span>sofa</span></a>
    <ul>
      <li><a href="#features">Features</a></li>
      <li><a href="#how-it-works">How it works</a></li>
      <li><a href="#faq">FAQ</a></li>
    </ul>
    <a class="pill" href="#download">Download</a>
  </nav>
</header>

<style>
  /* Zero-height, so the hero starts at the top of the page and the nav floats over it. */
  header { position: sticky; top: 0; z-index: 10; height: 0; }
  nav { position: absolute; inset: 0 0 auto; display: flex; align-items: center; gap: 1.5rem; min-height: 64px; max-width: none; padding-inline: max(var(--gutter), calc((100% - var(--max)) / 2 + var(--gutter))); transition: background 0.2s, border-color 0.2s; border-bottom: 1px solid transparent; }
  nav.solid { background: rgb(11 13 18 / 0.72); backdrop-filter: blur(14px); -webkit-backdrop-filter: blur(14px); border-bottom-color: var(--line); }
  .brand { display: inline-flex; align-items: center; gap: 0.4rem; min-height: 44px; color: var(--focus); text-decoration: none; font-size: 1.5rem; font-weight: 300; letter-spacing: 0.06em; margin-right: auto; }
  ul { display: flex; gap: 0.25rem; list-style: none; margin: 0; padding: 0; }
  ul a { display: inline-flex; align-items: center; min-height: 44px; padding-inline: 0.75rem; color: var(--ink-muted); text-decoration: none; font-size: 0.95rem; transition: color 0.15s; }
  ul a:hover { color: var(--focus); }
  .pill { display: inline-flex; align-items: center; min-height: 44px; padding-inline: 1.25rem; border-radius: 999px; background: var(--focus); color: var(--stage); font-weight: 600; font-size: 0.95rem; text-decoration: none; }
  .pill:hover { background: #fff; }
  @media (max-width: 640px) { nav { flex-wrap: wrap; column-gap: 1rem; } ul { order: 3; width: 100%; overflow-x: auto; margin-inline: -0.75rem; } ul a { white-space: nowrap; } }
</style>
