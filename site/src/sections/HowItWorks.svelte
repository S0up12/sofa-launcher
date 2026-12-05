<script lang="ts"></script>

<section id="how-it-works" aria-labelledby="how-title">
  <div class="wrap">
    <h2 id="how-title">Set up once. Then it is just the couch.</h2>
    <ol>
      <li>
        <h3>Install sofa</h3>
        <p>Download the Windows installer from GitHub Releases and run it. sofa starts with Windows and keeps running in the background.</p>
      </li>
      <li>
        <h3>Connect your games and controller</h3>
        <p>A short setup walks you through it with the pad: your controller, the sign-in PIN, your TV if you have a Samsung one, and a scan of your game stores.</p>
      </li>
      <li>
        <h3>Sit down</h3>
        <p>Pick up the controller, choose a case and play. Press Guide any time to come back.</p>
      </li>
    </ol>
  </div>
</section>

<style>
  section { padding-block: clamp(4rem, 10vw, 7rem); background: linear-gradient(var(--stage), #07080c); }
  h2 { margin: 0 0 clamp(2rem, 5vw, 3.5rem); max-width: 20ch; font-size: clamp(1.75rem, 4.5vw, 3rem); font-weight: 300; line-height: 1.15; color: var(--focus); text-wrap: balance; }
  ol { list-style: none; margin: 0; padding: 0; counter-reset: s; display: grid; gap: 0; }
  li { counter-increment: s; display: grid; grid-template-columns: clamp(3rem, 8vw, 6rem) 1fr; gap: 1rem; padding-block: 1.75rem; border-top: 1px solid var(--line); }
  li::before { content: counter(s); font-size: clamp(2.5rem, 7vw, 4.5rem); font-weight: 200; line-height: 1; color: var(--ink-muted); }
  li::before { grid-row: span 2; }
  li > * { grid-column: 2; }
  h3 { margin: 0 0 0.4rem; font-size: clamp(1.2rem, 2.5vw, 1.6rem); font-weight: 400; color: var(--focus); }
  p { margin: 0; max-width: 56ch; color: var(--ink-muted); }
</style>
