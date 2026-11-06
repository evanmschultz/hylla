import { defineConfig } from "@playwright/test";
import { fixtureOutputDir } from "../../playwright-output";

export default defineConfig({
  testDir: ".",
  outputDir: fixtureOutputDir("warm-controls"),
  testMatch: "controls.probe.ts",
  globalSetup: "./controls.setup.ts",
  workers: 1,
  retries: 0,
  reporter: "line",
});
