import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = fileURLToPath(new URL("../../", import.meta.url));
const manifest = (dir: string): { packageManager: string } =>
  JSON.parse(readFileSync(join(ROOT, dir, "package.json"), "utf8"));
const PIN = manifest("app").packageManager;
const VERSION = PIN.split("@")[1].split("+")[0];

describe("pnpm entry from outside the frontend", () => {
  it("keeps the full integrity pin equal in each entry manifest", () => {
    expect(PIN).toMatch(/^pnpm@\d+\.\d+\.\d+\+sha512\.[a-f0-9]{128}$/);
    expect(manifest(".").packageManager).toBe(PIN);
    expect(manifest("mobile").packageManager).toBe(PIN);
  });

  // Corepack selects a version before pnpm applies -C or --dir.
  it.each([
    [".", ["-C", "app"]],
    [".", ["--dir", "mobile"]],
    ["xtask", ["-C", "../app"]],
    ["app", []],
    ["mobile", []],
  ] as const)("resolves the declared version from %s with %j", (cwd, args) => {
    const version = execFileSync("pnpm", [...args, "--version"], {
      cwd: join(ROOT, cwd),
      encoding: "utf8",
      timeout: 10_000,
      env: {
        ...process.env,
        COREPACK_ENABLE_NETWORK: "0",
        COREPACK_ENABLE_AUTO_PIN: "0",
        COREPACK_DEFAULT_TO_LATEST: "0",
      },
    });
    expect(version.trim()).toBe(VERSION);
  });
});
