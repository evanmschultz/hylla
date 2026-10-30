import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, describe, expect, it } from "vitest";

const app = path.resolve(import.meta.dirname, "..");
const fixture = mkdtempSync(path.join(tmpdir(), "hylla-forbid-only-"));
writeFileSync(path.join(fixture, "package.json"), '{"type":"module"}');
const playwright = path.join(app, "node_modules/@playwright/test");
afterAll(() => rmSync(fixture, { recursive: true, force: true }));

for (const config of [
  "playwright.config.ts",
  "playwright.quiet.config.ts",
  "playwright.stale.config.ts",
]) {
  describe(config, () => {
    for (const focus of ["none", "test", "describe"] as const) {
      const focused = focus !== "none";
      it(`${focused ? `refuses ${focus}.only` : "accepts ordinary tests"} without CI`, () => {
        const dir = path.join(fixture, `${config}-${focus}`);
        const spec = path.join(fixture, `${config}-${focus}.spec.ts`);
        writeFileSync(
          spec,
          `import { test } from ${JSON.stringify(path.join(playwright, "index.mjs"))};\n${
            focus === "describe"
              ? 'test.describe.only("focused group", () => { test("focus control", () => {}); });'
              : `test${focused ? ".only" : ""}("focus control", () => {});`
          }\n`,
        );
        const wrapper = `${dir}.config.ts`;
        // Keep the real config's policy, but isolate discovery from the app and its servers.
        writeFileSync(
          wrapper,
          `import base from ${JSON.stringify(path.join(app, config))};\nexport default { ...base, testDir: ${JSON.stringify(fixture)}, testMatch: ${JSON.stringify(path.basename(spec))}, projects: [{ name: "control" }], grep: undefined, grepInvert: undefined, globalSetup: undefined, webServer: undefined };\n`,
        );
        const env = { ...process.env };
        delete env.CI;
        Object.assign(env, {
          HYLLA_E2E_RUN_ID: "forbid-only-discovery",
          HYLLA_E2E_PORT_OFFSET: "0",
          HYLLA_E2E_DEVSERVER_BIN: process.execPath,
        });
        const result = spawnSync(
          process.execPath,
          [
            path.join(playwright, "cli.js"),
            "test",
            "--config",
            wrapper,
            "--list",
          ],
          { cwd: app, env, encoding: "utf8", timeout: 30_000 },
        );
        const output = `${result.stdout}\n${result.stderr}`;
        expect(result.error, output).toBeUndefined();
        expect(result.status, output).toBe(focused ? 1 : 0);
        if (focused) expect(output).toContain("forbidOnly");
        else expect(output).toContain("Total: 1 test in 1 file");
      });
    }
  });
}
