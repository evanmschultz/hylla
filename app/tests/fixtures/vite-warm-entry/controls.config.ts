import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: ".",
  testMatch: "controls.probe.ts",
  globalSetup: "./controls.setup.ts",
  workers: 1,
  retries: 0,
  reporter: "line",
});
