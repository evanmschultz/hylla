import { contrastOf, parseRgb } from "@/modules/theme/readableAccent";
import { describe, expect, it, vi } from "vitest";
import { FLOW_TONES, flowThemeSignature, flowThemeVars } from "./flowColors";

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
});
