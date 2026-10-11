import { copyFileSync, mkdirSync } from "node:fs";
import path from "node:path";

import type { Page, TestInfo } from "@playwright/test";

import { transitionsDone } from "./a11y-ipc";

/**
 * A screenshot a person reads: kept with the run, and copied to the evidence
 * folder when one is declared, since a passing run's output is swept.
 */
export async function picture(
  page: Page,
  info: TestInfo,
  name: string,
): Promise<void> {
  const file = info.outputPath(`${name}.png`);
  await transitionsDone(page);
  await page.screenshot({ path: file });
  const evidence = process.env.HYLLA_E2E_EVIDENCE_DIR;
  if (evidence) {
    mkdirSync(evidence, { recursive: true });
    copyFileSync(file, path.join(evidence, `${info.project.name}-${name}.png`));
  }
}
