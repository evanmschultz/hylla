import { defineConfig } from "@playwright/test";
import { fixtureOutputDir } from "../../playwright-output";

export default defineConfig({
  testDir: ".",
  outputDir: fixtureOutputDir("warm-expiry"),
  testMatch: "expiry.probe.ts",
  globalSetup: "./expiry.setup.ts",
  workers: 1,
  retries: 0,
  reporter: "line",
});
