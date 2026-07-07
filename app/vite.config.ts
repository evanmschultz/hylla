import { defineConfig } from "vite";
import solid from "vite-plugin-solid";

// @ts-expect-error process is a nodejs global
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(async () => ({
  plugins: [solid()],

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1430,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1431,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
    // 4. Forward every route `src/api/client.ts` / `src/lib/events.ts` call
    // to the real `hylla-fe-api` axum devserver (127.0.0.1:4952) so the
    // page's own fetch/EventSource calls stay same-origin. The devserver
    // has no CORS layer today (a `crates/hylla-fe-api` change, out of this
    // FE lane's authority) — proxying here avoids that entirely instead of
    // waiting on a backend-lane fix.
    //
    // `/node` is a regex key (`^/node$`), not the plain-string-prefix form
    // the other entries use: a plain `"/node"` prefix-matches
    // `/node_modules/...` too, silently hijacking Vite's own pre-bundled
    // dependency serving into this proxy (the devserver has no matching
    // route, so every `/node_modules/.vite/deps/*` request 404s and the
    // whole app fails to load — found by exact-path curl probing against a
    // proxy-free control config while diagnosing this exact symptom).
    proxy: {
      "/artifacts": "http://127.0.0.1:4952",
      "/graph_view": "http://127.0.0.1:4952",
      "/search": "http://127.0.0.1:4952",
      "^/node(\\?.*)?$": "http://127.0.0.1:4952",
      "/graph_stats": "http://127.0.0.1:4952",
      "/enrichment_coverage": "http://127.0.0.1:4952",
      "/ingest": "http://127.0.0.1:4952",
    },
  },
}));
