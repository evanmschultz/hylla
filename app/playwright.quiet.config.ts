import { defineConfig } from "@playwright/test";
import base, { QUIET_BOARD_SPECS, webkitProjects } from "./playwright.config";

/**
 * The quiet-board run: the specs that watch a board nobody is writing, in a
 * run of their own after the main one (`pnpm test:e2e`).
 *
 * The main run shares one board across every spec, and the rest of the suite
 * writes it several times a second, so a board that holds still never comes.
 * Here the same harness starts again from its own seed: its own devserver,
 * data dir and board, which only these specs write. Importing the main config
 * mints this run's own id, ports and pinned binaries, as any run does.
 *
 * The main run's WebKit projects, by name too, so a spec keyed by project
 * reads the same seed.
 */
export default defineConfig({
  ...base,
  testMatch: QUIET_BOARD_SPECS,
  projects: webkitProjects(),
});
