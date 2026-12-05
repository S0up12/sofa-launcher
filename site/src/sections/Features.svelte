<script lang="ts"></script>

<section id="features" aria-labelledby="features-title">
  <div class="wrap">
    <h2 id="features-title">Everything a console does, on the PC you already have.</h2>
    <div class="grid">
      <article class="wide">
        <svg viewBox="0 0 32 32" aria-hidden="true"><rect x="5" y="9" width="8" height="14" rx="1.5"/><rect x="12" y="6" width="8" height="17" rx="1.5"/><rect x="19" y="9" width="8" height="14" rx="1.5"/><path d="M3 27h26"/></svg>
        <h3>A shelf of game cases</h3>
        <p>Steam, Epic, GOG, EA, Ubisoft, Battle.net, Rockstar and Xbox games gather in one library. Browse it case by case, sorted by recent, title, most played or favourites.</p>
      </article>
      <article>
        <svg viewBox="0 0 32 32" aria-hidden="true"><rect x="4" y="12" width="24" height="9" rx="2"/><path d="M9 25h14M10 12V9M22 12V9"/></svg>
        <h3>Sign in with the pad</h3>
        <p>At the lock screen sofa shows a number pad, so you enter your Windows PIN with the controller.</p>
      </article>
      <article>
        <svg viewBox="0 0 32 32" aria-hidden="true"><rect x="4" y="7" width="24" height="15" rx="2"/><path d="M12 26h8"/></svg>
        <h3>TV on, TV off</h3>
        <p>Pair a Samsung TV once. It switches on when the PC wakes and off when it sleeps.</p>
      </article>
      <article>
        <svg viewBox="0 0 32 32" aria-hidden="true"><path d="M7 5l5 18 3-7 7-3z"/><path d="M16 16l6 7"/></svg>
        <h3>Controller as mouse</h3>
        <p>Outside the launcher and games, a stick moves the pointer and the other scrolls. Speed and deadzone are yours to set.</p>
      </article>
      <article>
        <svg viewBox="0 0 32 32" aria-hidden="true"><circle cx="16" cy="16" r="11"/><path d="M12 16h8M16 12v8"/></svg>
        <h3>A Guide button for mid-game</h3>
        <p>Press Guide and sofa comes forward. Switch games, adjust things, then get back to playing.</p>
      </article>
      <article class="wide">
        <svg viewBox="0 0 32 32" aria-hidden="true"><rect x="6" y="5" width="20" height="22" rx="2"/><path d="M10 21l5-6 3 3 4-5"/></svg>
        <h3>Covers that fill in themselves</h3>
        <p>Covers, logos and backgrounds come from SteamGridDB or the Steam store. When a game has no art, sofa makes a cover instead of leaving a gap. Xbox, PlayStation and Nintendo button styles are built in.</p>
      </article>
    </div>
  </div>
</section>

<style>
  section { padding-block: clamp(4rem, 10vw, 7rem); }
  h2 { margin: 0 0 clamp(2rem, 5vw, 3.5rem); max-width: 22ch; font-size: clamp(1.75rem, 4.5vw, 3rem); font-weight: 300; line-height: 1.15; color: var(--focus); text-wrap: balance; }
  .grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 1px; background: var(--line); border: 1px solid var(--line); border-radius: var(--radius); overflow: hidden; }
  article { background: var(--stage); padding: clamp(1.25rem, 3vw, 2rem); }
  .wide { grid-column: span 2; background: var(--spotlight); }
  .grid > :last-child { grid-column: 1 / -1; }
  svg { width: 32px; height: 32px; fill: none; stroke: var(--focus); stroke-width: 1.5; stroke-linecap: round; stroke-linejoin: round; margin-bottom: 1rem; }
  h3 { margin: 0 0 0.5rem; font-size: 1.15rem; font-weight: 600; color: var(--ink); }
  p { margin: 0; color: var(--ink-muted); font-size: 0.98rem; }
  @media (max-width: 860px) { .grid { grid-template-columns: repeat(2, 1fr); } .wide { grid-column: span 2; } }
  @media (max-width: 560px) { .grid { grid-template-columns: 1fr; } .wide { grid-column: auto; } }
</style>
