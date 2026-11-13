import { defineConfig } from "vitest/config";

// A run outside the gate takes 4 workers, so it leaves the gate the rest of
// the machine (DL-771). XTASK_VITEST_WORKERS is the one knob, as in app/: a
// count or a share ("100%" in the gate).
export default defineConfig({
  test: {
    maxWorkers: process.env.XTASK_VITEST_WORKERS ?? 4,
  },
});
