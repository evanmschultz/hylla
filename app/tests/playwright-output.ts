import { randomUUID } from "node:crypto";
import { mkdirSync } from "node:fs";
import path from "node:path";
import { E2E_RUNS } from "./checkout-own";
import { runRoot, setRunData } from "./e2e-data";
import { RETAINED_RUNS, sweepRuns } from "./e2e-open-root";

/** Each runner clears only its own output, never the shared evidence parent. */
export function fixtureOutputDir(config: string): string {
  // These standalone warm probes never import the main Playwright config.
  const runId =
    process.env.HYLLA_E2E_RUN_ID ??
    `run-${new Date().toISOString().replace(/[:.]/g, "-")}-${config}-${randomUUID()}`;
  const root = runRoot(runId);
  setRunData(process.env, root, path.join(root, "hylla-data"));
  process.env.HYLLA_E2E_RUN_ID = runId;
  mkdirSync(E2E_RUNS, { recursive: true });
  sweepRuns(E2E_RUNS, RETAINED_RUNS);
  return root;
}
