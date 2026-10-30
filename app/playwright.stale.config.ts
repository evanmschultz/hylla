import { defineConfig } from "@playwright/test";
import base, { STALE_BOARD_CASE, webkitProjects } from "./playwright.config";

// A separate backend keeps the stale-list cadence out of every other spec.
export default defineConfig({
  ...base,
  globalSetup: "./tests/stale-setup.ts",
  grep: STALE_BOARD_CASE,
  grepInvert: [],
  testMatch: /board-send\.spec\.ts$/,
  projects: webkitProjects(),
});
