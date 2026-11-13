import { defineConfig } from "vitest/config";

// A run outside the gate takes 4 workers, so it leaves the gate the rest of
// the machine; the gate passes `--maxWorkers=100%`, which outranks this
// (DL-771). HYLLA_VITEST_WORKERS sets a count or a share ("50%") for one run.
export default defineConfig({
  test: {
    maxWorkers: process.env.HYLLA_VITEST_WORKERS ?? 4,
  },
});
