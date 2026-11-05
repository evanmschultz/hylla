import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { serveFolder } from "./e2e/work-writes";

/**
 * The folder `hylla serve` starts in, taken outside a Playwright run (the
 * real-app specs, vitest), is gone once the run that took it has ended.
 */

const CHILD = "HYLLA_SERVE_FOLDER_CHILD";

describe("serveFolder outside a Playwright run", () => {
  it.runIf(process.env[CHILD] === "1")("child: takes a serve folder", () => {
    expect(readdirSync(serveFolder())).toEqual([]);
  });

  it("leaves nothing in the temporary folder once its run ends", () => {
    const tmp = mkdtempSync(path.join(tmpdir(), "serve-folder-probe-"));
    try {
      const env: NodeJS.ProcessEnv = {
        ...process.env,
        TMPDIR: tmp,
        [CHILD]: "1",
      };
      delete env.HYLLA_E2E_OPEN_DIR;
      const run = spawnSync(
        path.join("node_modules", ".bin", "vitest"),
        ["run", "tests/serve-folder-owned.test.ts", "-t", "child:"],
        { cwd: path.resolve(import.meta.dirname, ".."), env, encoding: "utf8" },
      );
      expect(run.status, `${run.stdout}\n${run.stderr}`).toBe(0);
      expect(run.stdout).toMatch(/1 passed/);
      expect(readdirSync(tmp)).toEqual([]);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  }, 60_000);
});
