import { readdir, readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// The graph shows no native tooltip: the browser's `title` box pops up on its
// own clock and in its own place. A name goes to `aria-label`; a reason or a
// whole id is shown in words, in sight.

const HERE = path.dirname(fileURLToPath(import.meta.url));
/** The app's `src`, which `@/` names. */
const SRC = path.resolve(HERE, "../..");

/** Components whose `title` is the visible words they draw, not a tooltip. */
const TITLE_IS_WORDS: ReadonlySet<string> = new Set([
  "Fold",
  "LoadFailedBoundary",
  "LoadFailed",
]);

/** The shared components the graph draws with. A new one is read by this
 * scan too, so it must be named here. */
const SHARED = [
  "LoadFailedBoundary",
  "ui/alert",
  "ui/button",
  "ui/fold-bar",
  "ui/input",
  "ui/kbd",
  "ui/progress",
  "ui/spinner",
  "ui/switch",
  "ui/textarea",
];

/** Each `title=` attribute in `source`, with the tag it sits on. */
function titles(source: string): { tag: string; line: number }[] {
  const found: { tag: string; line: number }[] = [];
  for (const match of source.matchAll(/(?<![\w-])title=/g)) {
    const before = source.slice(0, match.index);
    const tag = /<([A-Za-z][\w.]*)[^<]*$/.exec(before)?.[1] ?? "?";
    found.push({ tag, line: before.split("\n").length });
  }
  return found;
}

/** Each title passed in an object of props: a spread object with a `title`
 * key, a spread of a variable named `title`, or `createElement`'s props. */
function propTitles(source: string): number[] {
  const patterns = [
    /\{\s*\.\.\.\s*\{[^{}]*(?<![\w$.-])title\b/g,
    /\{\s*\.\.\.\s*title\b/g,
    /createElement\(\s*[^,()]+,\s*\{[^{}]*(?<![\w$.-])title\b/g,
  ];
  return patterns.flatMap((pattern) =>
    Array.from(
      source.matchAll(pattern),
      (match) => source.slice(0, match.index).split("\n").length,
    ),
  );
}

/** Every tooltip in `source`, as `name:line <tag>`. */
function tooltipsIn(name: string, source: string): string[] {
  return [
    ...titles(source)
      .filter(({ tag }) => !TITLE_IS_WORDS.has(tag))
      .map(({ tag, line }) => `${name}:${line} <${tag}>`),
    ...propTitles(source).map((line) => `${name}:${line} props`),
  ];
}

/** The graph's own source files, in every folder under it, tests left out. */
async function graphFiles(): Promise<string[]> {
  const names = await readdir(HERE, { recursive: true });
  return names
    .filter((name) => /\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name))
    .sort();
}

/** The shared components `source` imports, as paths under `components`. */
function sharedImports(source: string): string[] {
  return Array.from(
    source.matchAll(/from\s+"@\/components\/([^"]+)"/g),
    (match) => match[1],
  );
}

/** Reads one file as text. */
type Read = (file: string) => Promise<string>;

/** The file a path under `components` names. Only a file that is not there
 * moves on to the next extension; any other failure to read fails the scan,
 * so a file it could not read never passes as clean. */
async function componentSource(
  name: string,
  read: Read = (file) => readFile(file, "utf8"),
): Promise<string> {
  for (const ext of [".tsx", ".ts"]) {
    try {
      return await read(path.join(SRC, "components", name + ext));
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    }
  }
  throw new Error(`no component file for ${name}`);
}

describe("the graph shows no title tooltip", () => {
  it("finds a title attribute where one is written", () => {
    expect(titles('<button\n  title="Pin">')).toEqual([
      { tag: "button", line: 2 },
    ]);
    expect(titles('<Fold title="More">')).toEqual([{ tag: "Fold", line: 1 }]);
    expect(titles('<h2 data-panel-title="">')).toEqual([]);
  });

  it("finds a title passed in an object of props", () => {
    expect(propTitles("<button {...{ title: name }} />")).toEqual([1]);
    expect(propTitles("<button\n  {...{ title }} />")).toEqual([2]);
    expect(propTitles("<button {...title} />")).toEqual([1]);
    expect(
      propTitles('React.createElement("div", { ref, title: why })'),
    ).toEqual([1]);
    // A failure's title is words the page draws, not a prop.
    expect(propTitles('return { title: "Search failed" };')).toEqual([]);
    expect(propTitles("<AlertTitle>{error.title}</AlertTitle>")).toEqual([]);
    expect(propTitles('<div {...{ "data-title": 1 }} />')).toEqual([]);
    // A value read from an object, not a prop named title.
    expect(propTitles("<div {...{ x: a.title }} />")).toEqual([]);
    expect(propTitles("createElement(Row, { x: a.title })")).toEqual([]);
  });

  it("has no title in any of its own files, in any folder", async () => {
    const files = await graphFiles();
    expect(files).toEqual(expect.arrayContaining(["GraphBar.tsx", "stage.ts"]));
    const tooltips: string[] = [];
    for (const name of files) {
      const source = await readFile(path.join(HERE, name), "utf8");
      tooltips.push(...tooltipsIn(name, source));
    }
    expect(tooltips).toEqual([]);
  });

  it("draws only with shared components that add no title", async () => {
    const imported = new Set<string>();
    for (const name of await graphFiles()) {
      const source = await readFile(path.join(HERE, name), "utf8");
      for (const shared of sharedImports(source)) imported.add(shared);
    }
    expect([...imported].sort()).toEqual(SHARED);
    const tooltips: string[] = [];
    for (const name of SHARED)
      tooltips.push(...tooltipsIn(name, await componentSource(name)));
    expect(tooltips).toEqual([]);
  });

  it("fails on a file that cannot be read, not counting it as missing", async () => {
    const denied = Object.assign(new Error("EACCES: permission denied"), {
      code: "EACCES",
    });
    await expect(
      componentSource("ui/button", () => Promise.reject(denied)),
    ).rejects.toBe(denied);
    const missing = Object.assign(new Error("ENOENT: no such file"), {
      code: "ENOENT",
    });
    await expect(
      componentSource("ui/button", () => Promise.reject(missing)),
    ).rejects.toThrow("no component file for ui/button");
  });

  it("does not draw with the fold toggle, which shows its name on hover", async () => {
    const toggle = await componentSource("ui/fold-toggle");
    expect(tooltipsIn("ui/fold-toggle", toggle)).not.toEqual([]);
    expect(SHARED).not.toContain("ui/fold-toggle");
  });
});
