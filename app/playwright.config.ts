import { defineConfig, devices } from "@playwright/test";

/**
 * Playwright config for the Hylla FE.
 *
 * `webServer` only starts the Vite dev server (port 1420, fixed per
 * `vite.config.ts`). The REAL backend — the `hylla-fe-api` axum devserver
 * on `127.0.0.1:4952` — is NOT started here: it must be started separately
 * (`cargo run -p hylla-fe-api --bin devserver -- --seed-fixture` from the
 * workspace root) before `pnpm exec playwright test` runs, and killed by
 * its exact PID afterward. This keeps Playwright pointed at a real,
 * seeded, IPC-equivalent backend rather than the binding-less-server
 * false-PASS trap `CLAUDE.md` calls out.
 */
export default defineConfig({
  testDir: "./tests",
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  retries: 0,
  workers: 1,
  reporter: "list",
  use: {
    baseURL: "http://localhost:1420",
    trace: "retain-on-failure",
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
  ],
  webServer: {
    command: "pnpm exec vite --port 1420 --strictPort",
    url: "http://localhost:1420",
    reuseExistingServer: !process.env.CI,
    timeout: 30_000,
  },
});
