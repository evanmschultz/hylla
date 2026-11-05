import path from "node:path";
import { defineConfig, devices } from "@playwright/test";
import base from "../../playwright.config";

// Relative config paths must keep the base config's app-root meaning.
const appRoot = path.resolve(import.meta.dirname, "../..");

export default defineConfig({
  ...base,
  testDir: path.join(appRoot, "tests/e2e"),
  globalSetup: path.join(appRoot, "tests/global-setup.ts"),
  outputDir:
    base.outputDir === undefined
      ? path.join(appRoot, "test-results")
      : path.resolve(appRoot, base.outputDir),
  webServer: (Array.isArray(base.webServer)
    ? base.webServer
    : base.webServer === undefined
      ? []
      : [base.webServer]
  ).map((server) => ({
    ...server,
    cwd: path.resolve(appRoot, server.cwd ?? "."),
  })),
  projects: [
    {
      name: "webkit-1280x800",
      testMatch: /board-compose-oracle-pair\.spec\.ts$/,
      use: {
        ...devices["Desktop Safari"],
        viewport: { width: 1280, height: 800 },
      },
    },
  ],
});
