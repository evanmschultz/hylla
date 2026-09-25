import { readFile } from "node:fs/promises";
import { glob } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { beforeAll, describe, expect, it } from "vitest";
// Tailwind's own resolver, so the oracle is the compiler rather than a
// hand-written list of what a utility may look like.
import { __unstable__loadDesignSystem } from "tailwindcss";

const APP = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const STYLES = path.join(APP, "src/styles");

// Marker classes that emit no CSS BY DESIGN: they exist only to be targeted by
// another selector, so Tailwind resolving them to nothing is correct.
// `group`/`peer` are Tailwind's own; `is-user` is targeted by
// `group-[.is-user]:` in ai-elements/message.tsx; `not-prose` is the vendored
// ai-elements convention for opting out of a prose container.
const MARKERS = /^(?:group|peer)(?:\/[A-Za-z0-9_-]+)?$|^(?:is-user|not-prose)$/;

// A glued token cannot be distinguished from a typo or a dead theme token, and
// none of the three should exist, so the oracle ranges over all of them: every
// token in a class string must resolve to a rule. This list may only SHRINK —
// an entry is a named defect, never a permanent exemption.
const KNOWN_DEAD = [
  // No --destructive-foreground is declared in globals.css or in any theme in
  // src/modules/theme/themes, so this emits nothing and the label colour on the
  // red "Reset All" button falls through to inherited text.
  "text-destructive-foreground",
];

/** Tokens that could syntactically be a class at all. */
const TOKENISH = /^[A-Za-z0-9[\]!@#$%&*_:./>~+()'"=-]+$/;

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

let resolves: (token: string) => boolean;

beforeAll(async () => {
  const design = await __unstable__loadDesignSystem(
    await readFile(path.join(STYLES, "globals.css"), "utf8"),
    {
      base: STYLES,
      loadStylesheet,
      loadModule: async (id: string) => {
        throw new Error(`unexpected JS module in CSS: ${id}`);
      },
    },
  );

  // Classes our own stylesheets define are real even though Tailwind does not
  // know them.
  const ours = new Set<string>();
  for await (const rel of glob("**/*.css", { cwd: STYLES })) {
    const css = await readFile(path.join(STYLES, rel), "utf8");
    for (const m of css.matchAll(/\.(-?[A-Za-z_][A-Za-z0-9_-]*)/g)) {
      ours.add(m[1]);
    }
  }

  resolves = (token) =>
    MARKERS.test(token) ||
    ours.has(token) ||
    design.candidatesToCss([token])[0] !== null;
}, 60_000);

async function collectUnknownTokens() {
  const unknown = new Map<string, Set<string>>();
  let classStrings = 0;
  let tokensChecked = 0;

  for await (const rel of glob("src/**/*.{ts,tsx}", { cwd: APP })) {
    const src = await readFile(path.join(APP, rel), "utf8");
    for (const m of src.matchAll(
      /"((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'/g,
    )) {
      const tokens = (m[1] ?? m[2] ?? "").trim().split(/\s+/).filter(Boolean);
      if (!tokens.length || !tokens.every((t) => TOKENISH.test(t))) continue;
      // Treat a literal as a class string only when it already looks like one,
      // so ordinary prose and data values are not judged as utilities.
      const known = tokens.filter(resolves).length;
      if (known < 2 || known / tokens.length < 0.5) continue;

      classStrings += 1;
      tokensChecked += tokens.length;
      for (const token of tokens) {
        if (resolves(token)) continue;
        const seen = unknown.get(token) ?? new Set<string>();
        seen.add(rel);
        unknown.set(token, seen);
      }
    }
  }
  return { unknown, classStrings, tokensChecked };
}

describe("Tailwind class strings", () => {
  it("resolves the utilities it is built from", () => {
    expect(resolves("items-stretch")).toBe(true);
    expect(resolves("*:focus-visible:relative")).toBe(true);
    expect(resolves("has-[>[data-slot=button-group]]:gap-2")).toBe(true);
    expect(resolves("text-muted-foreground!")).toBe(true);
    expect(resolves("group/button-group")).toBe(true);
    expect(resolves("terax-shimmer")).toBe(true);
  });

  // The positive control. A missing space glues two valid utilities into one
  // token that matches no rule, and both halves are silently dropped; neither
  // tsc nor biome reads a class string.
  it("rejects a token glued together by a missing space", () => {
    expect(resolves("items-stretch*:focus-visible:relative")).toBe(false);
    expect(resolves("flexitems-center")).toBe(false);
    expect(resolves("totally-not-a-class")).toBe(false);
  });

  it("finds no class token in src/ that matches no rule", async () => {
    const { unknown, classStrings, tokensChecked } = await collectUnknownTokens();
    expect(classStrings).toBeGreaterThan(500);
    expect(tokensChecked).toBeGreaterThan(5_000);

    const found = [...unknown.keys()].sort();
    const detail = found
      .map((t) => `${t}  <- ${[...(unknown.get(t) ?? [])].join(", ")}`)
      .join("\n");
    expect(found, `unresolved class tokens:\n${detail}`).toEqual(
      [...KNOWN_DEAD].sort(),
    );
  }, 60_000);
});
