import { writeSync } from "node:fs";
import { writeFile } from "node:fs/promises";
import { test as base, type TestInfo } from "@playwright/test";
import {
  CAPTURE_ATTACHMENT,
  CAPTURE_FILE,
  installProtocolCapture,
} from "../e2e-failure-evidence";
import { isolateRecovery } from "./recovery-session";

/**
 * The Playwright `test` every e2e spec uses: in a run that declares
 * `E2E_PROTOCOL_CAPTURE=1`, a test that ends other than it was expected
 * to leaves the browser protocol messages from just before its end as
 * `pw-protocol.log`, beside its trace. A passing test writes nothing.
 *
 * Installed once per worker, when the first spec loads it, in a worker whose
 * config armed it (`armDeclaredCapture`); a worker whose arming does not match
 * the declaration fails to load its specs. `tests/e2e/protocol-capture.spec.ts`
 * is its firing control.
 *
 * Two keepers, because Playwright gives a `beforeAll` or `afterAll` hook worker
 * fixtures only: the test fixture keeps a failure of the test, its fixtures and
 * its `beforeEach`/`afterEach`; the worker fixture keeps any failure the test
 * fixture did not see, such as a failed hook, when the failure stops the worker.
 *
 * LIMIT: a worker that dies keeps no capture, because no teardown runs. One
 * that calls `process.exit` prints a `NO PROTOCOL CAPTURE` line naming the
 * test it ended. One killed outright (a signal, out of memory, a native crash)
 * prints nothing; the runner's "worker process exited unexpectedly" is then
 * the only record, and no capture exists for that failure.
 *
 * LIMIT: an `afterAll` that fails after a failing test adds nothing. That
 * test's capture is written when the test ends, before the hook runs, and the
 * worker fixture keeps one capture per test.
 */
const capture = installProtocolCapture(process, JSON);

/** The test a capture was last kept for, so the worker fixture never keeps it twice. */
let kept: TestInfo | undefined;

function failed(info: TestInfo): boolean {
  return info.status !== info.expectedStatus;
}

async function keep(info: TestInfo): Promise<void> {
  if (capture === undefined) return;
  kept = info;
  const file = info.outputPath(CAPTURE_FILE);
  await writeFile(file, capture.text());
  await info.attach(CAPTURE_ATTACHMENT, {
    path: file,
    contentType: "text/plain",
  });
}

/** The running test, or undefined outside one, where Playwright's `info()` throws. */
function runningTest(): TestInfo | undefined {
  try {
    return base.info();
  } catch {
    return undefined;
  }
}

if (capture !== undefined) {
  process.on("exit", (code) => {
    const info = runningTest();
    if (info === undefined || info === kept) return;
    // Synchronous on the descriptor: nothing asynchronous runs after "exit".
    writeSync(
      2,
      `\n[hylla-e2e] NO PROTOCOL CAPTURE: this worker exited (code ${code}) while "${info.titlePath.join(" › ")}" ran, so no pw-protocol.log is kept for it.\n`,
    );
  });
}

export * from "@playwright/test";

export const test = base.extend<
  { protocolCapture: undefined; recoverySession: string },
  { protocolCaptureHooks: undefined }
>({
  // Every spec's `test` comes from here, so every context it opens keeps its
  // unsent words apart from every other spec's (`recovery-session.ts`).
  recoverySession: [
    async ({ context }, use) => {
      await use(await isolateRecovery(context));
    },
    { auto: true },
  ],
  protocolCapture: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; the capture needs no fixtures.
    async ({}, use, testInfo) => {
      capture?.clear();
      await use(undefined);
      if (!failed(testInfo)) {
        // A hook that fails after a passing test keeps only its own messages.
        capture?.clear();
        return;
      }
      await keep(testInfo);
    },
    { auto: true },
  ],
  protocolCaptureHooks: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; the capture needs no fixtures.
    async ({}, use) => {
      await use(undefined);
      // A failure stops the worker inside that test's run, so its info is still current.
      const info = runningTest();
      if (info !== undefined && info !== kept && failed(info)) await keep(info);
    },
    { scope: "worker", auto: true },
  ],
});
