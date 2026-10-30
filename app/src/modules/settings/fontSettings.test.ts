import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  APP_TEXT_DESIGN_PX,
  BOLD_STEP_DEFAULT,
  BOLD_STEPS,
  boldWeight,
  coerceBoldStep,
  coerceSurfaceFontSizes,
  editorFontSize,
  editorFontSizeCss,
  FONT_SIZE_DEFAULT,
  FONT_SIZES,
  FONT_SURFACES,
  FONT_WEIGHT_DEFAULT,
  type FontPrefs,
  fontScale,
  migrateBoldStep,
  migrateFontPrefs,
  OWN_SIZE_SURFACES,
  roleDeclarations,
  rootFontSize,
  surfaceBase,
  surfaceFontCss,
  surfaceOwnSize,
  TEXT_ROLE_NAMES,
  TEXT_ROLES,
  tabFontSurface,
  terminalFont,
  typeScale,
  uiFontStack,
} from "./fontSettings";

const BASE: FontPrefs = {
  fontSize: FONT_SIZE_DEFAULT,
  uiFontFamily: "",
  codeFontFamily: "",
  codeFontWeight: "normal",
  boldStep: 300,
  terminalFontOverride: false,
  terminalFontSize: 14,
  phoneTerminalFontSize: 14,
  terminalFontFamily: "",
  terminalFontWeight: "normal",
  terminalLetterSpacing: 0,
  editorFontOverride: false,
  editorFontSize: 13,
  surfaceFontSizes: {},
};

describe("one General size, and every area following it draws at exactly that size", () => {
  it.each(
    FONT_SIZES.map((s) => [s]),
  )("at %i px, the terminal, the editor and the app's body text all draw that size", (s) => {
    const p = { ...BASE, fontSize: s };
    expect(terminalFont(p, false).size).toBe(s);
    expect(editorFontSize(p)).toBe(s);
    // The editor follows the body role, which is the base exactly.
    expect(editorFontSizeCss(p)).toBe("var(--fs-body)");
    expect(typeScale(s).body).toBe(s);
  });

  // DL-592 item 2: 12 by default; the layout's room was spaced for it.
  it("a fresh install starts at 12, with the root at the browser's own 100%", () => {
    expect(FONT_SIZE_DEFAULT).toBe(12);
    const p = { ...BASE, fontSize: FONT_SIZE_DEFAULT };
    expect(rootFontSize(p)).toBe("100%");
    expect(terminalFont(p, false).size).toBe(12);
    expect(terminalFont(p, true).size).toBe(12);
    expect(editorFontSize(p)).toBe(12);
  });

  it("a bigger General size grows the room around text with it", () => {
    const p = { ...BASE, fontSize: 18 };
    expect(fontScale(p)).toBeCloseTo(18 / APP_TEXT_DESIGN_PX);
    expect(terminalFont(p, false).size).toBe(18);
    expect(terminalFont(p, true).size).toBe(18);
    expect(editorFontSize(p)).toBe(18);
  });
});

// DL-598 item 1: one set of roles, each a fixed share of the base, in whole px.
describe("the text roles", () => {
  it("are the ruled shares of the base", () => {
    expect(TEXT_ROLES).toEqual({
      small: 0.9,
      body: 1,
      label: 1,
      section: 1.15,
      panel: 1.3,
      page: 1.5,
    });
  });

  it.each([
    [11, { small: 10, body: 11, label: 11, section: 13, panel: 14, page: 17 }],
    [12, { small: 11, body: 12, label: 12, section: 14, panel: 16, page: 18 }],
    [16, { small: 14, body: 16, label: 16, section: 18, panel: 21, page: 24 }],
  ])("at base %i draw in whole px: %o", (base, want) => {
    expect(typeScale(base)).toEqual(want);
  });

  it("every role is a whole pixel at every offered size, and grows with the base", () => {
    let last: ReturnType<typeof typeScale> | null = null;
    for (const s of FONT_SIZES) {
      const scale = typeScale(s);
      for (const role of TEXT_ROLE_NAMES) {
        expect(Number.isInteger(scale[role]), `${role} at ${s}`).toBe(true);
        if (last) expect(scale[role]).toBeGreaterThanOrEqual(last[role]);
      }
      last = scale;
    }
  });

  it("the phone's system text size scales every role on top of the base", () => {
    expect(typeScale(12, 1.5)).toMatchObject({ body: 18, page: 27 });
  });

  it("a size that is no number falls back to the default, never NaN", () => {
    expect(typeScale(Number.NaN).body).toBe(FONT_SIZE_DEFAULT);
  });
});

// DL-598 R6: each surface follows General unless it has its own size.
describe("surfaces with their own size", () => {
  it("follow General by default, every one of them", () => {
    for (const s of FONT_SURFACES) {
      expect(surfaceOwnSize(BASE, s, false), s).toBeNull();
      expect(surfaceBase({ ...BASE, fontSize: 11 }, s, false), s).toBe(11);
    }
  });

  it("an own size wins, and General no longer moves that surface", () => {
    const p = { ...BASE, fontSize: 11, surfaceFontSizes: { board: 15 } };
    expect(surfaceBase(p, "board", false)).toBe(15);
    expect(surfaceBase({ ...p, fontSize: 20 }, "board", false)).toBe(15);
    expect(surfaceBase({ ...p, fontSize: 20 }, "sidebar", false)).toBe(20);
  });

  it("the terminal and editor keep the switches they always had", () => {
    expect(
      surfaceOwnSize(
        { ...BASE, terminalFontOverride: true, terminalFontSize: 17 },
        "terminal",
        false,
      ),
    ).toBe(17);
    expect(
      surfaceOwnSize(
        { ...BASE, terminalFontOverride: true, phoneTerminalFontSize: 9 },
        "terminal",
        true,
      ),
    ).toBe(9);
    // Saved but switched off: the developer's own terminalFontSize=12 with
    // the switch off still follows General.
    expect(
      surfaceOwnSize(
        { ...BASE, terminalFontOverride: false, terminalFontSize: 12 },
        "terminal",
        false,
      ),
    ).toBeNull();
    expect(
      surfaceOwnSize(
        { ...BASE, editorFontOverride: true, editorFontSize: 20 },
        "editor",
        false,
      ),
    ).toBe(20);
  });

  it("a stored map keeps only offered surfaces and clamped numbers", () => {
    expect(
      coerceSurfaceFontSizes({
        board: 400,
        graph: 15,
        settings: 15,
        terminal: 14,
        nope: 12,
        sidebar: 13,
      }),
    ).toEqual({ board: 24, sidebar: 13 });
    expect(coerceSurfaceFontSizes(null)).toEqual({});
  });

  // DL-608 item 1: a size sits with its thing; the graph's waits for the
  // graph work, and Settings has none of its own.
  it("only the file sidebar and the board take their own size in the map", () => {
    expect(OWN_SIZE_SURFACES).toEqual(["sidebar", "board"]);
    const p = {
      ...BASE,
      fontSize: 11,
      surfaceFontSizes: { graph: 18, settings: 18 } as never,
    };
    expect(surfaceBase(p, "graph", false)).toBe(11);
    expect(surfaceBase(p, "settings", false)).toBe(11);
  });

  it("the surfaces stylesheet gives each surface its own roles, and every surface a rule", () => {
    const css = surfaceFontCss(
      { ...BASE, fontSize: 11, surfaceFontSizes: { board: 16 } },
      false,
    );
    // A surface that follows General still gets General's roles: nested in
    // a surface with its own size, it must not inherit that size.
    for (const s of FONT_SURFACES) {
      expect(css).toContain(`[data-font-surface="${s}"]{`);
    }
    expect(css).toContain(
      '[data-font-surface="board"]{--fs-small:14px;--fs-body:16px;--fs-label:16px;--fs-section:18px;--fs-panel:21px;--fs-page:24px;--lh-small:21px;--lh-body:24px;--lh-label:24px;--lh-section:25px;--lh-panel:27px;--lh-page:30px}',
    );
    expect(css).toContain(
      '[data-font-surface="sidebar"]{--fs-small:10px;--fs-body:11px;--fs-label:11px;--fs-section:13px;--fs-panel:14px;--fs-page:17px;--lh-small:15px;--lh-body:17px;--lh-label:17px;--lh-section:18px;--lh-panel:18px;--lh-page:21px}',
    );
  });

  // DL-599: a terminal's or an editor's own size reaches its chrome too, and
  // every view that draws code at the editor's size is the editor's.
  it("names the surface each kind of tab belongs to", () => {
    expect({
      terminal: tabFontSurface("terminal"),
      editor: tabFontSurface("editor"),
      aiDiff: tabFontSurface("ai-diff"),
      gitDiff: tabFontSurface("git-diff"),
      commitFile: tabFontSurface("git-commit-file"),
      preview: tabFontSurface("preview"),
      markdown: tabFontSurface("markdown"),
      history: tabFontSurface("git-history"),
      home: tabFontSurface("home"),
      board: tabFontSurface("kanban"),
      none: tabFontSurface(undefined),
    }).toEqual({
      terminal: "terminal",
      editor: "editor",
      aiDiff: "editor",
      gitDiff: "editor",
      commitFile: "editor",
      preview: undefined,
      markdown: undefined,
      history: undefined,
      home: undefined,
      board: undefined,
      none: undefined,
    });
  });

  // A fractional line puts a form's foot a fraction of a pixel past the area
  // that scrolls it: measured on the phone's new-card form at 12 px.
  it("gives every role a whole-px line height at any base", () => {
    for (const base of [9, 10, 11, 12, 13, 15, 16, 20]) {
      const lines = roleDeclarations(typeScale(base)).filter(([name]) =>
        name.startsWith("--lh-"),
      );
      expect(lines.map(([name]) => name)).toEqual([
        "--lh-small",
        "--lh-body",
        "--lh-label",
        "--lh-section",
        "--lh-panel",
        "--lh-page",
      ]);
      for (const [, value] of lines) expect(value).toMatch(/^\d+px$/);
    }
  });
});

// DL-609 item 2: bold is the chosen weight + the bold step, a General setting.
describe("bold is the chosen weight plus the bold step", () => {
  it("ships thin: normal text 300, a step of 100, so bold is 400", () => {
    expect(FONT_WEIGHT_DEFAULT).toBe("300");
    expect(BOLD_STEP_DEFAULT).toBe(100);
    expect(boldWeight(FONT_WEIGHT_DEFAULT, BOLD_STEP_DEFAULT)).toBe("400");
  });

  it.each([
    ["300", 100, "400"],
    ["300", 200, "500"],
    ["300", 300, "600"],
    ["normal", 100, "500"],
    ["normal", 300, "700"],
    ["100", 400, "500"],
    // No CSS weight is heavier than 900: the font's heaviest face draws it.
    ["bold", 300, "900"],
  ])("%s with a step of %i draws bold at %s", (weight, step, bold) => {
    expect(boldWeight(weight, step)).toBe(bold);
  });

  it("a stored step no picker offers is the nearest offered one, never trusted", () => {
    expect(BOLD_STEPS).toEqual([100, 200, 300, 400]);
    expect(coerceBoldStep(250)).toBe(300);
    expect(coerceBoldStep(0)).toBe(100);
    expect(coerceBoldStep(-200)).toBe(100);
    expect(coerceBoldStep(900)).toBe(400);
    expect(coerceBoldStep("200")).toBe(BOLD_STEP_DEFAULT);
    expect(coerceBoldStep(Number.NaN)).toBe(BOLD_STEP_DEFAULT);
    expect(coerceBoldStep(undefined)).toBe(BOLD_STEP_DEFAULT);
  });

  it("the terminal's bold is the General step on whichever weight it draws", () => {
    const p = { ...BASE, codeFontWeight: "300", boldStep: 200 };
    expect(terminalFont(p, false)).toMatchObject({
      weight: "300",
      boldWeight: "500",
    });
    // Its own weight, while its switch is on, takes the same step.
    expect(
      terminalFont(
        { ...p, terminalFontOverride: true, terminalFontWeight: "200" },
        false,
      ),
    ).toMatchObject({ weight: "200", boldWeight: "400" });
  });
});

// The bold step replaces two bold pickers; what a person chose in them is
// carried into the step, never dropped (DL-609 item 2).
describe("migrating saved bold weights to the bold step", () => {
  const from = (entries: Record<string, unknown>) => (k: string) => entries[k];

  it("a saved step is the person's: nothing to migrate", () => {
    expect(
      migrateBoldStep(from({ boldStep: 300, codeFontBoldWeight: "900" })),
    ).toBeNull();
  });

  it("nothing saved, or Auto saved, takes the shipped step", () => {
    expect(migrateBoldStep(from({}))).toBe(BOLD_STEP_DEFAULT);
    expect(
      migrateBoldStep(
        from({ codeFontWeight: "300", codeFontBoldWeight: "auto" }),
      ),
    ).toBe(BOLD_STEP_DEFAULT);
  });

  it("a chosen bold weight becomes the step that draws it again", () => {
    expect(
      migrateBoldStep(
        from({ codeFontWeight: "300", codeFontBoldWeight: "600" }),
      ),
    ).toBe(300);
    // Saved before the weight default moved: an unsaved weight was Normal.
    expect(migrateBoldStep(from({ codeFontBoldWeight: "bold" }))).toBe(300);
    expect(
      migrateBoldStep(
        from({ codeFontWeight: "200", codeFontBoldWeight: "600" }),
      ),
    ).toBe(400);
  });

  it("a terminal's own bold counts only while its own font was on", () => {
    const terminal = {
      terminalFontWeight: "300",
      terminalFontBoldWeight: "500",
    };
    expect(
      migrateBoldStep(from({ ...terminal, terminalFontOverride: true })),
    ).toBe(200);
    expect(
      migrateBoldStep(from({ ...terminal, terminalFontOverride: false })),
    ).toBe(BOLD_STEP_DEFAULT);
    // The General choice is the one every surface draws with, so it wins.
    expect(
      migrateBoldStep(
        from({
          ...terminal,
          terminalFontOverride: true,
          codeFontWeight: "300",
          codeFontBoldWeight: "bold",
        }),
      ),
    ).toBe(400);
  });

  it("a bold no heavier than its text keeps the smallest step, still bold", () => {
    expect(
      migrateBoldStep(
        from({ codeFontWeight: "500", codeFontBoldWeight: "300" }),
      ),
    ).toBe(100);
  });

  it("a stored bold weight no picker offered is Auto, never trusted", () => {
    expect(
      migrateBoldStep(from({ codeFontWeight: "300", codeFontBoldWeight: "x" })),
    ).toBe(BOLD_STEP_DEFAULT);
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
  it("blank is the system face", () => {
    expect(uiFontStack("  ")).toBe("system-ui, -apple-system, sans-serif");
  });
  it("one name is quoted, and a stray quote cannot end it early", () => {
    expect(uiFontStack('Atkinson "Hyperlegible')).toBe(
      '"Atkinson Hyperlegible", system-ui, -apple-system, sans-serif',
    );
  });
  it("a full stack is kept, with the system chain last", () => {
    expect(uiFontStack("Lexend, Arial")).toBe(
      "Lexend, Arial, system-ui, -apple-system, sans-serif",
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
