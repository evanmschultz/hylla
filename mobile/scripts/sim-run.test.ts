import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";

const scripts = dirname(fileURLToPath(import.meta.url));
const simRun = join(scripts, "sim-run.sh");

const DECLARED = "com.apple.CoreSimulator.SimRuntime.iOS-26-4";
const UNTESTED = "com.apple.CoreSimulator.SimRuntime.iOS-27-0";
const UDID = "11111111-2222-3333-4444-555555555555";

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true });
});

/** A `xcrun` that serves canned `simctl list` JSON and reports install by name. */
function fakeXcrun(listOutput: string): { dir: string; app: string } {
  const root = mkdtempSync(join(tmpdir(), "sim-run-"));
  roots.push(root);
  const bin = join(root, "bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(root, "devices.json"), listOutput);
  const xcrun = join(bin, "xcrun");
  writeFileSync(
    xcrun,
    [
      "#!/usr/bin/env bash",
      'if [[ "$1" == simctl && "$2" == list ]]; then cat "$FAKE_DEVICES"; exit 0; fi',
      'if [[ "$1" == simctl && "$2" == install ]]; then echo "fake-xcrun: install reached" >&2; exit 9; fi',
      "exit 0",
      "",
    ].join("\n"),
  );
  chmodSync(xcrun, 0o755);
  const app = join(root, "Hylla Dev.app");
  mkdirSync(app, { recursive: true });
  return { dir: bin, app };
}

const devicesJson = (byRuntime: Record<string, { udid: string; state: string }[]>) =>
  JSON.stringify({
    devices: Object.fromEntries(
      Object.entries(byRuntime).map(([runtime, devs]) => [
        runtime,
        devs.map((d, i) => ({ ...d, name: `iPhone 17 #${i}`, isAvailable: true })),
      ]),
    ),
  });

function run(listOutput: string, args: string[], env: Record<string, string> = {}) {
  const { dir, app } = fakeXcrun(listOutput);
  return spawnSync("bash", [simRun, app, "io.hylla.mobile.dev", ...args], {
    encoding: "utf8",
    env: {
      ...process.env,
      ...env,
      FAKE_DEVICES: join(dirname(dir), "devices.json"),
      PATH: `${dir}:${process.env.PATH}`,
    },
  });
}

const REFUSED = /refused/i;

describe("sim-run.sh runtime pin", () => {
  it("refuses a booted device on a runtime other than the declared one", () => {
    const out = run(devicesJson({ [UNTESTED]: [{ udid: UDID, state: "Booted" }] }), []);
    expect(out.stderr).toMatch(REFUSED);
    expect(out.stderr).toContain(UNTESTED);
    expect(out.stderr).toContain(DECLARED);
    expect(out.stderr).not.toContain("install reached");
    expect(out.status).not.toBe(0);
  });

  it("says what it refused, what it wanted, and the one command that fixes it", () => {
    const out = run(devicesJson({ [UNTESTED]: [{ udid: UDID, state: "Booted" }] }), []);
    expect(out.stderr).toBe(
      [
        "sim-run: refused.",
        `Simulator "booted" runs ${UNTESTED}.`,
        `Wanted: ${DECLARED}`,
        `Make one: xcrun simctl create sim-hylla 'iPhone 17' ${DECLARED}`,
        "Then pass its udid as the third argument.",
        "",
      ].join("\n"),
    );
  });

  it("refuses a udid handed in explicitly when its runtime is not the declared one", () => {
    const out = run(devicesJson({ [UNTESTED]: [{ udid: UDID, state: "Shutdown" }] }), [UDID]);
    expect(out.stderr).toMatch(REFUSED);
    expect(out.stderr).toContain(UNTESTED);
    expect(out.stderr).not.toContain("install reached");
  });

  it("accepts a device on the declared runtime and goes on to install", () => {
    const out = run(devicesJson({ [DECLARED]: [{ udid: UDID, state: "Booted" }] }), []);
    expect(out.stderr).toContain("install reached");
    expect(out.stderr).not.toMatch(REFUSED);
  });

  it("accepts a device on a runtime declared through SIM_RUNTIME", () => {
    const out = run(devicesJson({ [UNTESTED]: [{ udid: UDID, state: "Booted" }] }), [], {
      SIM_RUNTIME: UNTESTED,
    });
    expect(out.stderr).toContain("install reached");
    expect(out.stderr).not.toMatch(REFUSED);
  });

  it("refuses when no simulator matches the device it was handed", () => {
    const out = run(devicesJson({ [DECLARED]: [{ udid: UDID, state: "Shutdown" }] }), [
      "99999999-2222-3333-4444-555555555555",
    ]);
    expect(out.stderr).toMatch(REFUSED);
    expect(out.stderr).not.toContain("install reached");
  });

  it("refuses when several devices are booted, rather than picking one", () => {
    const out = run(
      devicesJson({
        [DECLARED]: [{ udid: UDID, state: "Booted" }],
        [UNTESTED]: [{ udid: "22222222-2222-3333-4444-555555555555", state: "Booted" }],
      }),
      [],
    );
    expect(out.stderr).toMatch(REFUSED);
    expect(out.stderr).not.toContain("install reached");
  });

  it("refuses when the device list cannot be read at all", () => {
    const out = run("not json", []);
    expect(out.stderr).toMatch(REFUSED);
    expect(out.stderr).not.toContain("install reached");
  });
});
