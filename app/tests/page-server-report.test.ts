// @vitest-environment node
import { describe, expect, it } from "vitest";
import { FixtureBoundExpired } from "./fixture-bound";
import {
  everyPageServerTestPassed,
  isTimeoutMessage,
  nestedRunFailure,
  type VitestJsonReport,
} from "./page-server-report";

const FILE = "/app/tests/page-server.test.ts";
const passed = { status: "passed" };

it.each<{ name: string; report: VitestJsonReport; accepted: boolean }>([
  {
    name: "every test passed",
    report: {
      success: true,
      numTotalTests: 2,
      numPassedTests: 2,
      testResults: [{ name: FILE, assertionResults: [passed, passed] }],
    },
    accepted: true,
  },
  { name: "empty report", report: {}, accepted: false },
  {
    name: "no tests",
    report: {
      success: true,
      numTotalTests: 0,
      numPassedTests: 0,
      testResults: [{ name: FILE, assertionResults: [] }],
    },
    accepted: false,
  },
  {
    name: "one failed",
    report: {
      success: false,
      numTotalTests: 2,
      numPassedTests: 1,
      testResults: [
        { name: FILE, assertionResults: [passed, { status: "failed" }] },
      ],
    },
    accepted: false,
  },
  {
    name: "one skipped by a filter",
    report: {
      success: true,
      numTotalTests: 2,
      numPassedTests: 1,
      testResults: [
        { name: FILE, assertionResults: [passed, { status: "skipped" }] },
      ],
    },
    accepted: false,
  },
  {
    name: "counts that disagree with the tests",
    report: {
      success: true,
      numTotalTests: 3,
      numPassedTests: 3,
      testResults: [{ name: FILE, assertionResults: [passed, passed] }],
    },
    accepted: false,
  },
  {
    name: "another file",
    report: {
      success: true,
      numTotalTests: 1,
      numPassedTests: 1,
      testResults: [
        {
          name: "/app/tests/page-server-watch.test.ts",
          assertionResults: [passed],
        },
      ],
    },
    accepted: false,
  },
  {
    name: "a second file beside it",
    report: {
      success: true,
      numTotalTests: 2,
      numPassedTests: 2,
      testResults: [
        { name: FILE, assertionResults: [passed] },
        {
          name: "/app/tests/nested-runner.test.ts",
          assertionResults: [passed],
        },
      ],
    },
    accepted: false,
  },
])("page-server report predicate: $name", ({ report, accepted }) => {
  expect(everyPageServerTestPassed(report)).toBe(accepted);
});

/** vitest 4.1.12's JSON report records its own test timeout by this line. */
const STACK =
  "Error: STACK_TRACE_ERROR\n    at task (file:///x/chunk-artifact.js:1784:27)";
const RUNNER =
  "Error: Test timed out in 5000ms.\nIf this is a long-running test";
const BOUND = "Error: HYLLA_FIXTURE_BOUND_EXPIRED: nested runner: a bound";
const HOOK =
  "Error: Hook timed out in 10000ms.\nIf this is a long-running hook";
const ASSERTION = "AssertionError: expected 1 to be +0 // Object.is equality";
const RED = `${String.fromCharCode(27)}[31m`;

/** A report of one run of the suite: one test that passed, then `second`. */
function oneFailed(
  second: { status: string; failureMessages?: string[] },
  file: { name?: string; message?: string } = {},
): VitestJsonReport {
  return {
    success: false,
    numTotalTests: 2,
    numPassedTests: second.status === "passed" ? 2 : 1,
    testResults: [
      {
        name: FILE,
        message: "",
        ...file,
        assertionResults: [
          { ...passed, fullName: "first", failureMessages: [] },
          { fullName: "second", ...second },
        ],
      },
    ],
  };
}

describe("a failure message read as a timeout", () => {
  it.each([
    [STACK, true],
    [RUNNER, true],
    ["Test timed out in 5ms.", true],
    [BOUND, true],
    [`${RED}${RUNNER}`, true],
    [ASSERTION, false],
    ["TypeError: Test timed out in 5ms.", false],
    ["Error: the probe said Test timed out in 5ms.", false],
    ["Error: Test timed out in ms.", false],
    ["Error: STACK_TRACE_ERROR and more", false],
    ["Error: HYLLA_FIXTURE_BOUND_EXPIRED_extra: foreign", false],
    // The gate reruns a hook's timeout and an expired wait alone, so they read
    // as timeouts here too.
    [HOOK, true],
    ["Error: Timed out in waitFor!", true],
    ["Error: Timed out in waitUntil!", true],
    ["Error: Hook timed out in ms.", false],
    ["Error: Timed out in waitFor! and more", false],
    ["TypeError: Hook timed out in 10000ms.", false],
  ])("%s", (message, timeout) => {
    expect(isTimeoutMessage(message)).toBe(timeout);
  });
});

describe("what a nested page-server run means", () => {
  it("a run where every test passed is no failure", () => {
    const report: VitestJsonReport = {
      success: true,
      numTotalTests: 1,
      numPassedTests: 1,
      testResults: [{ name: FILE, assertionResults: [passed] }],
    };
    expect(nestedRunFailure(0, report, "")).toBeNull();
  });

  it.each([
    ["the runner's own words", [RUNNER]],
    ["the line the JSON report keeps", [STACK]],
    ["an owned bound's expiry", [BOUND]],
    ["a hook's timeout", [HOOK]],
  ])("a test that only ran out of time is a timeout: %s", (_, messages) => {
    const failure = nestedRunFailure(
      1,
      oneFailed({ status: "failed", failureMessages: messages }),
      "the output",
    );
    expect(failure).toBeInstanceOf(FixtureBoundExpired);
    // The words the gate reads first: the typed marker, then the test.
    expect(failure?.message.split("\n")[0]).toMatch(
      /^HYLLA_FIXTURE_BOUND_EXPIRED: the nested page-server\.test\.ts run ended with exit 1; timed out: second: /,
    );
    expect(failure?.message).toContain("the output");
  });

  it.each<[string, number | null, VitestJsonReport]>([
    [
      "a failed assertion",
      1,
      oneFailed({ status: "failed", failureMessages: [ASSERTION] }),
    ],
    [
      "a timeout beside a failed assertion",
      1,
      oneFailed({ status: "failed", failureMessages: [RUNNER, ASSERTION] }),
    ],
    [
      "a failed test with no message",
      1,
      oneFailed({ status: "failed", failureMessages: [] }),
    ],
    [
      "a timeout beside a test that did not run",
      1,
      {
        success: false,
        numTotalTests: 3,
        numPassedTests: 1,
        testResults: [
          {
            name: FILE,
            assertionResults: [
              { status: "failed", failureMessages: [RUNNER] },
              passed,
              { status: "skipped" },
            ],
          },
        ],
      },
    ],
    [
      "a timeout beside an error outside a test",
      1,
      oneFailed(
        { status: "failed", failureMessages: [RUNNER] },
        { message: "Error: afterAll failed" },
      ),
    ],
    [
      "a timeout in another file",
      1,
      oneFailed(
        { status: "failed", failureMessages: [RUNNER] },
        { name: "/app/tests/nested-runner.test.ts" },
      ),
    ],
    [
      "a timeout the exit status does not show",
      0,
      oneFailed({ status: "failed", failureMessages: [RUNNER] }),
    ],
    [
      "a run that ended by a signal",
      null,
      oneFailed({ status: "failed", failureMessages: [RUNNER] }),
    ],
    [
      "a run that failed with every test passed",
      1,
      { ...oneFailed({ status: "passed" }), success: false },
    ],
    ["an empty report", 1, {}],
  ])("%s is a real failure", (_, status, report) => {
    const failure = nestedRunFailure(status, report, "");
    expect(failure).toBeInstanceOf(Error);
    expect(failure).not.toBeInstanceOf(FixtureBoundExpired);
    expect(isTimeoutMessage(`Error: ${failure?.message}`)).toBe(false);
  });
});
