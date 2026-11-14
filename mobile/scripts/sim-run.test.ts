import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { linkStubTool } from "./keychainFixture";

const scripts = dirname(fileURLToPath(import.meta.url));
const simRun = join(scripts, "sim-run.sh");

// The newest available iOS runtime the recorded listing holds: what sim-run
// checks against when SIM_RUNTIME is not set.
const DECLARED = "com.apple.CoreSimulator.SimRuntime.iOS-27-1";
const UNTESTED = "com.apple.CoreSimulator.SimRuntime.iOS-27-0";
const UDID = "11111111-2222-3333-4444-555555555555";

const devtype = (name: string, family = "iPhone") => ({
  name,
  productFamily: family,
  identifier: `com.apple.CoreSimulator.SimDeviceType.${name.replaceAll(" ", "-")}`,
});

// `xcrun simctl list runtimes --json` as Xcode 27 printed it on this host,
// trimmed: iOS 27.1 supports one device type, and an older runtime that is no
// longer available is listed but never chosen.
const RUNTIMES = JSON.stringify({
  runtimes: [
    {
      identifier: UNTESTED,
      name: "iOS 27.0",
      version: "27.0",
      platform: "iOS",
      isAvailable: true,
      supportedDeviceTypes: [devtype("iPad Air", "iPad"), devtype("iPhone 18 Pro"), devtype("iPhone 17")],
    },
    {
      identifier: DECLARED,
      name: "iOS 27.1",
      version: "27.1",
      platform: "iOS",
      isAvailable: true,
      supportedDeviceTypes: [devtype("iPhone Duo")],
    },
    {
      identifier: "com.apple.CoreSimulator.SimRuntime.iOS-28-0",
      name: "iOS 28.0",
      version: "28.0",
      platform: "iOS",
      isAvailable: false,
      availabilityError: "runtime bundle missing",
      supportedDeviceTypes: [devtype("iPhone 19")],
    },
  ],
});

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true });
});

/** A `xcrun` that serves canned `simctl list` JSON and reports install by name. */
function fakeXcrun(listOutput: string, runtimes: string): { dir: string; app: string } {
  const root = mkdtempSync(join(tmpdir(), "sim-run-"));
  roots.push(root);
  const bin = join(root, "bin");
  writeFileSync(join(root, "devices.json"), listOutput);
  writeFileSync(join(root, "runtimes.json"), runtimes);
  linkStubTool(bin, "xcrun");
  const app = join(root, "Hylla Test.app");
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

function run(
  listOutput: string,
  args: string[],
  env: Record<string, string> = {},
  runtimes = RUNTIMES,
) {
  const { dir, app } = fakeXcrun(listOutput, runtimes);
  const base = { ...process.env };
  delete base.SIM_RUNTIME;
  delete base.SIM_DEVICE_TYPE;
  return spawnSync("bash", [simRun, app, "io.hylla.mobile.test", ...args], {
    encoding: "utf8",
    env: {
      ...base,
      ...env,
      FAKE_DEVICES: join(dirname(dir), "devices.json"),
      FAKE_RUNTIMES: join(dirname(dir), "runtimes.json"),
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
        `Make one: xcrun simctl create sim-hylla com.apple.CoreSimulator.SimDeviceType.iPhone-Duo ${DECLARED}`,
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

describe("sim-run.sh takes its runtime and device type from simctl's runtime list", () => {
  const booted = (runtime: string) => devicesJson({ [runtime]: [{ udid: UDID, state: "Booted" }] });

  it("names the declared runtime's own device type in the command that fixes it", () => {
    const out = run(booted(DECLARED), [], { SIM_RUNTIME: UNTESTED, SIM_DEVICE_TYPE: "iPhone 17" });
    expect(out.stderr).toContain(
      `Make one: xcrun simctl create sim-hylla com.apple.CoreSimulator.SimDeviceType.iPhone-17 ${UNTESTED}`,
    );
    expect(out.stderr).not.toContain("install reached");
  });

  it("refuses a SIM_RUNTIME that is not installed, naming the installed ones", () => {
    const out = run(booted(DECLARED), [], { SIM_RUNTIME: "com.apple.CoreSimulator.SimRuntime.iOS-26-4" });
    expect(out.status).toBe(3);
    expect(out.stderr).toMatch(REFUSED);
    expect(out.stderr).toContain("is not installed");
    expect(out.stderr).toContain(DECLARED);
    expect(out.stderr).not.toContain("install reached");
  });

  it("refuses a SIM_DEVICE_TYPE the runtime does not support, naming the ones it does", () => {
    const out = run(booted(DECLARED), [], { SIM_DEVICE_TYPE: "iPhone 17" });
    expect(out.status).toBe(3);
    expect(out.stderr).toContain("it supports: iPhone Duo");
    expect(out.stderr).not.toContain("install reached");
  });

  it("selects runtime versions numerically, not lexically", () => {
    const runtimes = JSON.parse(RUNTIMES);
    runtimes.runtimes[0].version = "27.10";
    const out = run(booted(UNTESTED), [], {}, JSON.stringify(runtimes));
    expect(out.stderr).toContain("install reached");
    expect(out.stderr).not.toMatch(REFUSED);
  });

  it("refuses an explicitly selected unavailable runtime before install", () => {
    const unavailable = "com.apple.CoreSimulator.SimRuntime.iOS-28-0";
    const out = run(booted(unavailable), [], { SIM_RUNTIME: unavailable });
    expect(out.status).toBe(3);
    expect(out.stderr).toContain("runtime bundle missing");
    expect(out.stderr).not.toContain("install reached");
  });

  it("refuses when no iOS runtime is available, rather than falling back to a fixed one", () => {
    const out = run(booted(DECLARED), [], {}, JSON.stringify({ runtimes: [] }));
    expect(out.status).toBe(3);
    expect(out.stderr).toContain("no available iOS runtime");
    expect(out.stderr).not.toContain("install reached");
  });
});
