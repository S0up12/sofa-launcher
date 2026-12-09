import { defineConfig } from "vite";
import { resolve } from "node:path";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// The demo imports the launcher's own 3D stage from crates/shell (one source of truth).
// Those files would resolve `three` from crates/shell/node_modules, which a site-only build
// (Netlify) never installs: dedupe resolves it (and its `three/addons/*` exports) from here.

export default defineConfig({
  plugins: [svelte()],
  // One tsconfig for everything, also the shell files (their own tsconfig extends a package
  // only crates/shell installs).
  tsconfig: "./tsconfig.json",
  resolve: { dedupe: ["three"] },
  server: { fs: { allow: [".."] } },
  // The lazy demo chunk is three.js (~560 kB, ~145 kB gzip); everything else is small.
  build: { target: "es2022", assetsInlineLimit: 0, chunkSizeWarningLimit: 600,
    // Home plus the static legal pages (privacy/, security/, legal/).
    rollupOptions: { input: { index: resolve(import.meta.dirname, "index.html"), privacy: resolve(import.meta.dirname, "privacy/index.html"), security: resolve(import.meta.dirname, "security/index.html"), legal: resolve(import.meta.dirname, "legal/index.html") } },
  },
});
