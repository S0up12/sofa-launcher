<script lang="ts">
  import { links } from "../links";
</script>

<section id="download" aria-labelledby="download-title">
  <div class="wrap">
    <h2 id="download-title">Download sofa</h2>
    <p class="lead">Free for Windows. Installers and release notes are on GitHub Releases.</p>
    <a class="btn" href={links.download}>Download for Windows</a>

    <div class="support">
      <h3>Support sofa</h3>
      <p>sofa is free. If you like it, you can chip in.</p>
      <a href={links.kofi}>Ko-fi</a>
    </div>
  </div>
</section>

<style>
  section { padding-block: clamp(4rem, 10vw, 7rem); text-align: center; background: radial-gradient(ellipse 70% 60% at 50% 100%, var(--spotlight), var(--stage) 70%); }
  h2 { margin: 0; font-size: clamp(1.75rem, 4.5vw, 3rem); font-weight: 300; color: var(--focus); }
  .lead { margin: 1rem auto 2rem; max-width: 40ch; color: var(--ink-muted); }
  .btn { display: inline-flex; align-items: center; min-height: 48px; padding-inline: 1.75rem; border-radius: 999px; background: var(--focus); color: var(--stage); font-weight: 600; text-decoration: none; }
  .btn:hover { background: #fff; }
  .support { margin: clamp(3rem, 7vw, 5rem) auto 0; max-width: 44ch; padding-top: 2rem; border-top: 1px solid var(--line); }
  h3 { margin: 0 0 0.5rem; font-size: 1.2rem; font-weight: 400; color: var(--focus); }
  .support p { margin: 0; color: var(--ink-muted); }
  .support a { display: inline-flex; align-items: center; min-height: 44px; margin-top: 1.25rem; color: var(--focus); }
</style>
