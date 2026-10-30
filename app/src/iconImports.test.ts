// @vitest-environment node
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { type ESTree, parseSync } from "vite";
import { describe, expect, it } from "vitest";

const packageName = "@hugeicons/core-free-icons";
const require = createRequire(import.meta.url);
const sourceRoot = fileURLToPath(new URL(".", import.meta.url));

function sourceFiles(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    return entry.isDirectory()
      ? sourceFiles(path)
      : /\.[cm]?[jt]sx?$/.test(entry.name) && !entry.name.endsWith(".d.ts")
        ? [path]
        : [];
  });
}

function iconImports(source: string, filename: string) {
  const parsed = parseSync(filename, source, {
    lang: filename.endsWith(".tsx") ? "tsx" : "ts",
  });
  if (parsed.errors.length) throw new Error(`Cannot parse ${filename}`);
  return parsed.program.body.filter(
    (statement): statement is ESTree.ImportDeclaration =>
      statement.type === "ImportDeclaration" &&
      (statement.source.value === packageName ||
        statement.source.value.startsWith(`${packageName}/`)),
  );
}

function resolveIcon(specifier: string): string {
  const name = specifier.slice(packageName.length + 1);
  if (!specifier.startsWith(`${packageName}/`) || !/^\w+Icon$/.test(name)) {
    throw new Error(`Expected a public per-icon import: ${specifier}`);
  }
  const resolved = fileURLToPath(import.meta.resolve(specifier));
  if (!existsSync(resolved)) throw new Error(`Missing icon: ${specifier}`);
  return resolved;
}

const files = sourceFiles(sourceRoot);

describe("public per-icon imports", () => {
  it("scans real source and refuses runtime imports from the root barrel", () => {
    const offenders: string[] = [];
    let runtimeImports = 0;
    for (const filename of files) {
      const source = readFileSync(filename, "utf8");
      for (const statement of iconImports(source, filename)) {
        if (statement.importKind === "type") continue;
        const specifier = statement.source.value;
        runtimeImports += 1;
        if (
          specifier === packageName ||
          statement.specifiers.length !== 1 ||
          statement.specifiers[0].type !== "ImportDefaultSpecifier"
        ) {
          offenders.push(
            `${filename}: ${source.slice(statement.start, statement.end)}`,
          );
        } else {
          resolveIcon(specifier);
        }
      }
    }
    expect(runtimeImports).toBeGreaterThan(0);
    expect(offenders).toEqual([]);
  });

  it("resolves a real public export and refuses a misspelled icon", () => {
    expect(resolveIcon(`${packageName}/ArrowDown01Icon`)).toMatch(
      /ArrowDown01Icon\.js$/,
    );
    expect(() => resolveIcon(`${packageName}/ArrowDwon01Icon`)).toThrow();
  });

  it("keeps every imported icon equal to its installed root export", async () => {
    const root = (await import(/* @vite-ignore */ packageName)) as Record<
      string,
      unknown
    >;
    const packageRoot = dirname(require.resolve(`${packageName}/package.json`));
    const esmIndex = readFileSync(
      join(packageRoot, "dist/esm/index.js"),
      "utf8",
    );
    const icons = new Set<string>();
    for (const filename of files) {
      for (const statement of iconImports(
        readFileSync(filename, "utf8"),
        filename,
      )) {
        if (statement.importKind === "type") continue;
        const specifier = statement.source.value;
        if (specifier !== packageName) icons.add(specifier);
      }
    }
    expect(icons.size).toBeGreaterThan(0);
    for (const specifier of icons) {
      const name = specifier.slice(packageName.length + 1);
      resolveIcon(specifier);
      expect(esmIndex).toContain(`from './${name}.js'`);
      const icon = (await import(/* @vite-ignore */ specifier)) as {
        default: unknown;
      };
      expect(icon.default).toEqual(root[name]);
    }
  });
});
