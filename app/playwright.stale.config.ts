import { defineConfig, devices } from "@playwright/test";
import base, {
  CHROMIUM_VIEWPORTS,
  STALE_BOARD_CASE,
} from "./playwright.config";

// A separate backend keeps the stale-list cadence out of every other spec.
export default defineConfig({
  ...base,
  globalSetup: "./tests/stale-setup.ts",
  grep: STALE_BOARD_CASE,
  grepInvert: [],
  testMatch: /board-send\.spec\.ts$/,
  projects: CHROMIUM_VIEWPORTS.map(({ name, width, height }) => ({
    name,
    use: {
      ...devices["Desktop Chrome"],
      viewport: { width, height },
    },
  })),
});
