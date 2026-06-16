import { defineConfig } from 'astro/config';
import solidJs from '@astrojs/solid-js';

// Hylla wails app frontend — Astro + SolidJS, output: static so the wails
// Go host can //go:embed all:frontend/dist at compile time.
// Port 4348 matches wails.json frontend:dev:serverUrl.
export default defineConfig({
  integrations: [solidJs()],
  output: 'static',
  // Canonicalize every route to its trailing-slash directory form. The Wails
  // devserver/AssetServer injects the runtime (window.go bindings) only into the
  // directory-index response (e.g. /graphs/), NOT the bare /graphs — so without
  // this, /graphs and /search loaded binding-less and the FE silently fell back
  // to mock data. With 'always' the dev server redirects /graphs -> /graphs/ and
  // the static build emits /graphs/index.html, so every route gets the bindings.
  trailingSlash: 'always',
  build: { format: 'directory' },
  server: {
    port: 4348,
    host: true,
  },
});
