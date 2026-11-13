import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const styles = dirname(fileURLToPath(import.meta.url));
const app = resolve(styles, "..", "..");
const read = (path: string) => readFileSync(path, "utf8");

// shadcn's Tailwind layer is copied into the app, so the dev-only shadcn
// CLI and the packages it pulls in stay out of the install.
describe("the vendored shadcn Tailwind layer", () => {
  it("is imported from the local copy, never the shadcn package", () => {
    const globals = read(join(styles, "globals.css"));
    expect(globals).toContain('@import "./shadcn-tailwind.css";');
    expect(globals).not.toMatch(/@import\s+["']shadcn\//);
  });

  it("does not install the shadcn package", () => {
    const manifest = JSON.parse(read(join(app, "package.json")));
    expect(manifest.dependencies ?? {}).not.toHaveProperty("shadcn");
    expect(manifest.devDependencies ?? {}).not.toHaveProperty("shadcn");
  });

  it("carries its MIT notice beside the copy", () => {
    const copy = join(styles, "shadcn-tailwind.css");
    const licence = join(styles, "shadcn-tailwind.LICENSE.md");
    expect(existsSync(copy)).toBe(true);
    expect(read(copy)).toContain("Copyright (c) 2023 shadcn");
    expect(read(copy)).toContain("MIT License");
    expect(read(licence)).toMatch(
      /^MIT License\n\nCopyright \(c\) 2023 shadcn\n/,
    );
  });
});
