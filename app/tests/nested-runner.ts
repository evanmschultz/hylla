import { readFileSync } from "node:fs";
import { FIXTURE_BOUND_PROTOCOL, FixtureBoundExpired } from "./fixture-bound";

/** Exit of a nested Playwright run. */
export type NestedExit = { code: number | null; signal: NodeJS.Signals | null };

/**
 * Nested runs must neither write the outer report nor touch the outer page
 * server's failure file, which the outer runner watches to stop itself.
 * Playwright's JSON environment overrides the nested config's outputFile.
 */
const OUTER_RUN_ENV = [
  "PLAYWRIGHT_JSON_OUTPUT_FILE",
  "PLAYWRIGHT_JSON_OUTPUT_DIR",
  "PLAYWRIGHT_JSON_OUTPUT_NAME",
  "XTASK_E2E_PAGE_SERVER_FAILURE",
] as const;

/** Outer report destinations and the outer failure file must not cross into a nested run. */
export function nestedEnv(env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const nested = { ...env };
  for (const key of OUTER_RUN_ENV) delete nested[key];
  return nested;
}

const ANSI = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, "g");

/** The words of an error's first line, as `gate_flakes` reads them. */
function firstWords(message: string): string {
  const first = message.replace(ANSI, "").split("\n")[0].trim();
  return first.startsWith("Error: ") ? first.slice("Error: ".length) : first;
}

type ReportError = { message?: unknown };
type ReportNode = {
  suites?: ReportNode[];
  specs?: { tests?: { results?: { errors?: ReportError[] }[] }[] }[];
};

/** Every error the run reported: its setup's, and each test attempt's. */
function reportedErrors(
  report: { errors?: ReportError[] } & ReportNode,
): string[] {
  const out: string[] = [];
  const add = (errors: ReportError[] | undefined) => {
    for (const e of errors ?? []) out.push(String(e.message ?? ""));
  };
  add(report.errors);
  const walk = (node: ReportNode) => {
    for (const spec of node.specs ?? [])
      for (const t of spec.tests ?? [])
        for (const result of t.results ?? []) add(result.errors);
    for (const suite of node.suites ?? []) walk(suite);
  };
  walk(report);
  return out;
}

/**
 * What a nested Playwright run that did not pass means, read from its own JSON
 * report and never from its text: an owned bound's expiry when every error it
 * reported is one, raised as that expiry so the gate re-runs it as the load
 * flake it is, and a real failure otherwise. null when it passed.
 */
export function nestedRunFailure(
  exit: NestedExit,
  reportPath: string,
  output: string,
): Error | null {
  if (exit.code === 0 && exit.signal === null) return null;
  const ended = `nested runner ended ${JSON.stringify(exit)}`;
  let errors: string[];
  try {
    errors = reportedErrors(JSON.parse(readFileSync(reportPath, "utf8")));
  } catch (e) {
    return new Error(
      `${ended}, and its report ${reportPath} is unreadable (${e}):\n${output}`,
    );
  }
  const marker = `${FIXTURE_BOUND_PROTOCOL.timeout}: `;
  if (
    errors.length > 0 &&
    errors.every((e) => firstWords(e).startsWith(marker))
  )
    return new FixtureBoundExpired(
      `nested runner: ${errors.map(firstWords).join("; ")}`,
    );
  return new Error(`${ended}:\n${output}`);
}
