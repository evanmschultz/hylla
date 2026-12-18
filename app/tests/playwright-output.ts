import { randomUUID } from "node:crypto";
import { mkdirSync } from "node:fs";
import path from "node:path";
import { E2E_RUNS } from "./checkout-own";
import { runRoot, setRunData } from "./e2e-data";
import { RETAINED_RUNS, sweepRuns } from "./e2e-open-root";

/** Each runner clears only its own output, never the shared evidence parent. */
export function fixtureOutputDir(
  config: "warm-controls" | "warm-expiry",
): string {
  // These standalone warm probes never import the main Playwright config.
  const inherited = process.env.HYLLA_E2E_RUN_ID;
  const runId =
    inherited ??
    `run-${new Date().toISOString().replace(/[:.]/g, "-")}-${config}-${randomUUID()}`;
  const root = runRoot(runId);
  // Playwright empties outputDir. An exported ID can name the main suite's
  // run, so neither probe may clear that root or share its databases.
  const output = path.join(root, config);
  setRunData(process.env, root, output);
  process.env.HYLLA_E2E_RUN_ID = runId;
  if (inherited === undefined) {
    mkdirSync(E2E_RUNS, { recursive: true });
    sweepRuns(E2E_RUNS, RETAINED_RUNS);
  }
  return output;
}
