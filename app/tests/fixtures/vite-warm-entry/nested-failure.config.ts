import { defineConfig } from "@playwright/test";

const report = process.env.HYLLA_WARM_PROBE_REPORT;
if (!report) throw new Error("HYLLA_WARM_PROBE_REPORT is required");

/**
 * A nested run whose setup fails at once, the way `HYLLA_NESTED_PROBE` names:
 * so the outer spec reads both kinds of nested failure without load or a wait.
 */
export default defineConfig({
  testDir: ".",
  testMatch: "nested-failure.probe.ts",
  globalSetup: "./nested-failure.setup.ts",
  outputDir: process.env.HYLLA_WARM_PROBE_OUTPUT,
  workers: 1,
  retries: 0,
  reporter: [["line"], ["json", { outputFile: report }]],
});
