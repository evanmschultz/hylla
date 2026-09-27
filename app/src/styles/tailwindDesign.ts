import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
// Tailwind's own resolver, so a test's oracle is the compiler rather than a
// hand-written list of what a utility may look like.
import { __unstable__loadDesignSystem } from "tailwindcss";

export const APP = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../..",
);
export const STYLES = path.join(APP, "src/styles");

async function loadStylesheet(id: string, base: string) {
  let file: string;
  if (id.startsWith(".")) {
    file = path.resolve(base, id);
  } else {
    const parts = id.split("/");
    const pkg = id.startsWith("@") ? parts.slice(0, 2).join("/") : parts[0];
    const rest = id.slice(pkg.length + 1);
    const pkgDir = path.join(APP, "node_modules", pkg);
    const manifest = JSON.parse(
      await readFile(path.join(pkgDir, "package.json"), "utf8"),
    );
    const entry = manifest.exports?.[rest ? `./${rest}` : "."];
    const rel =
      typeof entry === "string"
        ? entry
        : (entry?.style ?? entry?.default ?? manifest.style);
    file = path.join(pkgDir, rel);
  }
  return {
    path: file,
    base: path.dirname(file),
    content: await readFile(file, "utf8"),
  };
}

/** The app's own design system, compiled from `globals.css`. */
export async function loadAppDesign() {
  return __unstable__loadDesignSystem(
    await readFile(path.join(STYLES, "globals.css"), "utf8"),
    {
      base: STYLES,
      loadStylesheet,
      loadModule: async (id: string) => {
        throw new Error(`unexpected JS module in CSS: ${id}`);
      },
    },
  );
}
