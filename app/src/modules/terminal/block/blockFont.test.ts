import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * The block terminal's chrome is the terminal's: with the terminal's own font
 * switched on, its history, completions, folder and sticky command draw in the
 * terminal's face, not the General code face beside it.
 */
describe("block terminal chrome", () => {
  it("every face it names is the terminal's, falling back to the code font", () => {
    const css = readFileSync(
      fileURLToPath(new URL("./block.css", import.meta.url)),
      "utf8",
    );
    const faces = [...css.matchAll(/font-family:\s*([^;]+);/g)].map(
      (m) => m[1],
    );
    expect(faces.length).toBeGreaterThan(0);
    for (const face of faces) {
      expect(face).toMatch(
        /^var\(--terminal-font-family, var\(--code-font-family,/,
      );
    }
  });

  it("every rule that draws in the terminal's face draws at the terminal's weight", () => {
    const css = readFileSync(
      fileURLToPath(new URL("./block.css", import.meta.url)),
      "utf8",
    );
    const rules = [...css.matchAll(/[^{}]+\{([^}]*)\}/g)]
      .map((m) => m[1] ?? "")
      .filter((body) =>
        /font-family:\s*var\(--terminal-font-family/.test(body),
      );
    expect(rules.length).toBeGreaterThan(0);
    for (const body of rules) {
      expect(body).toMatch(
        /font-weight:\s*var\(--terminal-font-weight, var\(--code-font-weight, normal\)\);/,
      );
    }
  });
});
