import { defineConfig } from "@playwright/test";

/**
 * Live phone-client tier: drives `mobile.html` in WebKit iPhone emulation
 * against a RUNNING desktop remote server. Starts no server of its own — the
 * desktop app owns the PTY this proves against, so the spec skips by name when
 * that server or the Vite entry is absent rather than faking either.
 */
export default defineConfig({
  testDir: "./tests/e2e",
  testMatch: "mobile-remote.spec.ts",
  outputDir: "test-results/mobile-remote",
  fullyParallel: false,
  workers: 1,
  reporter: "list",
  timeout: 120_000,
  projects: [{ name: "mobile-remote" }],
});
