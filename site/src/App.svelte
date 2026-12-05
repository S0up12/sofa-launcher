<script lang="ts">
  // One page. Sections live in ./sections; the hero is the live 3D stage in ./Demo.svelte (lazy three.js).
  import Nav from "./sections/Nav.svelte";
  import Demo from "./Demo.svelte";
  import Features from "./sections/Features.svelte";
  import HowItWorks from "./sections/HowItWorks.svelte";
  import Download from "./sections/Download.svelte";
  import Faq from "./sections/Faq.svelte";
  import Footer from "./sections/Footer.svelte";
</script>

<Nav />
<main>
  <Demo />
  <Features />
  <HowItWorks />
  <Download />
  <Faq />
</main>
<Footer />
