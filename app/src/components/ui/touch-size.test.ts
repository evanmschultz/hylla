import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

/**
 * A TOUCH-SIZE CONTROL TAKES ITS SIZE FROM ONE PLACE: `--touch-target` in
 * `globals.css`, read by the shared `Button`'s `touch` and `icon-touch`
 * sizes. A button given its own 44 px in a class string keeps that size when
 * the variable moves, which is how two key sizes came to exist.
 *
 * This reads the SOURCE, because the property is about what a component
 * writes, not what a browser lays out. It ranges over every `.tsx` under
 * `src` outside `components/ui`, so a new file is covered without a line
 * here.
 *
 * WHAT IT SEES: a size class in a button's own tag, and one reached through a
 * `const` named in that tag's `className`. WHAT IT DOES NOT: a class built
 * further away than that (a prop, an import, a helper's return). That set is
 * not enumerable by reading text.
 */

const SRC = path.resolve(import.meta.dirname, "../..");

/** Tags that render the shared button. */
const BUTTON_TAGS = ["Button", "AlertDialogAction", "AlertDialogCancel"];

/** A height or square size written by hand where the touch size belongs. */
const HAND_SIZED =
  /(?<![\w-])(?:min-)?(?:h|size)-11(?![\w-])|(?:h|size)-\(--key|(?:min-)?h-\[44px\]/;

function filesUnder(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) out.push(...filesUnder(full));
    else if (entry.name.endsWith(".tsx") && !entry.name.includes(".test."))
      out.push(full);
  }
  return out;
}

/** Each opening tag of a shared button in `source`, whole. */
export function buttonTags(source: string): string[] {
  const tags: string[] = [];
  const open = new RegExp(`<(?:${BUTTON_TAGS.join("|")})(?=[\\s>/])`, "g");
  for (const match of source.matchAll(open)) {
    let depth = 0;
    let quote: string | null = null;
    let i = match.index + match[0].length;
    for (; i < source.length; i += 1) {
      const c = source[i];
      if (quote !== null) {
        if (c === "\\") i += 1;
        else if (c === quote) quote = null;
      } else if (c === '"' || c === "'" || c === "`") quote = c;
      else if (c === "{") depth += 1;
      else if (c === "}") depth -= 1;
      else if (c === ">" && depth === 0) break;
    }
    tags.push(source.slice(match.index, i + 1));
  }
  return tags;
}

/** Every button in `source` that sizes itself by hand, as `tag: class`. */
export function handSized(source: string): string[] {
  const found: string[] = [];
  for (const tag of buttonTags(source)) {
    const own = HAND_SIZED.exec(tag);
    if (own !== null) {
      found.push(`${tag.split(/\s/)[0]}: ${own[0]}`);
      continue;
    }
    const expr = /className=\{([^]*?)\}\s*(?=[\w/>-])/.exec(tag)?.[1] ?? "";
    for (const name of new Set(expr.match(/\b[A-Za-z_$][\w$]*\b/g) ?? [])) {
      const init = new RegExp(
        `(?:const|let)\\s+${name.replace(/\$/g, "\\$")}\\s*=([^;]*);`,
      ).exec(source)?.[1];
      const via = init === undefined ? null : HAND_SIZED.exec(init);
      if (via !== null) {
        found.push(`${tag.split(/\s/)[0]}: ${via[0]} via ${name}`);
        break;
      }
    }
  }
  return found;
}

describe("the instrument sees what it is for", () => {
  it("flags a size written in the tag, in a template, and through a const", () => {
    expect(handSized('<Button className="h-11 px-3">x</Button>')).toEqual([
      "<Button: h-11",
    ]);
    expect(
      handSized('<Button size="icon" className="size-11 shrink-0" />'),
    ).toEqual(["<Button: size-11"]);
    expect(
      // biome-ignore lint/suspicious/noTemplateCurlyInString: source text under test
      handSized("<Button className={`${on ? 'a' : 'b'} min-h-11`} />"),
    ).toEqual(["<Button: min-h-11"]);
    expect(
      handSized(
        'const KEY = "h-(--key,2.75rem) font-mono";\n<Button className={KEY} />',
      ),
    ).toEqual(["<Button: h-(--key via KEY"]);
    expect(
      handSized(
        'const target = cn("text-xs", phone ? "h-11 min-w-11" : "h-8");\n<Button className={cn(target, "x")} />',
      ),
    ).toEqual(["<Button: h-11 via target"]);
    expect(
      handSized(
        '<AlertDialogCancel className="min-h-[44px]">x</AlertDialogCancel>',
      ),
    ).toEqual(["<AlertDialogCancel: min-h-[44px]"]);
  });

  it("leaves alone what is not a shared button, and a button sized by variant", () => {
    expect(
      handSized('<div className="h-11"><Button size="touch" /></div>'),
    ).toEqual([]);
    expect(handSized('<button className="h-11" />')).toEqual([]);
    expect(handSized('<Button className="h-110 size-112" />')).toEqual([]);
    expect(handSized('<ButtonGroup className="h-11" />')).toEqual([]);
  });
});

describe("touch-size controls", () => {
  it("no shared button outside components/ui sizes itself by hand", () => {
    const files = filesUnder(SRC).filter(
      (f) => !f.includes(`${path.sep}components${path.sep}ui${path.sep}`),
    );
    // The scan would pass over nothing if the tree moved.
    expect(files.length).toBeGreaterThan(100);
    const offenders = files.flatMap((file) =>
      handSized(readFileSync(file, "utf8")).map(
        (what) => `${path.relative(SRC, file)} ${what}`,
      ),
    );
    expect(offenders).toEqual([]);
  });

  it("the shared button's touch sizes read the one variable", () => {
    const button = readFileSync(
      path.join(SRC, "components/ui/button.tsx"),
      "utf8",
    );
    expect(button).toMatch(
      /touch:\s*"h-\(--touch-target\) min-w-\(--touch-target\)/,
    );
    expect(button).toMatch(/"icon-touch":\s*"size-\(--touch-target\)"/);
    const globals = readFileSync(path.join(SRC, "styles/globals.css"), "utf8");
    expect(globals.match(/--touch-target:/g)).toHaveLength(1);
  });
});
