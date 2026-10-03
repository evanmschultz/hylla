import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";

const src = fileURLToPath(new URL("./src", import.meta.url));

// Copied from app/vite.config.ts: gl-bench's `browser` entry is a UMD global
// without an ESM default, so cosmos.gl's import of it is pointed at the ESM build.
const require = createRequire(import.meta.url);
const requireFromCosmos = createRequire(require.resolve("@cosmos.gl/graph"));
const glBenchEsm = requireFromCosmos.resolve("gl-bench/dist/gl-bench.module.js");

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": src, "gl-bench": glBenchEsm } },
  server: {
    host: "127.0.0.1",
    proxy: { "/api": "http://127.0.0.1:8765" },
  },
  build: { outDir: "dist", emptyOutDir: true },
});
