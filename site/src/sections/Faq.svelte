<script lang="ts">
  import { faq as items } from "../faq";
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
