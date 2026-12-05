<script lang="ts">
  const items = [
    ["Is sofa free?", "Yes. sofa is free and open source."],
    ["Which game stores does it find?", "Steam, Epic, GOG, EA, Ubisoft, Battle.net, Rockstar and Xbox. sofa scans them during setup, and you can rescan any time from Settings."],
    ["Which controllers work?", "Xbox and PlayStation style controllers. sofa shows the right button symbols for Xbox, PlayStation or Nintendo layouts. A keyboard and mouse work too."],
    ["Do I need an account? Where does my data go?", "No account and no cloud. Your library, settings and PIN setup stay on your PC, and there is no telemetry. Only a game's name or store id is ever sent out, to fetch its cover art."],
    ["Which TVs can sofa switch on and off?", "Samsung TVs on the same network as the PC. You can skip this step; everything else works without it."],
    ["Does it replace Steam?", "No. sofa launches your games through their own stores and sits in front of them. Your libraries and installs stay where they are."],
    ["Is sofa affiliated with Valve, Microsoft or Sony?", "No. sofa is independent. Steam, Xbox, PlayStation and the other names belong to their owners."],
  ];
</script>

<section id="faq" aria-labelledby="faq-title">
  <div class="wrap">
    <h2 id="faq-title">Questions</h2>
    <div class="list">
      {#each items as [q, a] (q)}
        <details>
          <summary>{q}</summary>
          <p>{a}</p>
        </details>
      {/each}
    </div>
  </div>
</section>

<style>
  section { padding-block: clamp(4rem, 10vw, 7rem); }
  .wrap { max-width: 820px; }
  h2 { margin: 0 0 2rem; font-size: clamp(1.75rem, 4.5vw, 3rem); font-weight: 300; color: var(--focus); }
  details { border-top: 1px solid var(--line); }
  details:last-child { border-bottom: 1px solid var(--line); }
  summary { cursor: pointer; display: flex; justify-content: space-between; align-items: center; gap: 1rem; min-height: 56px; padding-block: 0.75rem; color: var(--ink); font-weight: 500; list-style: none; }
  summary::-webkit-details-marker { display: none; }
  summary::after { content: "+"; flex: none; font-size: 1.5rem; font-weight: 300; color: var(--ink-muted); }
  details[open] summary::after { content: "\2212"; }
  p { margin: 0 0 1.25rem; max-width: 62ch; color: var(--ink-muted); }
</style>
