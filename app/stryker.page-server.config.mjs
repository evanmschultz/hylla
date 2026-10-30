import base from "./stryker.config.mjs";

export default {
  ...base,
  inPlace: false,
  // Plain JS needs no TypeScript rewrite; TS 7 has no legacy compiler API.
  tsconfigFile: "tests/page-server.no-tsconfig.json",
  mutate: ["tests/page-server.mjs"],
  testRunner: "command",
  coverageAnalysis: "off",
  commandRunner: {
    command: "pnpm exec vitest run --config tests/page-server.vitest.config.ts",
  },
  incremental: false,
  tempDirName: ".stryker/page-server",
  htmlReporter: { fileName: ".stryker/page-server-report.html" },
  jsonReporter: { fileName: ".stryker/page-server-report.json" },
};
