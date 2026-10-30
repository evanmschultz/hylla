import { spawn } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { ARMED_LINE, ARMED_VAR, DECLARE_VAR } from "../e2e-failure-evidence";
import { CUT_AT, CUT_HEAD } from "../fixtures/protocol-capture/cut-message";
import { nestedEnv } from "../nested-runner";
import { stopOwnedProcess, withinBound } from "../owned-process";
import { expect, type TestInfo, test } from "./protocol-capture";

/**
 * FIRING CONTROL for the evidence a failed e2e test leaves behind. A green run
 * cannot tell a working capture from one that writes nothing, so a nested run
 * fails on purpose — on an assertion, on a protocol message cut at 128 KiB the
 * way the pipe flake ended a test, in a `beforeAll`, in an `afterAll`, and by
 * a worker exit — and this reads what each left. A passing probe in the same
 * run must leave nothing, and the same probes with the capture undeclared
 * must leave no capture and print no armed line.
 */

type Attachment = { name: string; path?: string };
type Result = {
  status: string;
  errors: { message?: string }[];
  attachments: Attachment[];
};
type Suite = {
  suites?: Suite[];
  specs?: { title: string; tests: { results: Result[] }[] }[];
};

/** Each probe's one result, by its title. */
function resultsByTitle(report: Suite): Map<string, Result> {
  const out = new Map<string, Result>();
  const walk = (suite: Suite) => {
    for (const spec of suite.specs ?? [])
      for (const t of spec.tests) out.set(spec.title, t.results[0]);
    for (const child of suite.suites ?? []) walk(child);
  };
  walk(report);
  return out;
}

/** Every file named `name` under `dir`. */
function filesNamed(dir: string, name: string): string[] {
  if (!existsSync(dir)) return [];
  return readdirSync(dir, { recursive: true, encoding: "utf8" })
    .filter((entry) => path.basename(entry) === name)
    .map((entry) => path.join(dir, entry));
}

function attached(
  result: Result | undefined,
  name: string,
): string | undefined {
  return result?.attachments.find((a) => a.name === name)?.path;
}

function occurrences(text: string, part: string): number {
  return text.split(part).length - 1;
}

/** The probes run nested, with the capture declared as `declared` and nothing armed yet. */
async function runProbes(info: TestInfo, declared: "0" | "1") {
  const app = path.resolve(import.meta.dirname, "../..");
  const report = info.outputPath(`probe-report-${declared}.json`);
  const output = info.outputPath(`probe-output-${declared}`);
  const lines: string[] = [];
  const cli = fileURLToPath(import.meta.resolve("@playwright/test/cli"));
  const env = nestedEnv({
    ...process.env,
    HYLLA_CAPTURE_PROBE_REPORT: report,
    HYLLA_CAPTURE_PROBE_OUTPUT: output,
    [DECLARE_VAR]: declared,
  });
  // This run's own arming must not reach the probes: they arm from their declaration alone.
  delete env[ARMED_VAR];
  delete env.DEBUG;
  const child = spawn(
    process.execPath,
    [cli, "test", "-c", "tests/fixtures/protocol-capture/capture.config.ts"],
    { cwd: app, env, detached: true, stdio: ["ignore", "pipe", "pipe"] },
  );
  child.stdout?.on("data", (bytes) => lines.push(String(bytes)));
  child.stderr?.on("data", (bytes) => lines.push(String(bytes)));
  const exited = new Promise<unknown>((resolve, reject) => {
    child.once("error", reject);
    child.once("close", resolve);
  });
  try {
    await withinBound(exited, 150_000, "protocol capture probes");
  } finally {
    await stopOwnedProcess(child, exited);
  }
  const text = lines.join("");
  expect(existsSync(report), `the probe run wrote no report:\n${text}`).toBe(
    true,
  );
  return {
    output,
    text,
    results: resultsByTitle(JSON.parse(readFileSync(report, "utf8"))),
  };
}

const EXIT_TITLE = "a worker that exits mid-test";
const NO_CAPTURE = "NO PROTOCOL CAPTURE";

// biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; this control needs no fixtures.
test("a failed test leaves its trace and protocol capture; a passing one leaves neither", async ({}, info) => {
  test.skip(info.project.name !== "webkit-1280x800", "one nested run");
  test.setTimeout(180_000);
  const { output, text, results } = await runProbes(info, "1");
  expect(occurrences(text, ARMED_LINE), text).toBe(1);

  const passing = results.get("a passing probe");
  expect(passing?.status).toBe("passed");
  expect(attached(passing, "trace")).toBeUndefined();
  expect(attached(passing, "pw-protocol")).toBeUndefined();

  const failing = results.get("a failing probe");
  expect(failing?.status).toBe("failed");
  const failingTrace = attached(failing, "trace");
  expect(failingTrace && existsSync(failingTrace)).toBe(true);
  const failingCapture = attached(failing, "pw-protocol");
  expect(failingCapture && existsSync(failingCapture)).toBe(true);
  const failingText = readFileSync(failingCapture ?? "", "utf8");
  expect(failingText).toContain("SEND ► ");
  expect(failingText).toContain("◀ RECV ");

  const cut = results.get("a cut protocol message ends the test it arrives in");
  expect(cut?.status).toBe("failed");
  expect(cut?.errors.map((e) => e.message ?? "").join("\n")).toContain(
    `Unterminated string in JSON at position ${CUT_AT}`,
  );
  const cutTrace = attached(cut, "trace");
  expect(cutTrace && existsSync(cutTrace)).toBe(true);
  const cutCapture = attached(cut, "pw-protocol");
  expect(cutCapture && existsSync(cutCapture)).toBe(true);
  const cutText = readFileSync(cutCapture ?? "", "utf8");
  expect(cutText).toContain("uncaught JSON.parse failure");
  expect(cutText).toContain(`length ${CUT_AT} characters, ${CUT_AT} bytes`);
  expect(cutText).toContain(`first 1024: ${CUT_HEAD}xxx`);
  expect(cutText).toContain("◀ RECV ");

  // A hook gets worker fixtures only; its failure is kept all the same.
  const hookCaptures: string[] = [];
  for (const [title, marker] of [
    ["a test under a failing beforeAll", "before-all-marker"],
    ["a test under a failing afterAll", "after-all-marker"],
  ]) {
    const hooked = results.get(title);
    expect(hooked?.status, title).toBe("failed");
    const hookCapture = attached(hooked, "pw-protocol");
    expect(hookCapture && existsSync(hookCapture), title).toBe(true);
    expect(readFileSync(hookCapture ?? "", "utf8"), title).toContain(marker);
    hookCaptures.push(hookCapture ?? "");
  }

  // A worker that dies keeps nothing, and says so.
  const exited = results.get(EXIT_TITLE);
  expect(exited?.status).toBe("failed");
  expect(attached(exited, "pw-protocol")).toBeUndefined();
  expect(text).toContain(`${NO_CAPTURE}: this worker exited (code 3) while "`);
  expect(text).toContain(`${EXIT_TITLE}" ran, so no pw-protocol.log is kept`);

  // The four failures' captures and nothing else: a green test writes none.
  // Each attachment is Playwright's copy, in the `attachments` folder of its test's folder.
  expect(
    filesNamed(output, "pw-protocol.log")
      .map((f) => path.dirname(f))
      .sort(),
  ).toEqual(
    [failingCapture, cutCapture, ...hookCaptures]
      .map((f) => path.dirname(path.dirname(f ?? "")))
      .sort(),
  );
});

// biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; this control needs no fixtures.
test("with the capture undeclared, a failed test keeps its trace and no capture, and nothing says armed", async ({}, info) => {
  test.skip(info.project.name !== "webkit-1280x800", "one nested run");
  test.setTimeout(180_000);
  const { output, text, results } = await runProbes(info, "0");
  expect(text).not.toContain("PROTOCOL CAPTURE ARMED");
  expect(text).not.toContain(NO_CAPTURE);

  const failing = results.get("a failing probe");
  expect(failing?.status).toBe("failed");
  const failingTrace = attached(failing, "trace");
  expect(failingTrace && existsSync(failingTrace)).toBe(true);
  expect(attached(failing, "pw-protocol")).toBeUndefined();

  const cut = results.get("a cut protocol message ends the test it arrives in");
  expect(cut?.errors.map((e) => e.message ?? "").join("\n")).toContain(
    `Unterminated string in JSON at position ${CUT_AT}`,
  );
  expect(results.get(EXIT_TITLE)?.status).toBe("failed");
  expect(filesNamed(output, "pw-protocol.log")).toEqual([]);
});
