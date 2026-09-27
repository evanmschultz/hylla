import { spawnSync } from "node:child_process";
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const harness = join(here, "self-pair.sh");

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0))
    rmSync(root, { recursive: true, force: true });
});

/**
 * The harness only reaches a device after the two builds, so the phone-build
 * step is observable with the tools it shells out to stubbed: `pnpm` succeeds
 * for the desktop bundle and fails for the signed phone build, `cargo` leaves
 * the binary the next line demands.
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
    'case "$1" in ios:build:sim:dev:signed) exit 2 ;; *) exit 0 ;; esac',
  );
  stub(
    "cargo",
    'mkdir -p "$CARGO_TARGET_DIR/debug" && : > "$CARGO_TARGET_DIR/debug/hylla-app" && chmod +x "$CARGO_TARGET_DIR/debug/hylla-app"',
  );
  return { root, bin };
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
    const { root, bin } = stubbedRoot();
    const run = spawnSync("bash", [harness, "stub"], {
      encoding: "utf8",
      env: {
        ...process.env,
        PATH: `${bin}:${process.env.PATH}`,
        SELFPAIR_ROOT: join(root, "work"),
        SELFPAIR_TARGET: join(root, "target"),
        APPLE_DEVELOPMENT_TEAM: "ZZ9TESTTEAM",
      },
    });
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain("the signed phone build failed or refused");
    expect(run.stdout).not.toContain("turning the phone link on");
    // Spawns real processes — bash and three stubs. Their launch time scales
    // with machine load, not with this code, so 5 s is too tight to bound it.
  }, 30_000);
});
