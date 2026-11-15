import path from "node:path";
import { defineConfig } from "@playwright/test";

const failureFile = process.env.XTASK_E2E_PAGE_SERVER_FAILURE;
if (!failureFile) {
  throw new Error("page-server control requires its own failure output path");
}

export default defineConfig({
  testDir: ".",
  // Owns the watch for this run, as the real config's global setup does.
  globalSetup: "./global-setup.ts",
  testMatch: "exit.probe.ts",
  outputDir: path.join(path.dirname(failureFile), "results"),
  workers: 1,
  retries: 0,
  reporter: "json",
  webServer: {
    command: `${JSON.stringify(process.execPath)} ../../page-server.mjs ${JSON.stringify(process.execPath)} server.mjs`,
    wait: { stdout: /PAGE_SERVER_PORT=(?<page_server_port>\d+)/ },
    reuseExistingServer: false,
    stdout: "pipe",
    stderr: "pipe",
  },
});
