import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  artifactExecutable,
  type CargoBinary,
  DEVSERVER,
  isListing,
  KANBAN_DEMO,
  NEVER_COMPILE_MARKER,
  neverCompiles,
  PREBUILT_DIR_VAR,
  pinCopy,
  pinnedBinary,
  pinPrebuilt,
  prebuildPlan,
} from "./e2e-bins";

const dirs: string[] = [];
function scratch(): string {
  const dir = mkdtempSync(join(tmpdir(), "hylla-e2e-bins-"));
  dirs.push(dir);
  return dir;
}
afterEach(() => {
  for (const dir of dirs.splice(0))
    rmSync(dir, { recursive: true, force: true });
});

/** One `compiler-artifact` line shaped as cargo prints it. */
function artifact(
  name: string,
  kind: string,
  executable: string | null,
): string {
  return JSON.stringify({
    reason: "compiler-artifact",
    target: { name, kind: [kind] },
    filenames: executable ? [executable] : [],
    executable,
    fresh: true,
  });
}

describe("artifactExecutable", () => {
  it("takes the executable of the named target and kind only", () => {
    const stdout = [
      artifact("hylla_fe_api", "lib", null),
      // A bin of the same name in another kind is not the example.
      artifact("kanban_demo", "bin", "/t/debug/kanban_demo"),
      artifact("kanban_demo", "example", "/t/debug/examples/kanban_demo"),
      JSON.stringify({ reason: "build-finished", success: true }),
      "",
    ].join("\n");
    expect(artifactExecutable(stdout, KANBAN_DEMO)).toBe(
      "/t/debug/examples/kanban_demo",
    );
  });

  it("ignores lines that are not cargo's messages", () => {
    const stdout = `a build script said hi\n${artifact("devserver", "bin", "/t/debug/devserver")}\n`;
    expect(artifactExecutable(stdout, DEVSERVER)).toBe("/t/debug/devserver");
  });

  it("refuses when cargo reported none", () => {
    expect(() =>
      artifactExecutable(artifact("other", "bin", "/t/o"), DEVSERVER),
    ).toThrow(/0 executable\(s\) for bin devserver/);
  });

  it("refuses to guess between two", () => {
    const stdout = [
      artifact("devserver", "bin", "/a/devserver"),
      artifact("devserver", "bin", "/b/devserver"),
    ].join("\n");
    expect(() => artifactExecutable(stdout, DEVSERVER)).toThrow(
      /2 executable\(s\).*\/a\/devserver, \/b\/devserver/,
    );
  });
});

describe("pinCopy", () => {
  it("copies an executable that outlives its source", () => {
    const dir = scratch();
    const source = join(dir, "built");
    writeFileSync(source, "#!/bin/sh\necho pinned\n");
    chmodSync(source, 0o644);
    const pinned = pinCopy(source, join(dir, "bin"), "devserver");
    // The race this exists for: cargo removes its own copy mid-run.
    unlinkSync(source);
    expect(readFileSync(pinned, "utf8")).toBe("#!/bin/sh\necho pinned\n");
    expect(statSync(pinned).mode & 0o777).toBe(0o755);
  });
});

describe("pinPrebuilt", () => {
  it("pins the named binary from the prebuilt dir, never building", () => {
    const dir = scratch();
    const prebuilt = join(dir, "prebuilt");
    mkdirSync(prebuilt);
    writeFileSync(join(prebuilt, "devserver"), "#!/bin/sh\necho main\n");
    chmodSync(join(prebuilt, "devserver"), 0o755);
    const pinned = pinPrebuilt(DEVSERVER, prebuilt, join(dir, "bin"));
    expect(pinned).toBe(join(dir, "bin", "devserver"));
    expect(readFileSync(pinned, "utf8")).toBe("#!/bin/sh\necho main\n");
  });

  it("refuses a dir that lacks the binary, naming it and the variable", () => {
    const dir = scratch();
    expect(() => pinPrebuilt(KANBAN_DEMO, dir, join(dir, "bin"))).toThrow(
      new RegExp(`${PREBUILT_DIR_VAR}=.*kanban_demo does not exist`),
    );
  });
});

describe("prebuildPlan", () => {
  it("does nothing for a listing, even with no folder and no marker", () => {
    expect(
      prebuildPlan({
        listing: true,
        prebuiltDir: undefined,
        neverCompiles: false,
      }),
    ).toEqual({ kind: "none" });
    expect(
      prebuildPlan({ listing: true, prebuiltDir: "", neverCompiles: true }),
    ).toEqual({ kind: "none" });
  });

  it("refuses a never-compile checkout with no folder, naming the variable and marker", () => {
    for (const prebuiltDir of [undefined, ""]) {
      const plan = prebuildPlan({
        listing: false,
        prebuiltDir,
        neverCompiles: true,
      });
      expect(plan.kind).toBe("refuse");
      if (plan.kind !== "refuse") continue;
      expect(plan.message).toContain(PREBUILT_DIR_VAR);
      expect(plan.message).toContain(NEVER_COMPILE_MARKER);
      expect(plan.message).toContain("devserver, kanban_demo and hylla");
      expect(plan.message).not.toContain("\n");
    }
  });

  it("pins from the folder in a never-compile checkout", () => {
    expect(
      prebuildPlan({
        listing: false,
        prebuiltDir: "/prebuilt",
        neverCompiles: true,
      }),
    ).toEqual({ kind: "pin", prebuiltDir: "/prebuilt" });
  });

  it("pins from the folder without the marker", () => {
    expect(
      prebuildPlan({
        listing: false,
        prebuiltDir: "/prebuilt",
        neverCompiles: false,
      }),
    ).toEqual({ kind: "pin", prebuiltDir: "/prebuilt" });
  });

  it("builds with no marker and no folder", () => {
    for (const prebuiltDir of [undefined, ""]) {
      expect(
        prebuildPlan({ listing: false, prebuiltDir, neverCompiles: false }),
      ).toEqual({ kind: "build" });
    }
  });
});

describe("isListing", () => {
  it("is true only when --list is an argument", () => {
    expect(isListing(["node", "playwright", "test", "--list"])).toBe(true);
    expect(isListing(["node", "playwright", "test"])).toBe(false);
    expect(isListing(["node", "playwright", "test", "--last-failed"])).toBe(
      false,
    );
  });
});

describe("neverCompiles", () => {
  it("is true only when the marker file is at the checkout's top level", () => {
    const toplevel = scratch();
    expect(neverCompiles(toplevel)).toBe(false);
    mkdirSync(join(toplevel, ".hylla"));
    expect(neverCompiles(toplevel)).toBe(false);
    writeFileSync(join(toplevel, NEVER_COMPILE_MARKER), "");
    expect(neverCompiles(toplevel)).toBe(true);
  });
});

describe("pinnedBinary", () => {
  const binary: CargoBinary = { ...DEVSERVER, envVar: "HYLLA_TEST_PINNED" };

  it("returns an executable file's path", () => {
    const file = join(scratch(), "devserver");
    writeFileSync(file, "");
    chmodSync(file, 0o755);
    expect(pinnedBinary(binary, { HYLLA_TEST_PINNED: file })).toBe(file);
  });

  it("names the variable when it is unset or empty", () => {
    expect(() => pinnedBinary(binary, {})).toThrow(
      /HYLLA_TEST_PINNED is unset/,
    );
    expect(() => pinnedBinary(binary, { HYLLA_TEST_PINNED: "" })).toThrow(
      /HYLLA_TEST_PINNED is unset/,
    );
  });

  it("names the variable when the path does not exist", () => {
    const missing = join(scratch(), "gone");
    expect(() => pinnedBinary(binary, { HYLLA_TEST_PINNED: missing })).toThrow(
      /HYLLA_TEST_PINNED=.*gone does not exist/,
    );
  });

  it("refuses a directory and a file that is not executable", () => {
    const dir = scratch();
    const sub = join(dir, "sub");
    mkdirSync(sub);
    expect(() => pinnedBinary(binary, { HYLLA_TEST_PINNED: sub })).toThrow(
      /is not a regular file/,
    );
    const file = join(dir, "plain");
    writeFileSync(file, "");
    chmodSync(file, 0o644);
    expect(() => pinnedBinary(binary, { HYLLA_TEST_PINNED: file })).toThrow(
      /HYLLA_TEST_PINNED=.*plain is not executable/,
    );
  });
});
