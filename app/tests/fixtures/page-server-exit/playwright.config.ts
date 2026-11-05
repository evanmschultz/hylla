import path from "node:path";
import { defineConfig } from "@playwright/test";

const runnerPid = process.pid;
if (!process.env.XTASK_E2E_PAGE_SERVER_FAILURE) {
  throw new Error("page-server control requires its own failure output path");
}

export default defineConfig({
  testDir: ".",
  testMatch: "exit.probe.ts",
  outputDir: path.join(
    path.dirname(process.env.XTASK_E2E_PAGE_SERVER_FAILURE),
    "results",
  ),
  workers: 1,
  retries: 0,
  reporter: "json",
  webServer: {
    command: `${JSON.stringify(process.execPath)} ../../page-server.mjs ${JSON.stringify(process.execPath)} server.mjs`,
    wait: { stdout: /PAGE_SERVER_PORT=(?<page_server_port>\d+)/ },
    reuseExistingServer: false,
    stdout: "pipe",
    stderr: "pipe",
    env: { XTASK_E2E_RUNNER_PID: String(runnerPid) },
  },
});
