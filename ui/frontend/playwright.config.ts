import { defineConfig, devices } from '@playwright/test';

// Playwright smoke against the Astro dev server (not the wails native window).
// Auto-starts `pnpm dev` if not already running on port 4348. The wails bridge
// (window.go) is mocked per-test where needed; for now the smoke suite just
// verifies the page renders end-to-end.
export default defineConfig({
  testDir: './tests',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? 1 : undefined,
  reporter: 'list',
  use: {
    baseURL: 'http://localhost:4348',
    trace: 'on-first-retry',
  },
  projects: [
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'] },
    },
  ],
  webServer: {
    command: 'pnpm dev',
    url: 'http://localhost:4348',
    reuseExistingServer: !process.env.CI,
    timeout: 30 * 1000,
  },
});
