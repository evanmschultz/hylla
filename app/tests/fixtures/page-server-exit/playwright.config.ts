import path from "node:path";
import { defineConfig } from "@playwright/test";
import { watchPageServerFailure } from "../../page-server-watch";

const failureFile = process.env.XTASK_E2E_PAGE_SERVER_FAILURE;
if (!failureFile) {
  throw new Error("page-server control requires its own failure output path");
}

// Workers load this config too and inherit the runner's environment: only the
// first load, the runner's, watches, so only the runner interrupts itself.
if (process.env.PAGE_SERVER_CONTROL_RUNNER === undefined) {
  process.env.PAGE_SERVER_CONTROL_RUNNER = "1";
  watchPageServerFailure(failureFile);
}

export default defineConfig({
  testDir: ".",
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
