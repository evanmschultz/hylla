import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: ".",
  testMatch: "expiry.probe.ts",
  globalSetup: "./expiry.setup.ts",
  workers: 1,
  retries: 0,
  reporter: "line",
});
