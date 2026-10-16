import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const harness = join(here, "self-pair.sh");
const declareSuite = join(here, "../../../.claude/tools/lanes_declare_test.py");
const pairSuite = join(here, "../../../.claude/tools/lanes_pair_test.py");
const reapTool = join(here, "../../../.claude/tools/reap.py");

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0))
    rmSync(root, { recursive: true, force: true });
});

/** The scratch-root declaration, never the developer's real one. */
function scratchEnv(root: string): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...process.env, CASCADE_SCRATCH_ROOT: root };
  delete env.CASCADE_SCRATCH_REQUIRE_MOUNT;
  return env;
}

/**
 * The harness only reaches a device after the two builds, so the phone-build
 * step is observable with the tools it shells out to stubbed: `pnpm` succeeds
 * for the desktop bundle and fails for the signed phone build, `cargo` leaves
 * the binary the next line demands and records the config it was built with.
 */
function stubbedRoot(): { root: string; bin: string } {
  const root = mkdtempSync(join(tmpdir(), "self-pair-"));
  roots.push(root);
  // The desktop's slot is taken in a test dir under the declared scratch root,
  // which must be one deliberately initialised: an empty dir, made so first.
  const init = spawnSync("python3", ["-B", reapTool, "init-root", root], {
    encoding: "utf8",
  });
  expect({ status: init.status, stderr: init.stderr }).toEqual({
    status: 0,
    stderr: "",
  });
  const bin = join(root, "bin");
  mkdirSync(bin, { recursive: true });
  const stub = (name: string, body: string) => {
    const path = join(bin, name);
    writeFileSync(path, `#!/usr/bin/env bash\n${body}\n`);
    chmodSync(path, 0o755);
  };
  stub(
    "pnpm",
    `echo "pnpm $*" >> "${root}/calls"; case "$1" in ios:build:sim:dev:signed) exit 2 ;; *) exit 0 ;; esac`,
  );
  // `lanes.py sim-pick` reads the installed runtimes through `xcrun`; this one
  // serves a recorded listing, so the choice is the same on every host.
  writeFileSync(join(root, "runtimes.json"), RUNTIMES);
  stub(
    "xcrun",
    `if [ "$*" = "simctl list runtimes --json" ]; then cat "${root}/runtimes.json"; else echo "xcrun $*" >> "${root}/calls"; exit 1; fi`,
  );
  stub(
    "cargo",
    `echo "cargo $*" >> "${root}/calls"; printf '%s' "\${TAURI_CONFIG-}" > "${root}/tauri-config"; mkdir -p "$CARGO_TARGET_DIR/debug" && : > "$CARGO_TARGET_DIR/debug/hylla-app" && chmod +x "$CARGO_TARGET_DIR/debug/hylla-app"`,
  );
  return { root, bin };
}

const IOS_27_0 = "com.apple.CoreSimulator.SimRuntime.iOS-27-0";
const IOS_27_1 = "com.apple.CoreSimulator.SimRuntime.iOS-27-1";
const devtype = (name: string, family = "iPhone") => ({
  name,
  productFamily: family,
  identifier: `com.apple.CoreSimulator.SimDeviceType.${name.replaceAll(" ", "-")}`,
});
// `xcrun simctl list runtimes --json` as Xcode 27 printed it on this host,
// trimmed: iOS 27.1, the newest, supports one device type.
const RUNTIMES = JSON.stringify({
  runtimes: [
    {
      identifier: IOS_27_0,
      name: "iOS 27.0",
      version: "27.0",
      platform: "iOS",
      isAvailable: true,
      supportedDeviceTypes: [
        devtype("iPad Air", "iPad"),
        devtype("iPhone 18 Pro"),
      ],
    },
    {
      identifier: IOS_27_1,
      name: "iOS 27.1",
      version: "27.1",
      platform: "iOS",
      isAvailable: true,
      supportedDeviceTypes: [devtype("iPhone Duo")],
    },
  ],
});

function runHarness(args: string[], extra: Record<string, string> = {}) {
  const { root, bin } = stubbedRoot();
  const base = scratchEnv(root);
  delete base.SELFPAIR_RUNTIME;
  delete base.SELFPAIR_DEVICE_TYPE;
  const run = spawnSync("bash", [harness, ...args], {
    encoding: "utf8",
    env: {
      ...base,
      ...extra,
      PATH: `${bin}:${process.env.PATH}`,
      SELFPAIR_ROOT: join(root, "work"),
      SELFPAIR_TARGET: join(root, "target"),
    },
  });
  const calls = existsSync(join(root, "calls"))
    ? readFileSync(join(root, "calls"), "utf8")
    : "";
  return { run, root, calls };
}

describe("self-pair.sh", () => {
  it("parses, including the steps past the phone build no stub reaches", () => {
    const run = spawnSync("bash", ["-n", harness], { encoding: "utf8" });
    expect({ status: run.status, stderr: run.stderr }).toEqual({
      status: 0,
      stderr: "",
    });
  });

  it("stops when the signed phone build fails, rather than pairing a previous build", () => {
    const { run } = runHarness(["stub"]);
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain("the signed phone build failed or refused");
    expect(run.stdout).not.toContain("turning the phone link on");
    // Spawns real processes — bash and three stubs. Their launch time scales
    // with machine load, not with this code, so 5 s is too tight to bound it.
  }, 30_000);

  // Built as `app.hylla`, the desktop would read and write the installed
  // app's own state outside HYLLA_DATA_DIR, which macOS keys by identifier.
  // `lanes.py pair` accepts only the slot the tag's test dir holds, so the
  // desktop is built as that slot, and the slot is recorded before the build.
  it("builds the desktop as the tag's lane slot, never app.hylla", () => {
    const { run, root } = runHarness(["stub"]);
    expect(run.stderr).toContain("the signed phone build failed or refused");
    const config = JSON.parse(readFileSync(join(root, "tauri-config"), "utf8"));
    expect(config).toEqual({
      identifier: "app.hylla.test.slot1",
      productName: "Hylla Test slot1",
    });
    const testDir = join(realpathSync(root), "hylla-lanetest-stub");
    expect(readFileSync(join(testDir, "slot"), "utf8").trim()).toBe("1");
  }, 30_000);

  it("refuses a tag a test identifier cannot carry, before building anything", () => {
    const { run, calls } = runHarness(["Not_A_Job"]);
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain("lowercase");
    expect(calls).toBe("");
  }, 30_000);

  it("refuses a list that does not ship, before building anything", () => {
    for (const list of ["board", "files", ""]) {
      const { run, calls } = runHarness(["--declare", list, "stub"]);
      expect({ list, status: run.status }).toEqual({ list, status: 3 });
      expect(run.stderr).toContain("the one that ships is full-app");
      expect(calls).toBe("");
    }
  }, 30_000);

  it("takes --declare full-app and goes on to build", () => {
    const { run, calls } = runHarness(["--declare", "full-app", "stub"]);
    expect(run.stderr).toContain("the signed phone build failed or refused");
    expect(calls).toContain("cargo build");
  }, 30_000);

  // A fixed runtime and device type went stale as Xcode moved on: both come
  // from `lanes.py sim-pick`, the choice `lanes.py sim` makes.
  it("omitted, picks the newest iOS runtime and its own iPhone", () => {
    const { run } = runHarness(["stub"]);
    expect(run.stdout).toContain(
      `self-pair: simulator com.apple.CoreSimulator.SimDeviceType.iPhone-Duo on ${IOS_27_1}`,
    );
  }, 30_000);

  it("takes a declared runtime and device type", () => {
    const { run } = runHarness(["stub"], {
      SELFPAIR_RUNTIME: "iOS 27.0",
      SELFPAIR_DEVICE_TYPE: "iPhone 18 Pro",
    });
    expect(run.stdout).toContain(
      `self-pair: simulator com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro on ${IOS_27_0}`,
    );
  }, 30_000);

  it("refuses a device type the runtime cannot make, before building anything", () => {
    const { run, calls } = runHarness(["stub"], {
      SELFPAIR_DEVICE_TYPE: "iPhone 17",
    });
    expect(run.status).toBe(3);
    expect(run.stderr).toContain("it supports: iPhone Duo");
    expect(calls).toBe("");
  }, 30_000);
});

/**
 * Every SKIP line but the real-desktop tier's. That tier builds the desktop
 * under the machine's scratch root, which this run withholds so the suite
 * never reaches the developer's real one; the tool-suites gate requires it.
 */
function skipsBesidesTheRealDesktop(stdout: string): string[] {
  return stdout
    .split("\n")
    .filter(
      (line) =>
        line.includes("SKIP") &&
        !line.startsWith("SKIP the real-desktop tier ("),
    );
}

/**
 * The suites' environment, without what would lead them to a real root or
 * build, or require the real tier this run withholds.
 */
function suiteEnv(): NodeJS.ProcessEnv {
  const env = { ...process.env };
  for (const key of [
    "CASCADE_SCRATCH_ROOT",
    "CARGO_TARGET_DIR",
    "XTASK_TOOL_SUITES_REQUIRE_REAL",
  ])
    delete env[key];
  return env;
}

// `lanes.py declare` is the one implementation self-pair.sh calls. Its cases
// live in a Python suite beside it; this runs that suite, so the gate that ran
// the old declare.sh cases keeps running every refusal.
describe("lanes.py declare", () => {
  it("passes its suite against the real lsof", () => {
    const run = spawnSync("python3", ["-B", declareSuite], {
      encoding: "utf8",
      env: suiteEnv(),
    });
    expect({ status: run.status, out: run.stdout + run.stderr }).toEqual({
      status: 0,
      out: expect.stringMatching(
        /lanes_declare: \d+ case\(s\), 0 failure\(s\)/,
      ),
    });
    expect(skipsBesidesTheRealDesktop(run.stdout)).toEqual([]);
  }, 300_000);
});

// `lanes.py pair` is the pairing self-pair.sh calls; its suite drives it
// against the real lsof and stand-in idb and xcrun.
describe("lanes.py pair", () => {
  it("passes its suite against stand-in device tools", () => {
    const run = spawnSync("python3", ["-B", pairSuite], {
      encoding: "utf8",
      env: suiteEnv(),
    });
    expect({ status: run.status, out: run.stdout + run.stderr }).toEqual({
      status: 0,
      out: expect.stringMatching(/lanes_pair: \d+ case\(s\), 0 failure\(s\)/),
    });
    expect(skipsBesidesTheRealDesktop(run.stdout)).toEqual([]);
  }, 300_000);
});
