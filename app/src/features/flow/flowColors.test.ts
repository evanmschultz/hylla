import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { contrastOf, parseRgb, type Rgb } from "@/modules/theme/readableAccent";
import { describe, expect, it, vi } from "vitest";
import {
  BLOCK_FILL_OPACITY,
  FLOW_TONES,
  flowThemeSignature,
  flowThemeVars,
  LINE_OPACITY,
  over,
} from "./flowColors";

const here = path.dirname(fileURLToPath(import.meta.url));
/** A stylesheet without its comments, so only rules are matched. */
const rules = (file: string) =>
  readFileSync(file, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const flowCss = rules(path.join(here, "flow.css"));
const globalsCss = rules(path.join(here, "../../styles/globals.css"));

/** The custom properties a block of globals.css sets, by its selector. */
function varsOf(selector: string): Record<string, string> {
  const out: Record<string, string> = {};
  const head = new RegExp(
    `(^|\\n)\\s*${selector.replace(".", "\\.")}\\s*\\{([^}]*)\\}`,
    "g",
  );
  for (const block of globalsCss.matchAll(head)) {
    for (const m of block[2].matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) {
      out[m[1]] = m[2].trim();
    }
  }
  return out;
}

/** oklch(L C H) and the hex spellings, as 0-255 sRGB channels; null for any other. */
function resolveColor(css: string): Rgb | null {
  const m = /^oklch\(\s*([\d.]+)\s+([\d.]+)\s+([\d.]+)\s*\)$/.exec(css.trim());
  if (m === null) return parseRgb(css);
  const [l0, c, hDeg] = [Number(m[1]), Number(m[2]), Number(m[3])];
  const h = (hDeg * Math.PI) / 180;
  const a = c * Math.cos(h);
  const b = c * Math.sin(h);
  const l = (l0 + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const mm = (l0 - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (l0 - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const linear = [
    4.0767416621 * l - 3.3077115913 * mm + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * mm - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * mm + 1.707614701 * s,
  ];
  const encode = (v: number) => {
    const x = Math.min(1, Math.max(0, v));
    return 255 * (x <= 0.0031308 ? 12.92 * x : 1.055 * x ** (1 / 2.4) - 0.055);
  };
  return [encode(linear[0]), encode(linear[1]), encode(linear[2])];
}

const theme = (vars: Record<string, string>) => (name: string) =>
  vars[name] ?? "";

describe("flowThemeVars", () => {
  it("draws the wait edge in the theme's yellow, at 3:1 from the canvas", () => {
    const read = theme({
      "--background": "#ffffff",
      "--card": "#ffffff",
      "--terminal-ansi-yellow": "#eab308",
    });
    const wait = flowThemeVars(read, "light")["--flow-wait"];
    const rgb = parseRgb(wait);
    expect(rgb).not.toBeNull();
    expect(contrastOf(rgb as never, [255, 255, 255])).toBeGreaterThanOrEqual(3);
  });

  it("keeps a hue that already stands out as it is", () => {
    const read = theme({
      "--background": "#000000",
      "--terminal-ansi-bright-yellow": "#ffee00",
    });
    expect(flowThemeVars(read, "dark")["--flow-wait"]).toBe("#ffee00");
  });

  it("takes the bright hue on a dark canvas and the plain one on a light canvas", () => {
    const vars = {
      "--background": "#808080",
      "--terminal-ansi-blue": "#0000ff",
      "--terminal-ansi-bright-blue": "#000088",
    };
    expect(flowThemeVars(theme(vars), "light")["--flow-tone-blue"]).toBe(
      flowThemeVars(
        theme({ ...vars, "--terminal-ansi-bright-blue": "" }),
        "dark",
      )["--flow-tone-blue"],
    );
  });

  it("leaves a hue the theme does not set to the stylesheet", () => {
    const out = flowThemeVars(theme({ "--background": "#ffffff" }), "light");
    expect(out).toEqual({});
  });

  it("gives each tone its own property", () => {
    const vars: Record<string, string> = { "--background": "#ffffff" };
    for (const h of FLOW_TONES) vars[`--terminal-ansi-${h}`] = "#336699";
    expect(Object.keys(flowThemeVars(theme(vars), "light"))).toHaveLength(
      FLOW_TONES.length + 1,
    );
  });

  it("draws a hue it cannot read as written, and says so", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const out = flowThemeVars(
        theme({
          "--background": "#ffffff",
          "--terminal-ansi-yellow": "color(display-p3 1 0.8 0)",
        }),
        "light",
      );
      expect(out["--flow-wait"]).toBe("color(display-p3 1 0.8 0)");
      expect(warn).toHaveBeenCalledWith(
        expect.stringContaining("contrast cannot be measured"),
      );
    } finally {
      warn.mockRestore();
    }
  });

  it.each([
    ["light", "#ffffff", "#c8c8c8", "#d0e0ff"],
    ["dark", "#101010", "#303030", "#202a40"],
  ] as const)("rings the selected and the pinned box at 3:1 from a %s canvas, in two colours", (mode, bg, fg, primary) => {
    const out = flowThemeVars(
      theme({ "--background": bg, "--foreground": fg, "--primary": primary }),
      mode,
    );
    const canvas = parseRgb(bg) as never;
    for (const name of ["--flow-ring", "--flow-pin"]) {
      const rgb = parseRgb(out[name]);
      expect(rgb, name).not.toBeNull();
      expect(contrastOf(rgb as never, canvas)).toBeGreaterThanOrEqual(3);
    }
    expect(out["--flow-ring"]).not.toBe(out["--flow-pin"]);
  });

  it("signs a theme by every value the canvas reads, and by the root's font size", () => {
    const base = { "--background": "#ffffff", "--primary": "#3366ff" };
    const a = flowThemeSignature(theme(base), "light", "16px");
    for (const name of ["--primary", "--foreground", "--muted-foreground"]) {
      expect(
        flowThemeSignature(
          theme({ ...base, [name]: "#123456" }),
          "light",
          "16px",
        ),
        name,
      ).not.toBe(a);
    }
    expect(flowThemeSignature(theme(base), "light", "20px")).not.toBe(a);
  });

  it("signs a theme by the values it reads", () => {
    const a = flowThemeSignature(theme({ "--background": "#ffffff" }), "light");
    expect(
      flowThemeSignature(theme({ "--background": "#ffffff" }), "light"),
    ).toBe(a);
    expect(
      flowThemeSignature(theme({ "--background": "#000000" }), "light"),
    ).not.toBe(a);
    expect(
      flowThemeSignature(theme({ "--background": "#ffffff" }), "dark"),
    ).not.toBe(a);
  });

  it.each([
    ["light", ":root"],
    ["dark", ".dark"],
  ] as const)("stands every line and mark 3:1 from the canvas, a block's fill and a card, in the app's %s look", (mode, selector) => {
    const vars = { ...varsOf(":root"), ...varsOf(selector) };
    const read = (name: string) => vars[name] ?? "";
    const out = flowThemeVars(read, mode, resolveColor);
    const rgb = (css: string) => {
      const v = resolveColor(css);
      expect(v, css).not.toBeNull();
      return v as Rgb;
    };
    const canvas = rgb(read("--background"));
    const card = rgb(read("--card"));
    const block = over(rgb(read("--muted")), canvas, BLOCK_FILL_OPACITY);
    const at3 = (fill: Rgb, under: Rgb, what: string) =>
      expect(contrastOf(fill, under), what).toBeGreaterThanOrEqual(3);
    at3(rgb(out["--flow-wait"]), canvas, "wait on the canvas");
    at3(rgb(out["--flow-wait"]), block, "wait on a block");
    for (const name of ["--flow-focus", "--flow-ring", "--flow-pin"]) {
      for (const [under, on] of [
        [canvas, "canvas"],
        [block, "block"],
        [card, "card"],
      ] as const) {
        at3(rgb(out[name]), under, `${name} on the ${on}`);
      }
    }
    // The plain edge is the muted text colour at its opacity: counted blended.
    const line = rgb(read("--muted-foreground"));
    at3(over(line, block, LINE_OPACITY), block, "plain edge on a block");
    at3(over(line, canvas, LINE_OPACITY), canvas, "plain edge on the canvas");
  });

  it("draws a block's fill and the plain edge at the opacities it counts", () => {
    const block = /\.flow-block\s*\{([^}]*)\}/.exec(flowCss)?.[1] ?? "";
    expect(block).toMatch(
      new RegExp(`fill-opacity:\\s*${BLOCK_FILL_OPACITY};`),
    );
    const line = /\.flow-line\s*\{([^}]*)\}/.exec(flowCss)?.[1] ?? "";
    expect(line).toMatch(new RegExp(`stroke-opacity:\\s*${LINE_OPACITY};`));
  });

  it("stands a mark 3:1 from every colour under it when they lie on both sides of mid-tone", () => {
    // A mid-tone canvas asks for black or white; a dark card asks for white:
    // only white serves both.
    const bg = "#777777";
    const cardCss = "#303030";
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const out = flowThemeVars(
        theme({
          "--background": bg,
          "--card": cardCss,
          "--foreground": "#808080",
        }),
        "dark",
      );
      const ring = parseRgb(out["--flow-ring"]);
      expect(ring).not.toBeNull();
      for (const under of [bg, cardCss]) {
        expect(
          contrastOf(ring as Rgb, parseRgb(under) as Rgb),
          under,
        ).toBeGreaterThanOrEqual(3);
      }
      expect(warn).not.toHaveBeenCalled();
    } finally {
      warn.mockRestore();
    }
  });

  it("says so, and draws the colour that stands furthest, when no colour stands 3:1 from all", () => {
    // White canvas and a card of #4a4a4a: nothing is 3:1 from both.
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const unders: Rgb[] = [
        [255, 255, 255],
        [0x4a, 0x4a, 0x4a],
      ];
      const out = flowThemeVars(
        theme({
          "--background": "#ffffff",
          "--card": "#4a4a4a",
          "--foreground": "#808080",
        }),
        "light",
      );
      const ring = parseRgb(out["--flow-ring"]) as Rgb;
      const least = (c: Rgb) =>
        Math.min(...unders.map((u) => contrastOf(c, u)));
      for (let v = 0; v <= 255; v += 1) {
        expect(least(ring) + 1e-9).toBeGreaterThanOrEqual(least([v, v, v]));
      }
      expect(warn).toHaveBeenCalledWith(
        expect.stringContaining("the selected ring"),
      );
    } finally {
      warn.mockRestore();
    }
  });

  it("draws the focus ring in the theme's own focus-ring colour", () => {
    const out = flowThemeVars(
      theme({ "--background": "#ffffff", "--ring": "#202020" }),
      "light",
    );
    expect(out["--flow-focus"]).toBe("#202020");
  });
});
