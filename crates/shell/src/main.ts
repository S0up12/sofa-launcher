import { mount } from "svelte";
import "@fontsource-variable/manrope";
import "./theme.css";
import App from "./App.svelte";

const target = document.getElementById("app");
if (!target) throw new Error("#app element missing");

// The cases' canvas text uses the font too: load it first, or the first cases are drawn in
// the fallback font. Bundled, so this is a local read.
await document.fonts.load("400 1em 'Manrope Variable'").catch(() => {});

export default mount(App, { target });
