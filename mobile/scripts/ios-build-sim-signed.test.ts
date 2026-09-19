import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";

const scripts = dirname(fileURLToPath(import.meta.url));
const mobile = dirname(scripts);
const clear = join(scripts, "ios-clear-sim-output.sh");
const signed = join(scripts, "ios-build-sim-signed.sh");

const json = (path: string) => JSON.parse(readFileSync(path, "utf8"));
const productOf = (conf: string) => json(join(mobile, "src-tauri", conf)).productName as string;

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true });
});

/** A build dir shaped like `gen/apple/build` after a dev AND a prod build. */
function buildTree(): string {
  const root = mkdtempSync(join(tmpdir(), "ios-clear-"));
  roots.push(root);
  const file = (rel: string) => {
    mkdirSync(dirname(join(root, rel)), { recursive: true });
    writeFileSync(join(root, rel), "x");
  };
  file("arm64-sim/Hylla Dev.app/Hylla Dev");
  file("arm64-sim/Hylla.app/Hylla");
  file("hylla-mobile_iOS.xcarchive/Products/Applications/Hylla Dev.app/Hylla Dev");
  file("hylla-mobile_iOS.xcarchive/Info.plist");
  file("arm64/Hylla Dev.ipa");
  file("ExportOptions.plist");
  return root;
}

describe("ios-clear-sim-output.sh", () => {
  it("removes only the named product's simulator app and the scheme archive", () => {
    const root = buildTree();
    const run = spawnSync("bash", [clear, root, "Hylla Dev"], { encoding: "utf8" });
    expect(run.stderr).toBe("");
    expect(run.status).toBe(0);
    expect(existsSync(join(root, "arm64-sim/Hylla Dev.app"))).toBe(false);
    expect(existsSync(join(root, "hylla-mobile_iOS.xcarchive"))).toBe(false);
    expect(existsSync(join(root, "arm64-sim/Hylla.app/Hylla"))).toBe(true);
    expect(existsSync(join(root, "arm64/Hylla Dev.ipa"))).toBe(true);
    expect(existsSync(join(root, "ExportOptions.plist"))).toBe(true);
  });

  it("succeeds on a first build where nothing exists yet", () => {
    const root = mkdtempSync(join(tmpdir(), "ios-clear-"));
    roots.push(root);
    const run = spawnSync("bash", [clear, join(root, "build"), "Hylla Dev"], { encoding: "utf8" });
    expect(run.status).toBe(0);
  });

  it.each(["", ".", "..", "a/b", "../Hylla"])("refuses product name %j and removes nothing", (name) => {
    const root = buildTree();
    const run = spawnSync("bash", [clear, root, name], { encoding: "utf8" });
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("product name");
    expect(existsSync(join(root, "arm64-sim/Hylla Dev.app/Hylla Dev"))).toBe(true);
    expect(existsSync(join(root, "hylla-mobile_iOS.xcarchive/Info.plist"))).toBe(true);
  });
});

describe("ios-build-sim-signed.sh", () => {
  it("refuses to build without APPLE_DEVELOPMENT_TEAM, before clearing anything", () => {
    const env = { ...process.env };
    delete env.APPLE_DEVELOPMENT_TEAM;
    const run = spawnSync("bash", [signed, "Hylla Dev"], { encoding: "utf8", env });
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("APPLE_DEVELOPMENT_TEAM");
    expect(run.stdout).not.toContain("clearing");
  });

  it("refuses an empty APPLE_DEVELOPMENT_TEAM the same way", () => {
    const run = spawnSync("bash", [signed, "Hylla Dev"], {
      encoding: "utf8",
      env: { ...process.env, APPLE_DEVELOPMENT_TEAM: "" },
    });
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("APPLE_DEVELOPMENT_TEAM");
  });
});

describe("package.json signed simulator scripts", () => {
  const scriptsOf = json(join(mobile, "package.json")).scripts as Record<string, string>;
  const prod = productOf("tauri.conf.json");
  const dev = productOf("tauri.dev.conf.json");

  it("build the product the config names, signed, dev with the dev config", () => {
    expect(scriptsOf["ios:build:sim:signed"]).toBe(`bash scripts/ios-build-sim-signed.sh '${prod}'`);
    expect(scriptsOf["ios:build:sim:dev:signed"]).toBe(
      `bash scripts/ios-build-sim-signed.sh '${dev}' --config src-tauri/tauri.dev.conf.json`,
    );
  });

  it("install the path tauri moves the signed product to", () => {
    expect(scriptsOf["ios:run:sim:dev"]).toContain(`'src-tauri/gen/apple/build/arm64-sim/${dev}.app'`);
    expect(scriptsOf["ios:run:sim"]).toContain(`'src-tauri/gen/apple/build/arm64-sim/${prod}.app'`);
  });
});
