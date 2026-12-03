// @vitest-environment node
import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";

/**
 * A browser case saves its pictures in its own output folder
 * (`testInfo.outputPath`), inside the run's folder that the run's sweep bounds
 * (`tests/e2e-open-root.ts`), or in a folder the caller declares through the
 * environment. A relative path lands beside the code, and no run removes it.
 *
 * Two kinds of fault are seen, by their text alone:
 * - "shared folder": the text `.playwright-mcp/` anywhere.
 * - "relative shot": a `.screenshot(` call whose `path:` is a written string
 *   that starts neither with `/` nor with a `${…}` folder.
 */
type Fault = "shared folder" | "relative shot";

/** The text inside the parentheses that open at `open`. */
function argumentsAt(source: string, open: number): string {
  let depth = 1;
  let at = open;
  for (; at < source.length && depth > 0; at++) {
    if (source[at] === "(") depth++;
    else if (source[at] === ")") depth--;
  }
  return source.slice(open, at - 1);
}

/** The faults in one file's text. */
function shotFaults(source: string): Fault[] {
  const found: Fault[] = [];
  for (const _ of source.matchAll(/\.playwright-mcp\//g))
    found.push("shared folder");
  for (const call of source.matchAll(/\.\s*screenshot\s*\(/g)) {
    const args = argumentsAt(source, call.index + call[0].length);
    for (const _ of args.matchAll(/\bpath\s*:\s*["'`](?!\/|\$\{)/g))
      found.push("relative shot");
  }
  return found;
}

const TESTS = import.meta.dirname;
const SELF = path.relative(TESTS, import.meta.filename);

function sourceFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory())
      return entry.name === "node_modules" ? [] : sourceFiles(full);
    return /\.(?:[cm]?js|tsx?)$/.test(entry.name) ? [full] : [];
  });
}

it.each([
  [
    "a shot in the shared folder",
    // biome-ignore lint/suspicious/noTemplateCurlyInString: source text under test
    "await page.screenshot({ path: `.playwright-mcp/fe3-${testInfo.project.name}.png`, fullPage: true });",
    ["shared folder", "relative shot"],
  ],
  [
    "a shot beside the code",
    'await page.screenshot({ path: "board.png" });',
    ["relative shot"],
  ],
  [
    "a file written to the shared folder",
    'writeFileSync(".playwright-mcp/x.json", text);',
    ["shared folder"],
  ],
])("sees %s", (_, source, faults) => {
  expect(shotFaults(source)).toEqual(faults);
});

it.each([
  [
    "a shot in the case's own folder",
    'await page.screenshot({ path: testInfo.outputPath("fe3.png") });',
  ],
  [
    "a shot to a path held in a variable",
    "await page.screenshot({ path: file });",
  ],
  [
    "a shot to a declared folder",
    // biome-ignore lint/suspicious/noTemplateCurlyInString: source text under test
    "await page.screenshot({ path: `${dir}/${name}.png` });",
  ],
  [
    "a shot to an absolute path",
    'await page.screenshot({ path: "/x/y.png" });',
  ],
  ["a shot kept in memory", "const bytes = await page.screenshot();"],
])("passes %s", (_, source) => {
  expect(shotFaults(source)).toEqual([]);
});

it("finds no file under app/tests that saves a picture beside the code", () => {
  const found: string[] = [];
  for (const full of sourceFiles(TESTS)) {
    const file = path.relative(TESTS, full);
    if (file === SELF) continue;
    for (const fault of shotFaults(readFileSync(full, "utf8")))
      found.push(`${file} ${fault}`);
  }
  expect(found).toEqual([]);
});
