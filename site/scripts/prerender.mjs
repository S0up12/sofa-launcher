// Runs after `vite build`: renders App.svelte to HTML and writes it, plus FAQPage JSON-LD, into
// dist/index.html so crawlers that do not run JavaScript (most AI crawlers) still see the content.
import { readFileSync, writeFileSync } from "node:fs";
import { createServer } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { render } from "svelte/server";

const vite = await createServer({ configFile: false, plugins: [svelte({ compilerOptions: { dev: false } })], tsconfig: "./tsconfig.json", resolve: { dedupe: ["three"] }, server: { middlewareMode: true }, appType: "custom", logLevel: "error" });
try {
  const { default: App } = await vite.ssrLoadModule("/src/App.svelte");
  const { faq } = await vite.ssrLoadModule("/src/faq.ts");
  const { body } = render(App);
  const ld = {
    "@context": "https://schema.org",
    "@type": "FAQPage",
    mainEntity: faq.map(([q, a]) => ({ "@type": "Question", name: q, acceptedAnswer: { "@type": "Answer", text: a } })),
  };
  const file = "dist/index.html";
  let html = readFileSync(file, "utf8");
  if (!html.includes('<div id="app"></div>')) throw new Error("prerender: #app placeholder not found");
  html = html
    .replace('<div id="app"></div>', `<div id="app">${body}</div>`)
    .replace("</head>", `<script type="application/ld+json">${JSON.stringify(ld).replaceAll("<", "\\u003c")}</script></head>`);
  writeFileSync(file, html);
  console.log("prerendered dist/index.html");
} finally {
  await vite.close();
}
