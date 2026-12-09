import "@fontsource-variable/manrope";
import "./app.css";
import { hydrate, mount } from "svelte";
import App from "./App.svelte";

const target = document.getElementById("app")!;
// The built page is prerendered (scripts/prerender.mjs): hydrate it. In `vite dev` it is empty: mount.
(target.firstChild ? hydrate : mount)(App, { target });
