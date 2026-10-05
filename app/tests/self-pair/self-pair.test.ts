import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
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
  stub(
    "cargo",
    `echo "cargo $*" >> "${root}/calls"; printf '%s' "\${TAURI_CONFIG-}" > "${root}/tauri-config"; mkdir -p "$CARGO_TARGET_DIR/debug" && : > "$CARGO_TARGET_DIR/debug/hylla-app" && chmod +x "$CARGO_TARGET_DIR/debug/hylla-app"`,
  );
  return { root, bin };
}

function runHarness(args: string[]) {
  const { root, bin } = stubbedRoot();
  const run = spawnSync("bash", [harness, ...args], {
    encoding: "utf8",
    env: {
      ...scratchEnv(root),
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
  it("builds the desktop as a lane test app named after the tag, never app.hylla", () => {
    const { run, root } = runHarness(["stub"]);
    expect(run.stderr).toContain("the signed phone build failed or refused");
    const config = JSON.parse(readFileSync(join(root, "tauri-config"), "utf8"));
    expect(config.identifier).toBe("app.hylla.test.stub");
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
});

// `lanes.py declare` is the one implementation self-pair.sh calls. Its cases
// live in a Python suite beside it; this runs that suite, so the gate that ran
// the old declare.sh cases keeps running every refusal and the one declaration.
describe("lanes.py declare", () => {
  it("passes its suite against a fake desktop and the real lsof", () => {
    const env = { ...process.env };
    delete env.CASCADE_SCRATCH_ROOT;
    const run = spawnSync("python3", ["-B", declareSuite], {
      encoding: "utf8",
      env,
    });
    expect({ status: run.status, out: run.stdout + run.stderr }).toEqual({
      status: 0,
      out: expect.stringMatching(
        /lanes_declare: \d+ case\(s\), 0 failure\(s\)/,
      ),
    });
    expect(run.stdout).not.toContain("SKIP");
  }, 300_000);
});

// `lanes.py pair` is the pairing self-pair.sh calls; its suite drives it
// against a fake desktop, the real lsof, and stand-in idb and xcrun.
describe("lanes.py pair", () => {
  it("passes its suite against a fake desktop and stand-in device tools", () => {
    const env = { ...process.env };
    delete env.CASCADE_SCRATCH_ROOT;
    const run = spawnSync("python3", ["-B", pairSuite], {
      encoding: "utf8",
      env,
    });
    expect({ status: run.status, out: run.stdout + run.stderr }).toEqual({
      status: 0,
      out: expect.stringMatching(/lanes_pair: \d+ case\(s\), 0 failure\(s\)/),
    });
    expect(run.stdout).not.toContain("SKIP");
  }, 300_000);
});
