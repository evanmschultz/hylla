// Astro 6.1.10 config — Hylla's local copy of ta's templates_embed.
//
// outDir defaults to ./dist/ inside this directory. We DO NOT mirror ta's
// go:embed-target path (../../internal/templates_html_embed/dist/) because
// Hylla doesn't have that Go embed package — that's ta-specific. Wails app
// will consume the build from wherever it gets wired in a later drop.
import { defineConfig } from 'astro/config';

export default defineConfig({
  server: { port: 4347, host: true },
});
