import { defineConfig, devices } from '@playwright/test';

// Playwright targets the Hylla Wails dev AssetServer at http://localhost:34917,
// NOT the bare Astro standalone dev port. The AssetServer is the only surface
// where `window.go.main.App.*` IPC bindings are injected against the live Go
// backend; the bare Astro port renders binding-less pages that produce
// false-PASS empty-state coverage. See
// `docs/wails-e2e-playwright-best-practices-2026-05-22.md` for the full
// Wails-first methodology (research dated 2026-05-22). `mage uiDev` (which
// invokes `wails dev -devserver localhost:34917` from the repo root) MUST be
// running before the e2e suite executes.
//
// Port 34917 is Hylla-specific — Wails' factory default 34115 collides with
// any other locally-running Wails app (notably the dev's Tillsyn desktop app
// which keeps the default). Hylla pins 34917 in `magefile.go UiDev` so the
// two coexist indefinitely.
export default defineConfig({
  testDir: './tests',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? 1 : undefined,
  reporter: 'list',
  use: {
    baseURL: 'http://localhost:34917',
    trace: 'on-first-retry',
  },
  projects: [
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'] },
    },
  ],
  webServer: {
    command: 'mage uiDev',
    cwd: '../..',
    url: 'http://localhost:34917/',
    reuseExistingServer: !process.env.CI,
    timeout: 180 * 1000,
  },
});
