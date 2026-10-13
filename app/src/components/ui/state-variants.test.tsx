// @vitest-environment jsdom

import { cleanup, render } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { loadAppDesign } from "@/styles/tailwindDesign";
import { Checkbox } from "./checkbox";
import { RadioGroup, RadioGroupItem } from "./radio-group";
import { Switch } from "./switch";

afterEach(cleanup);

// A state variant aimed at an attribute Radix never renders is a valid
// utility, so tsc, biome and the class-string oracle all pass it while the
// control paints the same on and off. The oracle here is the compiled
// selector run against the element Radix actually rendered.

let compile: (token: string) => string | null;

beforeAll(async () => {
  const design = await loadAppDesign();
  compile = (token) => design.candidatesToCss([token])[0];
}, 60_000);

function splitTopLevel(list: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < list.length; i++) {
    const c = list[i];
    if (c === "(" || c === "[") depth++;
    else if (c === ")" || c === "]") depth--;
    else if (c === "," && depth === 0) {
      out.push(list.slice(start, i).trim());
      start = i + 1;
    }
  }
  out.push(list.slice(start).trim());
  return out;
}

/** The token's own rule, nesting flattened, with its class swapped for `*`. */
function selectorsOf(token: string): string[] {
  const rule = compile(token);
  if (rule === null) throw new Error(`${token} compiles to nothing`);
  const stack: string[][] = [];
  let leaf: string[] = [];
  for (const raw of rule.split("\n")) {
    const line = raw.trim();
    if (line.endsWith("{")) {
      if (stack.length === 0) {
        if (line.startsWith("@")) break;
        stack.push(["*"]);
        continue;
      }
      const parent = stack[stack.length - 1];
      const parts = splitTopLevel(line.slice(0, -1).trim());
      stack.push(
        parent.flatMap((p) =>
          parts.map((s) =>
            s.includes("&") ? s.split("&").join(p) : `${p} ${s}`,
          ),
        ),
      );
    } else if (line === "}") {
      stack.pop();
      if (stack.length === 0) break;
    } else if (line.endsWith(";") && stack.length > 0) {
      leaf = stack[stack.length - 1];
    }
  }
  if (leaf.length === 0) throw new Error(`${token}: no rule body in\n${rule}`);
  return leaf;
}

const selects = (el: Element, token: string) =>
  selectorsOf(token).some((s) => el.matches(s));

function stateTokens(el: Element) {
  const tokens = [...el.classList];
  const variant = (t: string) => t.slice(0, t.lastIndexOf(":"));
  return {
    on: tokens.filter(
      (t) => /checked/.test(variant(t)) && !/unchecked/.test(variant(t)),
    ),
    off: tokens.filter((t) => /unchecked/.test(variant(t))),
  };
}

/** Every on-style lands on `checked` only, every off-style on `unchecked` only. */
function expectStatePaint(label: string, checked: Element, unchecked: Element) {
  expect(checked.getAttribute("data-state")).toBe("checked");
  expect(unchecked.getAttribute("data-state")).toBe("unchecked");
  const { on, off } = stateTokens(checked);
  expect(on.length, `${label}: no on-styles`).toBeGreaterThan(0);
  const wrong = [
    ...on.filter((t) => !selects(checked, t) || selects(unchecked, t)),
    ...off.filter((t) => !selects(unchecked, t) || selects(checked, t)),
  ];
  expect(wrong, `${label}: styles that miss their state`).toEqual([]);
  return on.length + off.length;
}

// Inside `.dark`, so the dark-only state styles are judged too.
const inDark = (node: ReactNode) =>
  render(<div className="dark">{node}</div>).container;

function slot(c: HTMLElement, name: string) {
  const el = c.querySelector(`[data-slot="${name}"]`);
  if (!el) throw new Error(`${name} not rendered`);
  return el;
}

describe("on and off styles select what Radix renders", () => {
  it("can tell a selector that misses the element", () => {
    const sw = slot(
      inDark(<Switch checked onCheckedChange={() => {}} />),
      "switch",
    );
    expect(selects(sw, "data-[checked]:bg-primary")).toBe(false);
    expect(selects(sw, "data-[state=unchecked]:bg-primary")).toBe(false);
    expect(selects(sw, "data-[state=checked]:bg-primary")).toBe(true);
  });

  it("paints a switch's track and thumb differently on and off", () => {
    const on = inDark(<Switch checked onCheckedChange={() => {}} />);
    const off = inDark(<Switch checked={false} onCheckedChange={() => {}} />);
    expect(
      expectStatePaint("track", slot(on, "switch"), slot(off, "switch")),
    ).toBeGreaterThanOrEqual(4);
    expect(
      expectStatePaint(
        "thumb",
        slot(on, "switch-thumb"),
        slot(off, "switch-thumb"),
      ),
    ).toBeGreaterThanOrEqual(4);
  });

  // On must read as on at a glance in both themes: a filled accent track and a
  // light knob. A dark knob on the accent reads as off.
  it("paints on as an accent track with a light knob, in light and dark", () => {
    const painted = (wrap: string, checked: boolean) => {
      const c = render(
        <div className={wrap}>
          <Switch checked={checked} onCheckedChange={() => {}} />
        </div>,
      ).container;
      const lands = (el: Element) =>
        [...el.classList].filter(
          (t) =>
            /^bg-(?!clip-)/.test(t.slice(t.lastIndexOf(":") + 1)) &&
            selects(el, t),
        );
      return {
        track: lands(slot(c, "switch")),
        thumb: lands(slot(c, "switch-thumb")),
      };
    };
    const on = {
      track: ["data-checked:bg-primary"],
      thumb: ["data-checked:bg-white"],
    };

    expect({
      lightOn: painted("", true),
      darkOn: painted("dark", true),
      lightOff: painted("", false).thumb.includes("data-checked:bg-white"),
      darkOff: painted("dark", false).thumb.includes("data-checked:bg-white"),
    }).toEqual({ lightOn: on, darkOn: on, lightOff: false, darkOff: false });
  });

  // A box that cannot be pressed must look it, ticked or not, in both themes:
  // a dashed edge is a shape cue no colour or theme can hide, and no fade
  // takes the edge below what can be seen.
  it("draws a disabled checkbox differently from an enabled one, ticked or not", () => {
    const landing = (el: Element) =>
      [...el.classList].filter((t) => compile(t) !== null && selects(el, t));
    const declares = (tokens: string[], css: RegExp) =>
      tokens.filter((t) => css.test(compile(t) ?? ""));
    /** The landing tokens setting `prop` whose variants hold every other's. */
    const winner = (tokens: string[], prop: RegExp) => {
      const setting = declares(tokens, prop);
      const vars = (t: string) => new Set(t.split(":").slice(0, -1));
      return setting.filter((t) =>
        setting.every(
          (o) =>
            o === t ||
            ([...vars(o)].every((v) => vars(t).has(v)) &&
              vars(t).size > vars(o).size),
        ),
      );
    };
    const box = (wrap: string, checked: boolean, disabled: boolean) =>
      slot(
        render(
          <div className={wrap}>
            <Checkbox checked={checked} disabled={disabled} />
          </div>,
        ).container,
        "checkbox",
      );
    const DASHED = /border-style:\s*dashed/;
    const FADE = /opacity:\s*0?\.\d|opacity:\s*\d+%/;
    const seen: Record<string, unknown> = {};
    for (const wrap of ["", "dark"]) {
      for (const checked of [false, true]) {
        const on = landing(box(wrap, checked, false));
        const off = landing(box(wrap, checked, true));
        const key = `${wrap || "light"} ${checked ? "ticked" : "unticked"}`;
        seen[key] = {
          enabledDashed: declares(on, DASHED).length > 0,
          disabledDashed: declares(off, DASHED).length > 0,
          disabledFaded: declares(off, FADE),
          ...(checked
            ? {
                fill: winner(off, /background-color:/),
                tick: winner(off, /(^|[^-])color:/),
                edge: winner(off, /border-color:/),
              }
            : {}),
        };
      }
    }
    const plain = {
      enabledDashed: false,
      disabledDashed: true,
      disabledFaded: [],
    };
    const ticked = {
      ...plain,
      fill: ["disabled:data-[state=checked]:bg-muted"],
      tick: ["disabled:data-[state=checked]:text-muted-foreground"],
      edge: ["disabled:data-[state=checked]:border-muted-foreground"],
    };
    expect(seen).toEqual({
      "light unticked": plain,
      "light ticked": ticked,
      "dark unticked": plain,
      "dark ticked": ticked,
    });
  });

  it("paints the chosen radio differently from the others", () => {
    const c = inDark(
      <RadioGroup value="a">
        <RadioGroupItem value="a" />
        <RadioGroupItem value="b" />
      </RadioGroup>,
    );
    const [chosen, other] = c.querySelectorAll(
      '[data-slot="radio-group-item"]',
    );
    expect(expectStatePaint("radio", chosen, other)).toBeGreaterThanOrEqual(2);
  });
});
