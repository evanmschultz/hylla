import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  EDITOR_DESIGN_SIZE,
  editorFontSize,
  editorFontSizeCss,
  FONT_SIZE_DEFAULT,
  FONT_SIZES,
  type FontPrefs,
  fontScale,
  migrateFontPrefs,
  rootFontSize,
  terminalFont,
  uiFontStack,
} from "./fontSettings";

const BASE: FontPrefs = {
  fontSize: FONT_SIZE_DEFAULT,
  uiFontFamily: "",
  codeFontFamily: "",
  codeFontWeight: "normal",
  terminalFontOverride: false,
  terminalFontSize: 14,
  phoneTerminalFontSize: 14,
  terminalFontFamily: "",
  terminalFontWeight: "normal",
  terminalLetterSpacing: 0,
  editorFontOverride: false,
  editorFontSize: 13,
};

describe("the General size decides every area while no override is on", () => {
  it("at the design size, every area draws as it always has", () => {
    expect(fontScale(BASE)).toBe(1);
    // The browser's own root size: every rem draws at its design px.
    expect(rootFontSize(BASE)).toBe("100%");
    expect(editorFontSizeCss(BASE)).toBe("0.8125rem");
    expect(terminalFont(BASE, false).size).toBe(14);
    expect(editorFontSize(BASE)).toBe(EDITOR_DESIGN_SIZE);
  });

  it("a bigger General size grows the interface, the terminal and the editor together", () => {
    const p = { ...BASE, fontSize: 18 };
    expect(fontScale(p)).toBeCloseTo(18 / 14);
    expect(Number.parseFloat(rootFontSize(p))).toBeCloseTo((18 / 14) * 100);
    // Rem, so the root carries it; no second multiplication.
    expect(editorFontSizeCss(p)).toBe("0.8125rem");
    expect(terminalFont(p, false).size).toBe(18);
    expect(terminalFont(p, true).size).toBe(18);
    expect(editorFontSize(p)).toBeCloseTo((13 * 18) / 14);
  });

  it("the area's own values are ignored, however they are set", () => {
    const p: FontPrefs = {
      ...BASE,
      fontSize: 12,
      codeFontFamily: "Fira Code",
      terminalFontSize: 22,
      phoneTerminalFontSize: 9,
      terminalFontFamily: "Hack",
      terminalFontWeight: "bold",
      terminalLetterSpacing: 3,
      editorFontSize: 24,
    };
    expect(terminalFont(p, false)).toEqual({
      size: 12,
      family: "Fira Code",
      weight: "normal",
      letterSpacing: 0,
    });
    expect(editorFontSize(p)).toBeCloseTo((13 * 12) / 14);
  });

  it("the terminal draws with the General code weight, not a fixed one", () => {
    const p: FontPrefs = {
      ...BASE,
      fontSize: 16,
      codeFontFamily: "Fira Code",
      codeFontWeight: "300",
      terminalFontWeight: "bold",
    };
    expect(terminalFont(p, false)).toEqual({
      size: 16,
      family: "Fira Code",
      weight: "300",
      letterSpacing: 0,
    });
  });

  it("a stored General size outside the range is clamped, never trusted", () => {
    expect(terminalFont({ ...BASE, fontSize: 400 }, false).size).toBe(24);
    expect(fontScale({ fontSize: Number.NaN })).toBe(1);
  });

  it("every offered size is inside the clamp", () => {
    for (const s of FONT_SIZES) {
      expect(terminalFont({ ...BASE, fontSize: s }, false).size).toBe(s);
    }
  });
});

describe("an override wins only while its switch is on", () => {
  it("the terminal's own four settings apply when on", () => {
    const p: FontPrefs = {
      ...BASE,
      fontSize: 20,
      terminalFontOverride: true,
      terminalFontSize: 11,
      phoneTerminalFontSize: 16,
      terminalFontFamily: "Hack",
      terminalFontWeight: "300",
      terminalLetterSpacing: -1,
    };
    expect(terminalFont(p, false)).toEqual({
      size: 11,
      family: "Hack",
      weight: "300",
      letterSpacing: -1,
    });
    // The phone keeps its own override size.
    expect(terminalFont(p, true).size).toBe(16);
  });

  it("a blank terminal face falls back to the General code font, not a second default", () => {
    const p = {
      ...BASE,
      codeFontFamily: "Fira Code",
      terminalFontOverride: true,
      terminalFontFamily: "  ",
    };
    expect(terminalFont(p, false).family).toBe("Fira Code");
  });

  it("the editor's own size applies only when on", () => {
    const p = { ...BASE, fontSize: 20, editorFontSize: 11 };
    expect(editorFontSize(p)).toBeCloseTo((13 * 20) / 14);
    expect(editorFontSize({ ...p, editorFontOverride: true })).toBe(11);
    // The user's own px, which the root size must not move.
    expect(editorFontSizeCss({ ...p, editorFontOverride: true })).toBe("11px");
  });
});

describe("uiFontStack", () => {
  it("blank is the bundled face", () => {
    expect(uiFontStack("  ")).toBe("'Inter Variable', sans-serif");
  });
  it("one name is quoted, and a stray quote cannot end it early", () => {
    expect(uiFontStack('Atkinson "Hyperlegible')).toBe(
      "\"Atkinson Hyperlegible\", 'Inter Variable', sans-serif",
    );
  });
  it("a full stack is kept, with the bundled face last", () => {
    expect(uiFontStack("Lexend, Arial")).toBe(
      "Lexend, Arial, 'Inter Variable', sans-serif",
    );
  });
});

describe("migrating settings saved before the General font existed", () => {
  const from = (entries: Record<string, unknown>) => (k: string) => entries[k];

  it("nothing saved: no override, so nothing changes size", () => {
    expect(migrateFontPrefs(from({}), false)).toEqual({
      terminalFontOverride: false,
      editorFontOverride: false,
    });
  });

  it("a saved terminal size that differs turns the terminal override on", () => {
    expect(
      migrateFontPrefs(from({ terminalFontSize: 16 }), false),
    ).toMatchObject({ terminalFontOverride: true });
  });

  it("a saved size equal to the General default needs no override", () => {
    expect(
      migrateFontPrefs(from({ terminalFontSize: 14 }), false),
    ).toMatchObject({ terminalFontOverride: false });
  });

  it("the phone reads its own saved size, never the desktop key", () => {
    const saved = from({ terminalFontSize: 18, phoneTerminalFontSize: 14 });
    expect(migrateFontPrefs(saved, true)).toMatchObject({
      terminalFontOverride: false,
    });
    expect(migrateFontPrefs(saved, false)).toMatchObject({
      terminalFontOverride: true,
    });
  });

  it.each([
    ["terminalFontFamily", "Hack"],
    ["terminalFontWeight", "bold"],
    ["terminalLetterSpacing", -2],
  ])("a saved %s keeps the terminal as it was", (key, value) => {
    expect(migrateFontPrefs(from({ [key]: value }), false)).toMatchObject({
      terminalFontOverride: true,
    });
  });

  it("saved defaults for face, weight and spacing need no override", () => {
    expect(
      migrateFontPrefs(
        from({
          terminalFontFamily: "",
          terminalFontWeight: "normal",
          terminalLetterSpacing: 0,
        }),
        false,
      ),
    ).toMatchObject({ terminalFontOverride: false });
  });

  it("a saved editor size that differs turns the editor override on", () => {
    expect(migrateFontPrefs(from({ editorFontSize: 15 }), false)).toEqual({
      terminalFontOverride: false,
      editorFontOverride: true,
    });
    expect(migrateFontPrefs(from({ editorFontSize: 13 }), false)).toMatchObject(
      { editorFontOverride: false },
    );
  });

  it("runs once: a later General change is the user's", () => {
    expect(
      migrateFontPrefs(
        from({ fontSettingsVersion: 1, terminalFontSize: 22 }),
        false,
      ),
    ).toBeNull();
  });

  it("after migration each area resolves to the size it had before", () => {
    const saved = { terminalFontSize: 17, editorFontSize: 16 };
    const m = migrateFontPrefs(from(saved), false);
    const p: FontPrefs = { ...BASE, ...saved, ...m };
    expect(terminalFont(p, false).size).toBe(17);
    expect(editorFontSize(p)).toBe(16);
  });
});

// One surface reading an area's raw setting would draw it while its override
// is off. Ranging over the whole tree catches the next one, which a file list
// cannot. The settings sections edit the raw values, so they may read them.
describe("no surface draws from an area's raw font setting", () => {
  it("every reader goes through the override rule", () => {
    const src = fileURLToPath(new URL("../../", import.meta.url));
    const raw =
      /\.(terminalFontFamily|terminalFontWeight|terminalLetterSpacing|editorFontSize|phoneTerminalFontSize)\b/;
    const offenders: string[] = [];
    const walk = (dir: string): void => {
      for (const e of readdirSync(dir, { withFileTypes: true })) {
        const at = `${dir}${e.name}`;
        if (e.isDirectory()) {
          walk(`${at}/`);
          continue;
        }
        if (!/\.tsx?$/.test(e.name) || /\.test\./.test(e.name)) continue;
        const rel = at.slice(src.length);
        if (
          rel === "modules/settings/store.ts" ||
          rel === "modules/settings/fontSettings.ts" ||
          rel.startsWith("settings/sections/")
        )
          continue;
        if (raw.test(readFileSync(at, "utf8"))) offenders.push(rel);
      }
    };
    walk(src);
    expect(offenders).toEqual([]);
  });
});
