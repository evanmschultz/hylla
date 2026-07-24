import { defineConfig, devices } from "@playwright/test";

const isFe3bCanonicalRun = process.env.HYLLA_FE3B_CANONICAL_RUN === "1";

/**
 * Playwright e2e harness (FE0e). Targets the live vite dev server (:1420,
 * strictPort per vite.config.ts) — never a binding-less static build, so a
 * dead backend surfaces as a loud test failure rather than a silent
 * fixture-mode false-PASS (HYLLA.md §9).
 *
 * Existing-server reuse defaults on for the shared suite. Dedicated source
 * measurements set `HYLLA_E2E_REUSE_SERVER=0` to force a fresh Vite process.
 */
export default defineConfig({
  testDir: "./tests/e2e",
  ...(isFe3bCanonicalRun
    ? { outputDir: "../.hylla/fe3b-evidence" }
    : {}),
  // Seeds the kanban corpus ONCE before all projects fork — kanban_demo mints
  // deterministic EventIds, so concurrent seeders on one settings.db collide on
  // the append-only PK (see tests/global-setup.ts). No-op unless HYLLA_SETTINGS_DB.
  globalSetup: "./tests/global-setup.ts",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  repeatEach: isFe3bCanonicalRun ? 3 : 1,
  reporter: "list",
  use: {
    baseURL: "http://localhost:1420",
    trace: "on-first-retry",
  },
  webServer: {
    command: "pnpm dev",
    url: "http://localhost:1420",
    reuseExistingServer: process.env.HYLLA_E2E_REUSE_SERVER !== "0",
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
