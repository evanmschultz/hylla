import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  APP_TEXT_DESIGN_PX,
  BOLD_WEIGHT_AUTO,
  boldWeight,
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
  codeFontBoldWeight: BOLD_WEIGHT_AUTO,
  terminalFontOverride: false,
  terminalFontSize: 14,
  phoneTerminalFontSize: 14,
  terminalFontFamily: "",
  terminalFontWeight: "normal",
  terminalFontBoldWeight: BOLD_WEIGHT_AUTO,
  terminalLetterSpacing: 0,
  editorFontOverride: false,
  editorFontSize: 13,
};

/** The root's px on a desktop window, from the percentage the app writes. */
const rootPx = (p: Pick<FontPrefs, "fontSize">) =>
  (Number.parseFloat(rootFontSize(p)) / 100) * 16;
/** A rem length drawn against that root, in px. */
const remPx = (css: string, p: Pick<FontPrefs, "fontSize">) => {
  expect(css).toMatch(/^[0-9.]+rem$/);
  return Number.parseFloat(css) * rootPx(p);
};
/** The app's main text: `text-xs` / `0.75rem`, its most-used size. */
const APP_TEXT = `${APP_TEXT_DESIGN_PX / 16}rem`;

describe("one General size, and every area following it draws at exactly that size", () => {
  it.each(
    FONT_SIZES.map((s) => [s]),
  )("at %i px, the terminal, the editor and the app's text all draw that size", (s) => {
    const p = { ...BASE, fontSize: s };
    expect(terminalFont(p, false).size).toBe(s);
    expect(editorFontSize(p)).toBe(s);
    expect(remPx(editorFontSizeCss(p), p)).toBeCloseTo(s, 6);
    expect(remPx(APP_TEXT, p)).toBeCloseTo(s, 6);
  });

  it("12 means 12 px: the app's text is scaled to the terminal, not the other way round", () => {
    const p = { ...BASE, fontSize: 12 };
    expect(terminalFont(p, false).size).toBe(12);
    expect(remPx(APP_TEXT, p)).toBeCloseTo(12, 6);
    expect(remPx(editorFontSizeCss(p), p)).toBeCloseTo(12, 6);
  });

  it("the app's text is `text-xs`, the size the interface uses most", () => {
    expect(APP_TEXT).toBe("0.75rem");
  });

  // DL-592 item 2: 12 by default, so every surface draws at its design size.
  it("a fresh install starts at 12, with the root at the browser's own 100%", () => {
    expect(FONT_SIZE_DEFAULT).toBe(12);
    const p = { ...BASE, fontSize: FONT_SIZE_DEFAULT };
    expect(rootFontSize(p)).toBe("100%");
    expect(terminalFont(p, false).size).toBe(12);
    expect(terminalFont(p, true).size).toBe(12);
    expect(editorFontSize(p)).toBe(12);
    expect(remPx(APP_TEXT, p)).toBe(12);
  });

  it("a bigger General size grows the interface, the terminal and the editor together", () => {
    const p = { ...BASE, fontSize: 18 };
    expect(fontScale(p)).toBeCloseTo(18 / APP_TEXT_DESIGN_PX);
    // Rem, so the root carries it; no second multiplication.
    expect(editorFontSizeCss(p)).toBe(APP_TEXT);
    expect(terminalFont(p, false).size).toBe(18);
    expect(terminalFont(p, true).size).toBe(18);
    expect(editorFontSize(p)).toBe(18);
  });
});

describe("bold has its own weight: the chosen weight + 300 unless set", () => {
  it.each([
    ["100", "400"],
    ["200", "500"],
    ["300", "600"],
    ["normal", "700"],
    ["500", "800"],
    ["600", "900"],
    // No CSS weight is heavier than 900: the font's heaviest face draws it.
    ["bold", "900"],
  ])("auto bold for %s is %s", (weight, bold) => {
    expect(boldWeight(weight, BOLD_WEIGHT_AUTO)).toBe(bold);
  });

  it("a chosen bold weight is used as it is, even lighter than the text", () => {
    expect(boldWeight("300", "300")).toBe("300");
    expect(boldWeight("normal", "500")).toBe("500");
    expect(boldWeight("300", "bold")).toBe("700");
    expect(boldWeight("300", "900")).toBe("900");
  });

  it("Light with auto bold draws bold Semi-Bold in the terminal, not 700", () => {
    const p = { ...BASE, codeFontWeight: "300" };
    expect(terminalFont(p, false)).toMatchObject({
      weight: "300",
      boldWeight: "600",
    });
  });

  it("the General bold reaches the terminal while it follows General", () => {
    const p = {
      ...BASE,
      codeFontWeight: "300",
      codeFontBoldWeight: "500",
      terminalFontBoldWeight: "900",
    };
    expect(terminalFont(p, false).boldWeight).toBe("500");
  });

  it("the terminal's own bold applies only while its switch is on", () => {
    const p = {
      ...BASE,
      terminalFontOverride: true,
      codeFontBoldWeight: "500",
      terminalFontWeight: "200",
      terminalFontBoldWeight: BOLD_WEIGHT_AUTO,
    };
    expect(terminalFont(p, false)).toMatchObject({
      weight: "200",
      boldWeight: "500",
    });
    expect(
      terminalFont({ ...p, terminalFontBoldWeight: "800" }, false).boldWeight,
    ).toBe("800");
  });
});

describe("the General size decides every area while no override is on", () => {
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
      boldWeight: "700",
      letterSpacing: 0,
    });
    expect(editorFontSize(p)).toBe(12);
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
      boldWeight: "600",
      letterSpacing: 0,
    });
  });

  it("a stored General size outside the range is clamped, never trusted", () => {
    expect(terminalFont({ ...BASE, fontSize: 400 }, false).size).toBe(24);
    expect(fontScale({ fontSize: Number.NaN })).toBeCloseTo(
      FONT_SIZE_DEFAULT / APP_TEXT_DESIGN_PX,
    );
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
      boldWeight: "600",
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
    expect(editorFontSize(p)).toBe(20);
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
      migrateFontPrefs(from({ terminalFontSize: FONT_SIZE_DEFAULT }), false),
    ).toMatchObject({ terminalFontOverride: false });
  });

  // The old default is no longer what General gives the terminal, so a size
  // saved at it is kept, not shrunk to the new default.
  it("a saved 14, the old default, keeps the terminal at 14", () => {
    const saved = { terminalFontSize: 14 };
    const m = migrateFontPrefs(from(saved), false);
    expect(m).toMatchObject({ terminalFontOverride: true });
    expect(terminalFont({ ...BASE, ...saved, ...m }, false).size).toBe(14);
  });

  it("the phone reads its own saved size, never the desktop key", () => {
    const saved = from({
      terminalFontSize: 18,
      phoneTerminalFontSize: FONT_SIZE_DEFAULT,
    });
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
      /\.(terminalFontFamily|terminalFontWeight|terminalFontBoldWeight|terminalLetterSpacing|editorFontSize|phoneTerminalFontSize)\b/;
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
