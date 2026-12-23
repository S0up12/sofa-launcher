<script lang="ts">
  import Glyph from "./Glyph.svelte";
  import { links } from "../links";
</script>

<footer>
  <div class="wrap">
    <div class="top">
      <a class="brand" href="#top" aria-label="sofa, back to top"><Glyph size="1.4rem" /><span>sofa</span></a>
      <p class="line">Get comfy. Get sofa.</p>
      <ul>
        <li><a href={links.github}>GitHub</a></li>
        <li><a href={links.releases}>Releases</a></li>
        <li><a href="/privacy/">Privacy</a></li>
        <li><a href="/security/">Security</a></li>
        <li><a href="/legal/">Legal</a></li>
      </ul>
    </div>
    <p class="legal">Not affiliated with Valve, Microsoft, Sony, Epic Games or GOG. All trademarks belong to their owners.</p>
    <p class="legal">&copy; 2026 sofa. Free and open source. Hosted on <a href={links.netlify}>Netlify</a>.</p>
  </div>
</footer>

<style>
  footer { padding-block: 3rem 2.5rem; border-top: 1px solid var(--line); }
  .top { display: flex; flex-wrap: wrap; align-items: center; gap: 1rem 2rem; margin-bottom: 1.5rem; }
  .brand { display: inline-flex; align-items: center; gap: 0.4rem; min-height: 44px; color: var(--focus); text-decoration: none; font-size: 1.5rem; font-weight: 300; letter-spacing: 0.06em; }
  .line { margin: 0; margin-right: auto; color: var(--ink-muted); }
  ul { display: flex; flex-wrap: wrap; gap: 0.5rem; list-style: none; margin: 0; padding: 0; }
  ul a { display: inline-flex; align-items: center; min-height: 44px; padding-inline: 0.75rem; color: var(--ink); }
  .legal { margin: 0.25rem 0; font-size: 0.85rem; color: var(--ink-muted); }
  .legal a { color: inherit; }
</style>
