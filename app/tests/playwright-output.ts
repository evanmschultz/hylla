import { randomUUID } from "node:crypto";
import { mkdirSync } from "node:fs";
import path from "node:path";
import { sweepRuns } from "./e2e-open-root";

/** Each runner clears only its own output, never the shared evidence parent. */
export function fixtureOutputDir(config: string): string {
  const root = path.resolve(import.meta.dirname, "../test-results");
  mkdirSync(root, { recursive: true });
  sweepRuns(root, 5, true);
  return path.join(
    root,
    `run-${new Date().toISOString().replace(/[:.]/g, "-")}-${config}-${randomUUID()}`,
  );
}
