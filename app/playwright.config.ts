import { defineConfig, devices } from "@playwright/test";

/**
 * Playwright e2e harness (FE0e). Targets the live vite dev server (:1420,
 * strictPort per vite.config.ts) — never a binding-less static build, so a
 * dead backend surfaces as a loud test failure rather than a silent
 * fixture-mode false-PASS (HYLLA.md §9).
 *
 * `reuseExistingServer: true` — the shared dev server is expected to already
 * be running (orch keeps :1420 up across the session); Playwright only
 * spawns its own `pnpm dev` when nothing answers on baseURL.
 */
export default defineConfig({
  testDir: "./tests/e2e",
  // Seeds the kanban corpus ONCE before all projects fork — kanban_demo mints
  // deterministic EventIds, so concurrent seeders on one settings.db collide on
  // the append-only PK (see tests/global-setup.ts). No-op unless HYLLA_SETTINGS_DB.
  globalSetup: "./tests/global-setup.ts",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: "list",
  use: {
    baseURL: "http://localhost:1420",
    trace: "on-first-retry",
  },
  webServer: {
    command: "pnpm dev",
    url: "http://localhost:1420",
    reuseExistingServer: true,
    timeout: 30_000,
  },
  projects: [
    {
      name: "mobile-375x667",
      use: { ...devices["Desktop Chrome"], viewport: { width: 375, height: 667 } },
    },
    {
      name: "tablet-768x1024",
      use: { ...devices["Desktop Chrome"], viewport: { width: 768, height: 1024 } },
    },
    {
      name: "desktop-1280x800",
      use: { ...devices["Desktop Chrome"], viewport: { width: 1280, height: 800 } },
    },
  ],
});
