// @vitest-environment node
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, it } from "vitest";

/**
 * The page-server tests leave none of their own folders in the temporary
 * folder once their run ends: run whole in a child whose temporary folder is
 * an empty one of this test's own.
 *
 * Only this suite's own `hylla-page-*` names are judged. The nested
 * Playwright runs keep caches of their own there, which are not this suite's
 * to remove; they are listed in the failure message so a reader sees them.
 */
it("page-server.test.ts leaves no hylla-page-* folder behind", () => {
  const tmp = mkdtempSync(path.join(tmpdir(), "page-server-leak-probe-"));
  try {
    const run = spawnSync(
      path.join("node_modules", ".bin", "vitest"),
      ["run", "tests/page-server.test.ts"],
      {
        cwd: path.resolve(import.meta.dirname, ".."),
        env: { ...process.env, TMPDIR: tmp },
        encoding: "utf8",
        timeout: 240_000,
      },
    );
    expect(run.error, run.stderr).toBeUndefined();
    expect(run.status, `${run.stdout}\n${run.stderr}`).toBe(0);
    // Every test of the file ran: a filtered or empty run proves nothing.
    expect(
      run.stdout,
      `child status=${run.status}; stdout has ANSI=${run.stdout.includes("\u001b[")}; stdout=${JSON.stringify(run.stdout)}; stderr=${JSON.stringify(run.stderr)}`,
    ).toMatch(/Tests\s+22 passed \(22\)/);
    const left = readdirSync(tmp);
    expect(
      left.filter((name) => name.startsWith("hylla-page-")),
      `left in the child's temporary folder: ${JSON.stringify(left)}`,
    ).toEqual([]);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}, 300_000);
