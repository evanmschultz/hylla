import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import committed from "./licences.json";

const STYLES = fileURLToPath(new URL("../styles/", import.meta.url));

/** The npm package a bare `@import "pkg"` or `@import "pkg/file.css"` names. */
function packageOf(spec: string): string {
  const parts = spec.split("/");
  return spec.startsWith("@") ? parts.slice(0, 2).join("/") : parts[0];
}

describe("the npm licence list", () => {
  // A package listed under devDependencies still ships when the app's CSS
  // imports it: its code is in the bundle, so its licence must be on the page.
  it("names every package the shipped CSS imports", () => {
    const listed = new Set(committed.npm.map((p) => p.name));
    const imported = new Set<string>();
    for (const file of readdirSync(STYLES).filter((f) => f.endsWith(".css"))) {
      const text = readFileSync(STYLES + file, "utf8");
      for (const m of text.matchAll(/^@import\s+"([^".][^"]*)"/gm)) {
        imported.add(packageOf(m[1]));
      }
    }
    expect(imported.size).toBeGreaterThan(0);
    const missing = [...imported].filter((name) => !listed.has(name)).sort();
    expect(missing).toEqual([]);
  });
});
