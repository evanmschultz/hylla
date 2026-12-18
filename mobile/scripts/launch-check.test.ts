import { spawnSync } from "node:child_process";
import { copyFileSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, it } from "vitest";
import { linkStubTool, stubKeychain } from "./keychainFixture";
import { commitAll, fixtureRepo, git, TEAM, warmFixtureRepos } from "./signedRepoFixture";

warmFixtureRepos({ tauri: true });

function fixture() {
  const root = fixtureRepo({ tauri: true });
  const { bin, dir } = stubKeychain("", "");
  linkStubTool(bin, "codesign");
  linkStubTool(bin, "xcrun");
  linkStubTool(bin, "sleep");
  const env = {
    HOME: dir,
    PATH: `${bin}:${process.env.PATH}`,
    APPLE_DEVELOPMENT_TEAM: TEAM,
    SEEN: dir,
  };
  const read = (file: string) => readFileSync(join(dir, file), "utf8");
  return { root, dir, env, read };
}

it.each([
  { args: ["--release"], flags: "--target aarch64-sim", debug: "line-tables-only" },
  { args: [], flags: "--debug --target aarch64-sim", debug: "unset" },
])("signed simulator build with $args", ({ args, flags, debug }) => {
  const { root, env, read } = fixture();
  const out = spawnSync("bash", ["mobile/scripts/ios-build-sim-signed.sh", "Hylla Test", ...args], {
    cwd: root,
    env,
    encoding: "utf8",
  });
  expect(out.status, out.stderr).toBe(0);
  expect(read("args")).toBe(`ios build ${flags}`);
  expect(read("release-debug")).toBe(debug);
});

const udid = "12345678-1234-1234-1234-123456789ABC";
const name = "hylla-launch-check";
const device = { name, udid, state: "Shutdown", deviceTypeIdentifier: "phone" };

function launchFixture(extra: Record<string, string> = {}) {
  const { root, dir, env, read } = fixture();
  for (const script of ["launch-check.sh", "sim-run.sh", "sim-runtime.sh", "ios-clear-sim-output.sh"]) {
    copyFileSync(join(import.meta.dirname, script), join(root, "mobile/scripts", script));
  }
  commitAll(root, "launch scripts");
  const runtime = {
    identifier: "ios",
    platform: "iOS",
    version: "26.4",
    isAvailable: true,
    supportedDeviceTypes: [{ identifier: "phone", productFamily: "iPhone" }],
  };
  const write = (file: string, data: unknown) => writeFileSync(join(dir, file), JSON.stringify(data));
  write("runtimes", { runtimes: [runtime] });
  write("created", { devices: { ios: [device] } });
  const run = (devices: (typeof device)[] = [], args: string[] = [], pid = process.pid) => {
    write("devices", { devices: { ios: devices } });
    writeFileSync(join(dir, "calls"), "");
    const out = spawnSync("bash", ["mobile/scripts/launch-check.sh", ...args], {
      cwd: root,
      encoding: "utf8",
      env: {
        ...env,
        FAKE_RUNTIMES: join(dir, "runtimes"),
        FAKE_DEVICES: join(dir, "devices"),
        FAKE_PRODUCT: "Hylla",
        FAKE_UDID: udid,
        FAKE_PID: String(pid),
        ...extra,
      },
    });
    const calls = read("calls");
    expect(calls).not.toMatch(/simctl (delete|erase)/);
    expect(out.stdout + out.stderr).not.toContain(TEAM);
    return { ...out, calls };
  };
  return { run, read, dir, write, head: git(root, "rev-parse", "HEAD").trim() };
}

it("creates its own simulator, checks the release PID at 20 s and shuts down", () => {
  const { run, read, head } = launchFixture();
  const out = run();
  expect(out.status, out.stderr).toBe(0);
  expect(out.stdout).toContain(head);
  expect(out.stdout).toContain("release");
  expect(out.stdout).toContain(`${name} ${udid}`);
  expect(out.stdout).toContain(`io.hylla.mobile: ${process.pid}`);
  expect(out.stdout).toContain("alive after 20 s");
  expect(read("wait")).toBe("20");
  expect(read("args")).toBe("ios build --target aarch64-sim");
  expect(out.calls).toContain(`simctl create ${name} phone ios`);
  expect(out.calls).toContain(`simctl boot ${udid}`);
  expect(out.calls).toContain(`simctl install ${udid} src-tauri/gen/apple/build/arm64-sim/Hylla.app`);
  expect(out.calls).toContain(`simctl launch ${udid} io.hylla.mobile`);
  expect(out.calls.match(/^simctl shutdown.*$/gm)).toEqual([`simctl shutdown ${udid}`]);
});

it("fails on a dead PID, prints the last app log and shuts down", () => {
  const { run, read } = launchFixture();
  const out = run([], [], 2147483647);
  expect(out.status).toBe(1);
  expect(read("wait")).toBe("20");
  expect(out.stderr).toContain("not alive 20 s");
  expect(out.calls.match(/^simctl shutdown.*$/gm)).toEqual([`simctl shutdown ${udid}`]);
  expect(out.stderr).toContain("last app message");
});

it("reuses its own stopped simulator for an explicit debug fallback", () => {
  const { run, read } = launchFixture();
  expect(run().status).toBe(0);
  const out = run([device], ["--debug"]);
  expect(out.status, out.stderr).toBe(0);
  expect(out.stdout).toContain("debug");
  expect(out.calls).not.toContain("simctl create");
  expect(out.calls.match(/^simctl shutdown.*$/gm)).toEqual([`simctl shutdown ${udid}`]);
  expect(read("args")).toBe("ios build --debug --target aarch64-sim");
});

it.each([
  { reason: "iPhone 17 Pro", devices: [{ ...device, name: "iPhone 17 Pro" }] },
  { reason: "iPhone 17e", devices: [{ ...device, name: "iPhone 17e" }] },
  { reason: "booted", devices: [{ ...device, state: "Booted" }] },
  { reason: "duplicate", devices: [device, { ...device, udid: "other" }] },
  { reason: "missing udid", devices: [] },
  { reason: "no receipt", devices: [device] },
])("refuses $reason before boot", ({ reason, devices }) => {
  const { run } = launchFixture();
  if (reason !== "no receipt") expect(run().status).toBe(0);
  const out = run(devices);
  expect(out.status).toBe(1);
  expect(out.stderr).toContain("refused");
  expect(out.calls).not.toMatch(/simctl (?!list)/);
});

it("warns when Xcode needs a simulator runtime newer than the installed ones", () => {
  const { run } = launchFixture({ FAKE_SDK: "27.3" });
  const out = run();
  expect(out.stderr).toContain("27.3");
  expect(out.stderr).toContain("26.4");
});

it("shows build errors without the signing team and never boots on build failure", () => {
  const message = "Xcode Simulator SDK 27.3 is not installed, please open Xcode";
  const { run } = launchFixture({ FAKE_BUILD_ERROR: message });
  const out = run();
  expect(out.status).toBe(1);
  expect(out.stderr).toContain(message);
  expect(out.calls).not.toContain("simctl boot");
});

it("refuses a malformed receipt without touching any device", () => {
  const { run, dir } = launchFixture();
  writeFileSync(join(dir, ".hylla-launch-check-udid"), "booted\n");
  const out = run([device]);
  expect(out.status).toBe(1);
  expect(out.stderr).toContain("invalid simulator UDID");
  expect(out.calls).not.toMatch(/simctl (?!list)/);
});

it("names the created simulator for manual removal if verification fails", () => {
  const { run, write } = launchFixture();
  write("created", { devices: { ios: [{ ...device, state: "Booted" }] } });
  const out = run();
  expect(out.status).toBe(1);
  expect(out.stderr).toContain(`${name} ${udid}`);
  expect(out.stderr).toContain("remove");
  expect(out.calls).not.toMatch(/simctl (boot|shutdown)/);
});

it("attempts shutdown even if boot fails", () => {
  const { run } = launchFixture({ FAKE_BOOT_EXIT: "9" });
  const out = run();
  expect(out.status).not.toBe(0);
  expect(out.calls.match(/^simctl shutdown.*$/gm)).toEqual([`simctl shutdown ${udid}`]);
});

it("fails visibly if shutdown fails after a successful launch", () => {
  const { run } = launchFixture({ FAKE_SHUTDOWN_EXIT: "9" });
  const out = run();
  expect(out.stdout).toContain("alive after 20 s");
  expect(out.status).not.toBe(0);
  expect(out.stderr).toContain(`failed to shut down ${udid}`);
});

it("refuses a fractional wait before installation", () => {
  const { root, env } = fixture();
  const out = spawnSync("bash", [join(import.meta.dirname, "sim-run.sh"), root, "io.hylla.mobile", udid], {
    env: { ...env, ALIVE_SECS: "0.1" },
    encoding: "utf8",
  });
  expect(out.status).toBe(2);
  expect(out.stderr).toContain("ALIVE_SECS");
});
