import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const src = resolve(dirname(fileURLToPath(import.meta.url)), "..");

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    return /\.(tsx?|css)$/.test(name) && !/\.test\.tsx?$/.test(name)
      ? [path]
      : [];
  });
}

describe("the notch insets", () => {
  // iOS reports env(safe-area-inset-*) unscaled under the phone's zoom, so a
  // raw read grows with the zoom and pushes the app off the top of the screen.
  it("are read only through the zoom-corrected --safe-* values", () => {
    const raw = sources(src)
      .filter((f) => relative(src, f) !== join("styles", "globals.css"))
      .filter((f) => readFileSync(f, "utf8").includes("env(safe-area-inset"))
      .map((f) => relative(src, f));
    expect(raw).toEqual([]);
  });

  it("is a guard that can fire", () => {
    const globals = readFileSync(join(src, "styles", "globals.css"), "utf8");
    expect(globals).toContain("env(safe-area-inset-top)");
  });
});
