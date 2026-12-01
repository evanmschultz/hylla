import { FIXTURE_BOUND_PROTOCOL, FixtureBoundExpired } from "./fixture-bound";

/** The parts of vitest's JSON report the page-server leak check reads. */
export type VitestJsonReport = {
  success?: boolean;
  numTotalTests?: number;
  numPassedTests?: number;
  testResults?: {
    name?: string;
    /** An error of the file itself, outside any test; empty when none. */
    message?: string;
    assertionResults?: {
      status?: string;
      fullName?: string;
      failureMessages?: string[];
    }[];
  }[];
};

/** The one suite the leak check runs, by the end of its path. */
const SUITE = "/tests/page-server.test.ts";

/** vitest's exit code when tests failed. */
const VITEST_TESTS_FAILED = 1;

/**
 * Every test of page-server.test.ts ran and passed, read from the run's JSON
 * report rather than from a fixed count: a filtered, skipped or empty run
 * proves nothing.
 */
export function everyPageServerTestPassed(report: VitestJsonReport): boolean {
  const files = report.testResults ?? [];
  if (files.length !== 1) return false;
  const [only] = files;
  if (!only.name?.endsWith(SUITE)) return false;
  const statuses = (only.assertionResults ?? []).map((test) => test.status);
  return (
    report.success === true &&
    statuses.length > 0 &&
    report.numTotalTests === statuses.length &&
    report.numPassedTests === statuses.length &&
    statuses.every((status) => status === "passed")
  );
}

const ANSI = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, "g");

function firstLine(message: string): string {
  return message.replace(ANSI, "").split("\n")[0].trim();
}

/**
 * Whether one failure message is a timeout, by the same words the gate reads
 * as one in a vitest report (`vitest_signal` in xtask/src/gate_flakes.rs), so
 * what the gate would rerun alone reads here as a timeout too: the runner's
 * own `Test timed out in <n>ms.` or `Hook timed out in <n>ms.`, the
 * `Error: STACK_TRACE_ERROR` line vitest's JSON report records in their place,
 * an expired `waitFor` or `waitUntil`, or an owned bound's typed expiry.
 */
export function isTimeoutMessage(message: string): boolean {
  const first = firstLine(message);
  if (first === "Error: STACK_TRACE_ERROR") return true;
  const words = first.startsWith("Error: ")
    ? first.slice("Error: ".length)
    : first;
  return (
    /^(?:Test|Hook) timed out in \d+ms\./.test(words) ||
    words === "Timed out in waitFor!" ||
    words === "Timed out in waitUntil!" ||
    words.startsWith(`${FIXTURE_BOUND_PROTOCOL.timeout}: `)
  );
}

/**
 * What a nested run of page-server.test.ts that ended with `status` and wrote
 * `report` means. null when every test ran and passed. An owned bound's
 * expiry when the only thing wrong is tests that ran out of time, so the gate
 * reads the outer test as the timeout it is and reruns it alone. A real
 * failure for anything else: a failed assertion, a test that did not run, an
 * error outside a test, or a report that disagrees with the exit status.
 */
export function nestedRunFailure(
  status: number | null,
  report: VitestJsonReport,
  output: string,
): Error | null {
  if (status === 0 && everyPageServerTestPassed(report)) return null;
  const files = report.testResults ?? [];
  const tests = files.flatMap((file) => file.assertionResults ?? []);
  const failed = tests.filter((test) => test.status === "failed");
  const named = failed
    .map(
      (test) =>
        `${test.fullName ?? "(unnamed)"}: ${firstLine(test.failureMessages?.[0] ?? "")}`,
    )
    .join("; ");
  const onlyTimeouts =
    status === VITEST_TESTS_FAILED &&
    report.success === false &&
    files.length === 1 &&
    (files[0].name?.endsWith(SUITE) ?? false) &&
    !files[0].message &&
    failed.length > 0 &&
    tests.every(
      (test) => test.status === "passed" || test.status === "failed",
    ) &&
    report.numTotalTests === tests.length &&
    report.numPassedTests === tests.length - failed.length &&
    failed.every(
      (test) =>
        (test.failureMessages ?? []).length > 0 &&
        (test.failureMessages ?? []).every(isTimeoutMessage),
    );
  const said = `the nested page-server.test.ts run ended with exit ${status}`;
  return onlyTimeouts
    ? new FixtureBoundExpired(`${said}; timed out: ${named}\n${output}`)
    : new Error(`${said}; failed: ${named || "no failed test"}\n${output}`);
}
