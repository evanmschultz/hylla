// @vitest-environment node
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { stripVTControlCharacters } from "node:util";
import { expect, it } from "vitest";

function hasFullPageServerSummary(stdout: string): boolean {
  return /Tests\s+15 passed \(15\)/.test(stripVTControlCharacters(stdout));
}

it.each([
  {
    name: "plain full-15 summary",
    stdout: "Tests  15 passed (15)",
    accepted: true,
  },
  {
    name: "ANSI-decorated full-15 summary",
    stdout:
      "\u001b[2m      Tests \u001b[22m \u001b[1m\u001b[32m15 passed\u001b[39m\u001b[22m\u001b[90m (15)\u001b[39m",
    accepted: true,
  },
  {
    name: "missing summary",
    stdout: "Test Files  1 passed (1)",
    accepted: false,
  },
  { name: "empty output", stdout: "", accepted: false },
  {
    name: "wrong passed count",
    stdout: "Tests  14 passed (15)",
    accepted: false,
  },
  { name: "wrong total", stdout: "Tests  15 passed (16)", accepted: false },
  {
    name: "failed summary",
    stdout: "Tests  1 failed | 14 passed (15)",
    accepted: false,
  },
  {
    name: "skipped summary",
    stdout: "Tests  14 passed | 1 skipped (15)",
    accepted: false,
  },
])("page-server summary predicate: $name", ({ stdout, accepted }) => {
  expect(hasFullPageServerSummary(stdout)).toBe(accepted);
});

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
      [
        "run",
        "--config",
        "tests/page-server.vitest.config.ts",
        "tests/page-server.test.ts",
      ],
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
      hasFullPageServerSummary(run.stdout),
      `child status=${run.status}; stdout has ANSI=${run.stdout.includes("\u001b[")}; stdout=${JSON.stringify(run.stdout)}; stderr=${JSON.stringify(run.stderr)}`,
    ).toBe(true);
    const left = readdirSync(tmp);
    expect(
      left.filter((name) => name.startsWith("hylla-page-")),
      `left in the child's temporary folder: ${JSON.stringify(left)}`,
    ).toEqual([]);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}, 300_000);
