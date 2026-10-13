import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { buttonVariants } from "@/components/ui/button";
import { CHECKBOX } from "@/components/ui/checkbox";
import { COUNT_BUBBLE } from "@/components/ui/count-bubble";
import { NEW_DOT } from "@/components/ui/new-dot";
import { tabsTriggerClasses } from "@/components/ui/tabs";
import {
  ARCHIVED_EMPTY_TEXT,
  ARCHIVED_LANE_FILL,
} from "@/features/kanban/archivedLaneTone";
import { cn } from "@/lib/utils";
import { afterAll, describe, expect, it } from "vitest";
import { newDotFill, readableAccent } from "../readableAccent";
import type { ThemeColors } from "../types";
import { listBuiltinThemes } from "./index";

// WCAG 2.2 SC 1.4.3 AA for body-size text. Muted text carries hints, shortcuts
// and secondary labels, which are small, so the large-text 3:1 floor never applies.
const AA_BODY = 4.5;
// WCAG 2.2 SC 1.4.11: a graphic that carries meaning, against what it sits on.
const NON_TEXT = 3;

/** Every dot measured, written to the file HYLLA_DOT_TABLE names, for the record. */
const DOT_TABLE: {
  id: string;
  primary: string;
  card: string;
  fill: string;
  r: number;
}[] = [];

/** Every empty-Archived-lane pair measured, written where HYLLA_ARCHIVED_TABLE names. */
const ARCHIVED_TABLE: {
  id: string;
  surface: string;
  words: string;
  lane: string;
  r: number;
}[] = [];

/**
 * Measured with the dot drawing each theme's accent as written: only
 * Everforest light's green, #8da101 on its bar #f4f0d9, is under 3:1 (2.53).
 */
const DOT_NUDGED_EXPECTED: string[] = ["everforest light"];

// Every surface muted text is drawn on somewhere in the app: page, muted chips
// and Kbd, sidebars, hovered rows, cards and popovers (the command palette).
const SURFACES = [
  "background",
  "muted",
  "sidebar",
  "accent",
  "sidebarAccent",
  "card",
  "popover",
] as const satisfies readonly (keyof ThemeColors)[];

function channel(v: number): number {
  const c = v / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function luminance(hex: string): number {
  const m = /^#([0-9a-f]{6})$/i.exec(hex);
  // A non-hex value would be skipped silently by any fallback, so refuse it.
  if (!m) throw new Error(`contrast check reads #rrggbb only, got ${hex}`);
  const n = Number.parseInt(m[1], 16);
  return (
    0.2126 * channel((n >> 16) & 0xff) +
    0.7152 * channel((n >> 8) & 0xff) +
    0.0722 * channel(n & 0xff)
  );
}

/** OKLCH to #rrggbb through OKLab, clipped to sRGB as a browser draws it. */
function oklchHex(css: string): string {
  const m = /^oklch\(([\d.]+) ([\d.]+) ([\d.]+)\)$/.exec(css.trim());
  if (!m) throw new Error(`contrast check reads oklch(L C H) only, got ${css}`);
  const [L, C, H] = m.slice(1).map(Number);
  const a = C * Math.cos((H * Math.PI) / 180);
  const b = C * Math.sin((H * Math.PI) / 180);
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const mm = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const linear = [
    4.0767416621 * l - 3.3077115913 * mm + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * mm - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * mm + 1.707614701 * s,
  ];
  return `#${linear
    .map((x) => {
      const c = Math.min(1, Math.max(0, x));
      const e = c <= 0.0031308 ? c * 12.92 : 1.055 * c ** (1 / 2.4) - 0.055;
      return Math.round(e * 255)
        .toString(16)
        .padStart(2, "0");
    })
    .join("")}`;
}

/** `top` at `alpha` drawn over an opaque `under`, per sRGB channel as a browser composites. */
function over(top: string, alpha: number, under: string): string {
  const rgb = (hex: string) => {
    const n = Number.parseInt(hex.slice(1), 16);
    return [(n >> 16) & 0xff, (n >> 8) & 0xff, n & 0xff];
  };
  const [t, u] = [rgb(top), rgb(under)];
  return `#${t
    .map((c, i) =>
      Math.round(alpha * c + (1 - alpha) * u[i])
        .toString(16)
        .padStart(2, "0"),
    )
    .join("")}`;
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

type Mode = "light" | "dark";

/** The variants a theme mode turns on: `dark:` classes apply in dark only. */
function modeVariants(mode: Mode): string[] {
  return mode === "dark" ? ["dark"] : [];
}

/** One theme colour at an alpha, from a class like `bg-destructive/30`. */
type Paint = { key: string; alpha: number };

const COLOUR_CLASS = /^(bg|text|border)-([a-z-]+?)(?:\/(\d+))?$/;

/**
 * The fill, label and border colour a class list draws when exactly the
 * variants in `on` hold, as the stylesheet resolves them: a class applies
 * when EVERY variant it carries is on, and one carrying more of them beats
 * one carrying fewer. A class with any other variant (`focus-visible:`,
 * `aria-invalid:`, a group variant) does not apply to the state asked about.
 */
function resolveColours(
  classes: readonly string[],
  on: ReadonlySet<string>,
  colors: ThemeColors,
): { bg?: Paint; text?: Paint; border?: Paint } {
  const best: Record<string, { paint: Paint; weight: number }> = {};
  for (const c of classes) {
    const parts = c.split(":");
    const utility = parts.pop() ?? "";
    if (!parts.every((v) => on.has(v))) continue;
    const m = COLOUR_CLASS.exec(utility);
    if (!m) continue;
    const key = m[2].replace(/-([a-z])/g, (_, x: string) => x.toUpperCase());
    if (m[2] !== "transparent" && !(key in colors)) continue;
    const paint = { key, alpha: m[3] ? Number(m[3]) / 100 : 1 };
    const held = best[m[1]];
    if (held === undefined || parts.length >= held.weight) {
      best[m[1]] = { paint, weight: parts.length };
    }
  }
  return {
    bg: best.bg?.paint,
    text: best.text?.paint,
    border: best.border?.paint,
  };
}

/** A paint as drawn over `under` (opaque); a paint with no `under` must be opaque. */
function paint(p: Paint, colors: ThemeColors, under?: string): string {
  if (p.key === "transparent") {
    if (under === undefined) throw new Error("transparent over nothing");
    return under;
  }
  const hex = colors[p.key as keyof ThemeColors] ?? "";
  if (p.alpha === 1) return hex;
  if (under === undefined) throw new Error(`${p.key}/${p.alpha} over nothing`);
  return over(hex, p.alpha, under);
}

describe("the class resolver the button and tab checks read", () => {
  const colors = {
    destructive: "#ff0000",
    destructiveForeground: "#ffffff",
  } as unknown as ThemeColors;
  const classes = [
    "bg-destructive",
    "text-destructive-foreground",
    "dark:text-destructive",
    "hover:bg-destructive/90",
    "dark:hover:bg-transparent",
    "focus-visible:bg-transparent",
  ];

  it("applies a dark: class in dark and never in light", () => {
    expect(resolveColours(classes, new Set(), colors).text?.key).toBe(
      "destructiveForeground",
    );
    expect(resolveColours(classes, new Set(["dark"]), colors).text?.key).toBe(
      "destructive",
    );
  });

  it("stacks dark: and hover: in either order, and ignores other states", () => {
    const on = new Set(["dark", "hover"]);
    expect(resolveColours(classes, on, colors).bg?.key).toBe("transparent");
    expect(
      resolveColours(
        ["bg-destructive", "hover:dark:bg-transparent"],
        on,
        colors,
      ).bg?.key,
    ).toBe("transparent");
    expect(resolveColours(classes, new Set(["hover"]), colors).bg).toEqual({
      key: "destructive",
      alpha: 0.9,
    });
  });
});

describe("shipped theme contrast", () => {
  it("measures a known pair", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#767676", "#ffffff")).toBeCloseTo(4.54, 2);
    // The stylesheet's own two reds, cross-checked by a separate conversion.
    expect(oklchHex("oklch(0.577 0.245 27.325)")).toBe("#e7000b");
    expect(oklchHex("oklch(0.704 0.191 22.216)")).toBe("#ff6467");
  });

  // A theme with no colours (Terax) draws the stylesheet defaults, which the
  // registry cases below never see.
  const GLOBALS = readFileSync(
    path.resolve(
      path.dirname(fileURLToPath(import.meta.url)),
      "../../../styles/globals.css",
    ),
    "utf8",
  );
  it.each([
    ":root",
    ".dark",
  ])("stylesheet default %s: destructive label clears AA on destructive", (selector) => {
    const block = GLOBALS.split(`\n${selector} {`)[1]?.split("\n}")[0] ?? "";
    const token = (name: string) =>
      new RegExp(`--${name}:\\s*([^;]+);`).exec(block)?.[1] ?? "";
    const r = contrast(
      oklchHex(token("destructive-foreground")),
      oklchHex(token("destructive")),
    );
    expect(r >= AA_BODY, `${selector} ${r.toFixed(2)}:1`).toBe(true);
  });

  it.each([
    ":root",
    ".dark",
  ])("stylesheet default %s: a count bubble's number clears AA on the accent", (selector) => {
    const block = GLOBALS.split(`\n${selector} {`)[1]?.split("\n}")[0] ?? "";
    const token = (name: string) =>
      new RegExp(`--${name}:\\s*([^;]+);`).exec(block)?.[1] ?? "";
    const r = contrast(
      oklchHex(token("primary-foreground")),
      oklchHex(token("primary")),
    );
    expect(r >= AA_BODY, `${selector} ${r.toFixed(2)}:1`).toBe(true);
  });

  const cases = listBuiltinThemes().flatMap((theme) =>
    (["light", "dark"] as const).flatMap((mode) => {
      const colors = theme.variants[mode]?.colors;
      return colors ? [{ id: `${theme.id} ${mode}`, mode, colors }] : [];
    }),
  );

  /**
   * An unticked checkbox is seen only by its edge, which must stand out from
   * whatever it sits on at 3:1 (WCAG 1.4.11): read off the class string the
   * shared `Checkbox` renders, in the stylesheet defaults and every theme.
   */
  function uncheckedEdge(colors: ThemeColors, mode: Mode): string[] {
    const { border } = resolveColours(
      CHECKBOX.split(/\s+/),
      new Set(modeVariants(mode)),
      colors,
    );
    if (border === undefined || border.key === "transparent")
      return ["no visible edge"];
    return SURFACES.flatMap((s) => {
      const surface = colors[s];
      if (!surface) return [];
      const edge = paint(border, colors, surface);
      const r = contrast(edge, surface);
      return r < NON_TEXT
        ? [`${s}: ${edge} on ${surface} ${r.toFixed(2)}:1`]
        : [];
    });
  }

  it.each([
    [":root", "light"],
    [".dark", "dark"],
  ] as const)("stylesheet default %s: an unticked checkbox's edge clears 3:1", (selector, mode) => {
    const block = GLOBALS.split(`\n${selector} {`)[1]?.split("\n}")[0] ?? "";
    const token = (name: string) =>
      new RegExp(`--${name}:\\s*([^;]+);`).exec(block)?.[1] ?? "";
    const kebab = (k: string) =>
      k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);
    const colors = Object.fromEntries(
      [...SURFACES, "mutedForeground", "input", "border"].map((k) => [
        k,
        token(kebab(k)).includes("/") ? "" : oklchHex(token(kebab(k))),
      ]),
    ) as unknown as ThemeColors;
    expect(uncheckedEdge(colors, mode)).toEqual([]);
  });

  it.each(
    cases,
  )("$id: an unticked checkbox's edge clears 3:1 on every surface", ({
    mode,
    colors,
  }) => {
    expect(uncheckedEdge(colors, mode)).toEqual([]);
  });

  /**
   * What the empty Archived lane says, in its own text colour over the lane's
   * see-through fill, drawn over the surfaces a board sits on: the page (the
   * phone, a view beside the tabs) and the sidebar. Read off the class
   * strings the lane renders. Small text, so the AA body floor.
   */
  function archivedNote(id: string, colors: ThemeColors, mode: Mode): string[] {
    const on = new Set(modeVariants(mode));
    const { bg } = resolveColours(ARCHIVED_LANE_FILL.split(/\s+/), on, colors);
    const { text } = resolveColours(
      ARCHIVED_EMPTY_TEXT.split(/\s+/),
      on,
      colors,
    );
    if (bg === undefined || text === undefined) return ["no fill or no text"];
    return (["background", "sidebar"] as const).flatMap((s) => {
      const surface = colors[s];
      if (!surface) return [];
      const lane = paint(bg, colors, surface);
      const words = paint(text, colors, lane);
      const r = contrast(words, lane);
      ARCHIVED_TABLE.push({ id, surface: s, words, lane, r });
      return r < AA_BODY ? [`${s}: ${words} on ${lane} ${r.toFixed(2)}:1`] : [];
    });
  }

  it.each([
    [":root", "light"],
    [".dark", "dark"],
  ] as const)("stylesheet default %s: the empty Archived lane's words clear AA", (selector, mode) => {
    const block = GLOBALS.split(`\n${selector} {`)[1]?.split("\n}")[0] ?? "";
    const token = (name: string) =>
      new RegExp(`--${name}:\\s*([^;]+);`).exec(block)?.[1] ?? "";
    const kebab = (k: string) =>
      k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);
    const colors = Object.fromEntries(
      ["background", "sidebar", "muted", "mutedForeground"].map((k) => [
        k,
        oklchHex(token(kebab(k))),
      ]),
    ) as unknown as ThemeColors;
    expect(archivedNote(`stylesheet ${mode}`, colors, mode)).toEqual([]);
  });

  it.each(cases)("$id: the empty Archived lane's words clear AA", ({
    id,
    mode,
    colors,
  }) => {
    expect(archivedNote(id, colors, mode)).toEqual([]);
  });

  it("covers every shipped theme that declares colours", () => {
    expect(cases.length).toBeGreaterThanOrEqual(20);
  });

  // Body text and muted text are both drawn on every surface above; the
  // sidebar's own text only on the sidebar's surfaces.
  const PAIRS = [
    ["foreground", SURFACES],
    ["mutedForeground", SURFACES],
    ["sidebarForeground", ["sidebar", "sidebarAccent"]],
  ] as const satisfies readonly (readonly [
    keyof ThemeColors,
    readonly (keyof ThemeColors)[],
  ])[];

  it.each(cases)("$id: text clears AA on every surface", ({ colors }) => {
    const failures = PAIRS.flatMap(([key, surfaces]) => {
      const fg = colors[key];
      // Absent, the app default would be drawn on this theme's surfaces,
      // which nobody measured — so a theme with colours declares its own.
      if (!fg) return [`${key} not declared`];
      return surfaces.flatMap((s) => {
        const bg = colors[s];
        if (!bg) return [];
        const r = contrast(fg, bg);
        return r < AA_BODY
          ? [`${key} ${fg} on ${s} ${bg} ${r.toFixed(2)}:1`]
          : [];
      });
    });
    expect(failures).toEqual([]);
  });

  // The label on a destructive button. Undeclared, it falls through to
  // inherited text, which nobody measured against red.
  it.each(cases)("$id: destructive label clears AA on destructive", ({
    colors,
  }) => {
    const { destructive, destructiveForeground } = colors;
    expect([destructive, destructiveForeground]).not.toContain(undefined);
    const r = contrast(destructiveForeground ?? "", destructive ?? "");
    expect(
      r >= AA_BODY,
      `${destructiveForeground} on ${destructive} ${r.toFixed(2)}:1`,
    ).toBe(true);
  });

  /**
   * THE DESTRUCTIVE BUTTON, read off the class string `Button` really renders
   * and measured in every theme, at rest and hovered. Every Delete, Revoke and
   * Remove draws this pair, so a variant that paints red TEXT on the page
   * inherits the text debt below in every one of those themes.
   *
   * A fill with an alpha is composited over every surface the button may sit
   * on, the way the browser draws `color-mix(in oklab, <c> N%, transparent)`.
   */
  it.each(
    cases,
  )("$id: the destructive button's label clears AA at rest and hovered", ({
    mode,
    colors,
  }) => {
    const classes = cn(buttonVariants({ variant: "destructive" })).split(/\s+/);
    const failures = (["rest", "hover"] as const).flatMap((state) => {
      const on = new Set([
        ...modeVariants(mode),
        ...(state === "hover" ? ["hover"] : []),
      ]);
      const { text, bg: fill } = resolveColours(classes, on, colors);
      if (text === undefined) return [`${state}: no label colour`];
      const fg = paint(text, colors);
      return SURFACES.flatMap((s) => {
        const surface = colors[s];
        if (!surface) return [];
        const bg = fill === undefined ? surface : paint(fill, colors, surface);
        const r = contrast(fg, bg);
        return r < AA_BODY
          ? [`${state} on ${s}: ${fg} on ${bg} ${r.toFixed(2)}:1`]
          : [];
      });
    });
    expect(failures).toEqual([]);
  });

  /**
   * A DISABLED BUTTON is still read: its label is what says what it would do.
   * Read off the class string `Button` renders, every variant, in every theme,
   * on every surface. A fade is drawn as the browser draws `opacity`: the
   * whole button, label and fill, composited over the surface.
   */
  it.each(cases)("$id: a disabled button's label clears AA in every variant", ({
    mode,
    colors,
  }) => {
    const on = new Set([...modeVariants(mode), "disabled"]);
    const failures = (
      [
        "default",
        "outline",
        "secondary",
        "ghost",
        "destructive",
        "link",
      ] as const
    ).flatMap((variant) => {
      const classes = cn(buttonVariants({ variant })).split(/\s+/);
      const fade = classes
        .filter((c) => {
          const parts = c.split(":");
          const utility = parts.pop() ?? "";
          return /^opacity-\d+$/.test(utility) && parts.every((v) => on.has(v));
        })
        .map((c) => Number(c.split("-").pop()) / 100);
      const alpha = fade.length === 0 ? 1 : Math.min(...fade);
      const { text, bg: fill } = resolveColours(classes, on, colors);
      // An arbitrary label colour is not read here, so it is not measured.
      if (text === undefined) return [`${variant}: no label colour read`];
      return SURFACES.flatMap((s) => {
        const surface = colors[s];
        if (!surface) return [];
        const bg = fill === undefined ? surface : paint(fill, colors, surface);
        const drawnBg = over(bg, alpha, surface);
        const drawnFg = over(paint(text, colors, bg), alpha, surface);
        const r = contrast(drawnFg, drawnBg);
        return r < AA_BODY
          ? [`${variant} on ${s}: ${drawnFg} on ${drawnBg} ${r.toFixed(2)}:1`]
          : [];
      });
    });
    expect(failures).toEqual([]);
  });

  /**
   * The open settings tab is marked by its border, which must stand out from
   * the strip at 3:1 (WCAG 1.4.11) in every theme. The strip is the settings
   * header's stack (`SettingsApp.tsx`): `bg-muted/40` on `bg-card/60` on
   * `bg-background`. The open tab's fill is drawn over the strip and its
   * border over that fill.
   */
  it.each(
    cases,
  )("$id: the open tab's border stands out from the strip at 3:1", ({
    mode,
    colors,
  }) => {
    const { muted, card, background } = colors;
    // Absent, the strip would be measured from nothing and pass or fail at random.
    if (!muted || !card || !background) {
      throw new Error("the strip needs muted, card and background declared");
    }
    const strip = over(muted, 0.4, over(card, 0.6, background));
    const on = new Set([...modeVariants(mode), "data-active"]);
    const classes = cn(...tabsTriggerClasses).split(/\s+/);
    const { bg, border } = resolveColours(classes, on, colors);
    expect(border, "the open tab draws a border").toBeDefined();
    const fill = bg === undefined ? strip : paint(bg, colors, strip);
    const edge = paint(
      border ?? { key: "transparent", alpha: 0 },
      colors,
      fill,
    );
    const r = contrast(edge, strip);
    expect(
      r,
      `${edge} on strip ${strip} ${r.toFixed(2)}:1`,
    ).toBeGreaterThanOrEqual(3);
  });

  /**
   * Destructive is TEXT as well as a fill: every error line is drawn in it,
   * straight on the surface.
   *
   * MEASURED DEBT, pinned rather than hidden: these variants' red clears AA on
   * none or only some of their surfaces. Fixing one means choosing a new red
   * for that palette, which is a design call. The list may only SHRINK — a
   * variant that now passes fails here until it is removed, and a variant not
   * listed must pass outright.
   */
  const DESTRUCTIVE_TEXT_DEBT = new Set([
    "catppuccin light",
    "claude dark",
    "kanagawa light",
    "kanagawa dark",
    "kanagawa-dragon dark",
    "rose-pine light",
    "everforest light",
    "everforest dark",
    "nord light",
    "nord dark",
    "gruvbox dark",
    "dracula dark",
    "solarized light",
    "solarized dark",
    "tide light",
    "tide dark",
    "sage light",
    "caffeine light",
    "caffeine dark",
  ]);

  it.each(
    cases,
  )("$id: destructive text clears AA on every surface, or is pinned debt", ({
    id,
    colors,
  }) => {
    const fg = colors.destructive ?? "";
    const failures = SURFACES.flatMap((s) => {
      const bg = colors[s];
      if (!bg) return [];
      const r = contrast(fg, bg);
      return r < AA_BODY ? [`${fg} on ${s} ${bg} ${r.toFixed(2)}:1`] : [];
    });
    if (DESTRUCTIVE_TEXT_DEBT.has(id)) {
      expect(
        failures.length,
        `${id} now clears AA: remove it from DESTRUCTIVE_TEXT_DEBT`,
      ).toBeGreaterThan(0);
    } else {
      expect(failures).toEqual([]);
    }
  });

  /**
   * A count bubble draws the theme's accent and follows the theme, never a
   * fixed colour (DL-604 item 2). Where the accent's own label is under AA on
   * it, the bubble's fill is that accent darkened or lightened JUST enough
   * for its number to clear AA; elsewhere it is the accent exactly.
   */
  it("a count bubble fills with the readable accent and writes the accent's label", () => {
    const classes = COUNT_BUBBLE.split(/\s+/);
    expect(classes).toContain("bg-count-accent");
    expect(classes).toContain("text-primary-foreground");
    expect(classes.filter((c) => c.startsWith("bg-"))).toEqual([
      "bg-count-accent",
    ]);
  });

  /** The variants whose own accent label is under AA: the ones adjusted. */
  const ADJUSTED = [
    "claude light",
    "everforest light",
    "gruvbox light",
    "nord light",
    "rose-pine light",
    "solarized dark",
    "solarized light",
  ];

  it.each(
    cases,
  )("$id: a count bubble's number clears AA, on the accent itself or one adjusted just enough", ({
    colors,
  }) => {
    const { primary, primaryForeground } = colors;
    expect([primary, primaryForeground]).not.toContain(undefined);
    const fill = readableAccent(primary ?? "", primaryForeground ?? "");
    expect(fill, "every shipped accent is readable as written").not.toBeNull();
    if (fill === null) return;
    const r = contrast(primaryForeground ?? "", fill);
    expect(r, `${primaryForeground} on ${fill}`).toBeGreaterThanOrEqual(
      AA_BODY,
    );
    if (contrast(primaryForeground ?? "", primary ?? "") >= AA_BODY) {
      expect(fill).toBe(primary?.toLowerCase());
    } else {
      // Just enough: one channel step less would fall under AA again.
      expect(r, `${fill} moved past what AA needs`).toBeLessThan(AA_BODY + 0.1);
    }
  });

  it("adjusts exactly the variants whose accent label is under AA", () => {
    const adjusted = cases
      .filter(
        ({ colors }) =>
          readableAccent(
            colors.primary ?? "",
            colors.primaryForeground ?? "",
          ) !== colors.primary?.toLowerCase(),
      )
      .map((c) => c.id)
      .sort();
    expect(adjusted).toEqual(ADJUSTED);
  });

  /**
   * THE PHONE BAR'S NEW DOT (DL-612): the theme's own accent, standing out at
   * 3:1 (WCAG 1.4.11, non-text) from the bar it sits on, which is `card`.
   * Where a theme's accent falls short it is nudged JUST enough; Catppuccin
   * keeps its own colours exactly.
   */
  it("the new dot is drawn from the dot token on the bar's card colour", () => {
    const dot = NEW_DOT.split(/\s+/);
    expect(dot.filter((c) => c.startsWith("bg-"))).toEqual(["bg-new-dot"]);
  });

  /** The variants whose own accent is under 3:1 on the bar: the ones nudged. */
  const DOT_NUDGED: string[] = DOT_NUDGED_EXPECTED;

  it.each(cases)("$id: the new dot stands out from the bar at 3:1", ({
    id,
    colors,
  }) => {
    const { primary, card } = colors;
    expect([primary, card]).not.toContain(undefined);
    const fill = newDotFill(primary ?? "", card ?? "");
    expect(fill, "every shipped accent is measurable").not.toBeNull();
    if (fill === null) return;
    const r = contrast(fill, card ?? "");
    DOT_TABLE.push({ id, primary: primary ?? "", card: card ?? "", fill, r });
    expect(r, `${fill} on bar ${card}`).toBeGreaterThanOrEqual(NON_TEXT);
    if (contrast(primary ?? "", card ?? "") >= NON_TEXT) {
      expect(fill).toBe(primary?.toLowerCase());
    } else {
      expect(r, `${fill} moved past what 3:1 needs`).toBeLessThan(
        NON_TEXT + 0.1,
      );
    }
  });

  it("nudges the dot on exactly the variants whose accent is under 3:1 on the bar, and never Catppuccin's", () => {
    const nudged = cases
      .filter(
        ({ colors }) =>
          newDotFill(colors.primary ?? "", colors.card ?? "") !==
          colors.primary?.toLowerCase(),
      )
      .map((c) => c.id)
      .sort();
    expect(nudged).toEqual(DOT_NUDGED);
    expect(nudged.filter((id) => id.startsWith("catppuccin"))).toEqual([]);
  });

  it.each([
    ":root",
    ".dark",
  ])("stylesheet default %s: the new dot stands out from the bar at 3:1", (selector) => {
    const block = GLOBALS.split(`\n${selector} {`)[1]?.split("\n}")[0] ?? "";
    const token = (name: string) =>
      new RegExp(`--${name}:\\s*([^;]+);`).exec(block)?.[1] ?? "";
    const fill = oklchHex(token("primary"));
    const bar = oklchHex(token("card"));
    const r = contrast(fill, bar);
    DOT_TABLE.push({
      id: `terax ${selector}`,
      primary: fill,
      card: bar,
      fill,
      r,
    });
    expect(r >= NON_TEXT, `${selector} ${r.toFixed(2)}:1`).toBe(true);
  });

  afterAll(() => {
    const out = process.env.HYLLA_DOT_TABLE;
    if (out) writeFileSync(out, JSON.stringify(DOT_TABLE, null, 1));
    const archived = process.env.HYLLA_ARCHIVED_TABLE;
    if (archived)
      writeFileSync(archived, JSON.stringify(ARCHIVED_TABLE, null, 1));
  });

  it("names only variants that exist in the debt list", () => {
    const ids = new Set(cases.map((c) => c.id));
    expect([...DESTRUCTIVE_TEXT_DEBT].filter((id) => !ids.has(id))).toEqual([]);
  });
});
