import { defineConfig } from "vite";

// Set by `tauri ios dev` on a physical device so the phone can reach the
// dev server; unset for the simulator and for `tauri ios build`.
const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  clearScreen: false,
  server: {
    host: host || false,
    // 1420 is the desktop shell's port; a distinct one lets both run at once.
    port: 1430,
    strictPort: true,
    hmr: host ? { protocol: "ws", host, port: 1431 } : undefined,
  },
});
