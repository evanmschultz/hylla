import { defineConfig } from "@playwright/test";

const origin = process.env.HYLLA_WARM_PROBE_ORIGIN;
if (!origin) throw new Error("HYLLA_WARM_PROBE_ORIGIN is required");
const outputDir = process.env.HYLLA_WARM_PROBE_OUTPUT;
if (!outputDir) throw new Error("HYLLA_WARM_PROBE_OUTPUT is required");

export default defineConfig({
  testDir: ".",
  testMatch: "worker.probe.ts",
  globalSetup: "../../global-setup.ts",
  outputDir,
  workers: 1,
  retries: 0,
  reporter: "line",
  use: {
    baseURL: origin,
    headless: true,
    viewport: { width: 1280, height: 800 },
  },
});
