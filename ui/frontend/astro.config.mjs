import { defineConfig } from 'astro/config';
import solidJs from '@astrojs/solid-js';

// Hylla wails app frontend — Astro + SolidJS, output: static so the wails
// Go host can //go:embed all:frontend/dist at compile time.
// Port 4348 matches wails.json frontend:dev:serverUrl.
export default defineConfig({
  integrations: [solidJs()],
  output: 'static',
  server: {
    port: 4348,
    host: true,
  },
});
