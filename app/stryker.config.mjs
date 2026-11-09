// Mutation testing is a development tool, never a gate: it runs on demand and
// nightly on changed code, and every surviving mutant is a claim an agent
// verifies before anything changes. `pnpm mutate:changed` limits `mutate` to the
// files changed against main; a bare `pnpm mutate` walks every source file.

// The optional concurrency declaration lets a caller bound mutation workers
// when sharing the machine. Invalid declarations fail before a runner starts.
function concurrency() {
  const raw = process.env.STRYKER_CONCURRENCY;
  if (raw === undefined || raw === "") return 4;
  if (!/^[1-9][0-9]*$/.test(raw)) {
    throw new Error(
      `STRYKER_CONCURRENCY=${JSON.stringify(raw)} is not a whole number of 1 or more`,
    );
  }
  return Number(raw);
}

export default {
  packageManager: "pnpm",
  // pnpm's strict layout hides plugins from Stryker's default glob, so each one
  // is named.
  plugins: ["@stryker-mutator/vitest-runner"],
  testRunner: "vitest",
  vitest: {
    configFile: "vite.config.ts",
    // Each mutant runs only the specs that import its file.
    related: true,
  },
  // No type checker: a mutant that does not type-check is still run, and dies
  // or survives on the tests alone.
  checkers: [],
  // In place, not in a copied sandbox. Specs read files beside app/ by relative
  // path (`../../../mobile/src-tauri/...`), which a sandbox two folders deeper
  // breaks, and Vite denies `?url` imports through the sandbox's linked
  // node_modules. In place, Stryker keeps the originals under `tempDirName` and
  // puts them back when it ends, so the checkout must be quiet while it runs.
  inPlace: true,
  mutate: [
    "src/**/*.{ts,tsx}",
    "!src/**/*.test.{ts,tsx}",
    "!src/**/*.test-support.{ts,tsx}",
    "!src/**/*.d.ts",
  ],
  // A caller can bound workers on a shared machine; `--concurrency` takes priority.
  concurrency: concurrency(),
  incremental: true,
  incrementalFile: ".stryker/incremental.json",
  tempDirName: ".stryker/tmp",
  reporters: ["clear-text", "progress", "html", "json"],
  htmlReporter: { fileName: ".stryker/report.html" },
  jsonReporter: { fileName: ".stryker/report.json" },
  // A low score never fails the run.
  thresholds: { high: 80, low: 60, break: null },
};
