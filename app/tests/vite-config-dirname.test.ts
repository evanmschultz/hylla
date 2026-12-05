// @vitest-environment node
import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";

// Vite's native config loader runs the config as plain ES module code, where
// `__dirname` does not exist; `import.meta.dirname` works under every loader.
it("vite.config.ts names its folder by import.meta.dirname, never __dirname", () => {
  const config = readFileSync(
    path.join(import.meta.dirname, "..", "vite.config.ts"),
    "utf8",
  );
  const lines = config
    .split("\n")
    .flatMap((text, i) =>
      /\b__dirname\b/.test(text) ? [`${i + 1}: ${text.trim()}`] : [],
    );
  expect(lines).toEqual([]);
});
