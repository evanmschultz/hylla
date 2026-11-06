import { mkdirSync } from "node:fs";
import path from "node:path";
import { defineConfig } from "@playwright/test";
import { sweepRuns } from "../../e2e-open-root";

const root = path.resolve(import.meta.dirname, "../../../test-results");
const outputDir = path.join(
  root,
  process.env.HYLLA_RETENTION_RUN ?? "run-retention-red",
);
mkdirSync(outputDir, { recursive: true });
if (process.env.HYLLA_RETENTION_SWEEP === "1") sweepRuns(root, 5);

export default defineConfig({
  testDir: ".",
  testMatch: "retention.probe.ts",
  outputDir,
  workers: 1,
  retries: 0,
  reporter: "list",
  use: {
    headless: true,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
});
