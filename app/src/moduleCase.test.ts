import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * On a case-blind disk (macOS and Windows by default) an extensionless import
 * finds a module by trying each extension, and `./ArchivedLane` then opens
 * `archivedLane.ts` before it ever tries `ArchivedLane.tsx`. Two such modules
 * build on Linux and break on a Mac, or the other way round. Whole paths that
 * differ only by case are the xtask case guard's; this is the import-name
 * clash it cannot see, because the extensions differ.
 */

const SRC = fileURLToPath(new URL("./", import.meta.url));
// What an extensionless import or a directory import can land on.
const MODULE = /\.(?:[cm]?[jt]sx?|json)$/;

/** The import name a module answers to: no extension, no trailing `/index`. */
function importName(path: string): string | null {
  if (!MODULE.test(path)) return null;
  return path.replace(MODULE, "").replace(/\/index$/, "");
}

/** Groups of modules whose import names differ only by letter case. */
function caseClashes(paths: readonly string[]): string[][] {
  const byFolded = new Map<string, Map<string, string[]>>();
  for (const p of paths) {
    const name = importName(p);
    if (name === null) continue;
    const spellings = byFolded.get(name.toLowerCase()) ?? new Map();
    spellings.set(name, [...(spellings.get(name) ?? []), p]);
    byFolded.set(name.toLowerCase(), spellings);
  }
  return [...byFolded.values()]
    .filter((s) => s.size > 1)
    .map((s) => [...s.values()].flat().sort());
}

describe("module names under src", () => {
  it("finds two modules one import name reaches on a case-blind disk", () => {
    expect(
      caseClashes([
        "features/kanban/ArchivedLane.tsx",
        "features/kanban/archivedLane.ts",
        "features/kanban/ArchivedLane.test.tsx",
        "lib/Util/index.ts",
        "lib/util.ts",
        "styles/a.css",
        "styles/A.css",
      ]),
    ).toEqual([
      ["features/kanban/ArchivedLane.tsx", "features/kanban/archivedLane.ts"],
      ["lib/Util/index.ts", "lib/util.ts"],
    ]);
  });

  it("lets one module stand beside its tests and its own other extensions", () => {
    expect(
      caseClashes(["a/Lane.tsx", "a/Lane.test.tsx", "a/Lane.ts", "a/lane.css"]),
    ).toEqual([]);
  });

  it("no two tracked modules differ only by case", () => {
    const tracked = execFileSync("git", ["ls-files", "-z", "--", "."], {
      cwd: SRC,
      encoding: "utf8",
      maxBuffer: 1 << 26,
    })
      .split("\0")
      .filter((p) => p !== "");
    // An empty listing would pass anything.
    expect(tracked.length).toBeGreaterThan(100);
    expect(caseClashes(tracked)).toEqual([]);
  });
});
