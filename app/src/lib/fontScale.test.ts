import { describe, expect, it } from "vitest";
import { scaledPx, scaleFontSizes, scaleThemeFonts } from "./fontScale";

const S = "var(--font-scale, 1)";

describe("scaleFontSizes: every fixed text size in a stylesheet follows the scale", () => {
  it("a Tailwind arbitrary size, minified", () => {
    expect(scaleFontSizes(".text-\\[11px\\]{font-size:11px}")).toBe(
      `.text-\\[11px\\]{font-size:calc(11px * ${S})}`,
    );
  });

  it("a Tailwind theme size token", () => {
    expect(
      scaleFontSizes(
        ".text-xs{font-size:var(--text-xs);line-height:var(--tw-leading)}",
      ),
    ).toBe(
      `.text-xs{font-size:calc(var(--text-xs) * ${S});line-height:var(--tw-leading)}`,
    );
  });

  it("a module's own sheet, rem and !important kept", () => {
    expect(scaleFontSizes("a { font-size: 0.75rem !important; }")).toBe(
      `a { font-size: calc(0.75rem * ${S}) !important; }`,
    );
  });

  it("the last declaration of a rule, with no semicolon", () => {
    expect(scaleFontSizes("a{color:red;font-size:10.5px}")).toBe(
      `a{color:red;font-size:calc(10.5px * ${S})}`,
    );
  });

  it("leaves relative sizes, which already follow a scaled parent", () => {
    const css = "a{font-size:1em}b{font-size:90%}c{font-size:inherit}";
    expect(scaleFontSizes(css)).toBe(css);
  });

  it("leaves a deliberate floor such as the phone's 16px input guard", () => {
    const css = "input{font-size:max(16px, 1em) !important}";
    expect(scaleFontSizes(css)).toBe(css);
  });

  it("leaves a custom property whose name ends in font-size", () => {
    const css = ":root{--editor-font-size: 13px;}";
    expect(scaleFontSizes(css)).toBe(css);
  });

  it("never scales twice", () => {
    const once = scaleFontSizes("a{font-size:12px}");
    expect(scaleFontSizes(once)).toBe(once);
  });
});

describe("scaleThemeFonts: CodeMirror specs injected at run time", () => {
  it("scales nested fixed sizes and nothing else", () => {
    expect(
      scaleThemeFonts({
        ".a": { fontSize: "12px", padding: "3px", "& b": { fontSize: "10px" } },
        ".c": { fontSize: "var(--editor-font-size, 13px)" },
      }),
    ).toEqual({
      ".a": {
        fontSize: `calc(12px * ${S})`,
        padding: "3px",
        "& b": { fontSize: `calc(10px * ${S})` },
      },
      ".c": { fontSize: "var(--editor-font-size, 13px)" },
    });
  });

  it("scaledPx is the same rule", () => {
    expect(scaledPx(10.5)).toBe(`calc(10.5px * ${S})`);
  });
});
