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
    // --no-sandbox is required for Chromium to launch inside the (unprivileged)
    // devcontainer and CI runners; harmless elsewhere.
    launchOptions: {
      args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'],
    },
  },
  projects: [
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'] },
    },
  ],
  // webServer auto-launches the live Wails host via `mage uiDev`. In the headless
  // Linux devcontainer that command cannot build (it links webkit2gtk-4.0, but the
  // container ships 4.1 and requires the `-tags webkit2_41` build tag used by
  // scripts/e2e-headless.sh instead). Set PW_NO_WEBSERVER=1 to skip the auto-launch
  // and reuse a host started out-of-band (e.g. via e2e-headless.sh); the default
  // path is unchanged for the macOS `mage ciUI` flow.
  webServer: process.env.PW_NO_WEBSERVER ? undefined : {
    command: 'mage uiDev',
    cwd: '../..',
    url: 'http://localhost:34917/',
    reuseExistingServer: !process.env.CI,
    timeout: 180 * 1000,
    env: {
      // Default the Wails host's storage seam to the seeded FakeStorage so
      // Playwright runs don't require Docker/DGraph. Override via shell env if
      // a future spec deliberately exercises the production DGraph path
      // (covered separately by `mage integration`). Per the drop_019 storage
      // seam (newStorage factory in ui/main.go): accepted values are empty/
      // unset/`dgraph` → DGraph, `fake` → seeded FakeStorage with
      // ArtifactRef{ArtifactID:"github.com/evanmschultz/hylla", Branch:
      // "polyglot-foundation"}.
      HYLLA_UI_STORAGE: process.env.HYLLA_UI_STORAGE || 'fake',
    },
  },
});
