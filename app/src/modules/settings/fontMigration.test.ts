import { beforeEach, describe, expect, it, vi } from "vitest";

const db = vi.hoisted(() => ({
  entries: [] as [string, unknown][],
  writes: [] as [string, unknown][],
  saves: 0,
}));
const build = vi.hoisted(() => ({ phone: false }));

vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async set(key: string, value: unknown) {
      db.writes.push([key, value]);
    },
    async save() {
      db.saves++;
    },
    async entries() {
      return db.entries;
    },
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));
vi.mock("./settingsSheet", () => ({ isPhoneBuild: () => build.phone }));

const { loadPreferences, terminalBaseFontSize, terminalFontBoldWeightOf } =
  await import("./store");
const { editorFontSize, FONT_SIZE_DEFAULT } = await import("./fontSettings");

beforeEach(() => {
  db.entries = [];
  db.writes = [];
  db.saves = 0;
  build.phone = false;
});

describe("loading settings saved before the General font", () => {
  it("keeps a saved terminal size by turning its override on, and says it ran", async () => {
    db.entries = [["terminalFontSize", 17]];
    const prefs = await loadPreferences();
    expect(prefs.terminalFontOverride).toBe(true);
    expect(terminalBaseFontSize(prefs)).toBe(17);
    expect(db.writes).toEqual([
      ["boldStep", 100],
      ["terminalFontOverride", true],
      ["editorFontOverride", false],
      ["fontSettingsVersion", 1],
      ["terminalFontNotice", true],
    ]);
    expect(db.saves).toBe(2);
  });

  it("a switch the upgrade turned on is flagged for Settings to say so once", async () => {
    // The old default, which the General default no longer is.
    db.entries = [["terminalFontSize", 14]];
    const prefs = await loadPreferences();
    expect(prefs.terminalFontNotice).toBe(true);
    expect(terminalBaseFontSize(prefs)).toBe(14);
  });

  it("nothing to say when the upgrade left the switch off", async () => {
    db.entries = [["terminalFontSize", FONT_SIZE_DEFAULT]];
    const prefs = await loadPreferences();
    expect(prefs.terminalFontNotice).toBe(false);
    expect(db.writes).not.toContainEqual(["terminalFontNotice", true]);
  });

  it("nothing to say when the switch was already the user's", async () => {
    db.entries = [
      ["terminalFontSize", 17],
      ["terminalFontOverride", true],
    ];
    const prefs = await loadPreferences();
    expect(prefs.terminalFontNotice).toBe(false);
  });

  it("once said, it stays said", async () => {
    db.entries = [
      ["fontSettingsVersion", 1],
      ["terminalFontOverride", true],
      ["terminalFontNotice", false],
    ];
    const prefs = await loadPreferences();
    expect(prefs.terminalFontNotice).toBe(false);
  });

  it("keeps a saved editor size the same way", async () => {
    db.entries = [["editorFontSize", 16]];
    const prefs = await loadPreferences();
    expect(prefs.editorFontOverride).toBe(true);
    expect(editorFontSize(prefs)).toBe(16);
  });

  it("the phone keeps its own saved size", async () => {
    build.phone = true;
    db.entries = [["phoneTerminalFontSize", 11]];
    const prefs = await loadPreferences();
    expect(terminalBaseFontSize(prefs)).toBe(11);
  });

  it("never overwrites a switch the user already set", async () => {
    db.entries = [
      ["terminalFontSize", 17],
      ["terminalFontOverride", false],
    ];
    const prefs = await loadPreferences();
    expect(prefs.terminalFontOverride).toBe(false);
    expect(db.writes).not.toContainEqual(["terminalFontOverride", true]);
  });

  it("runs once: a migrated store is read, never written", async () => {
    db.entries = [
      ["fontSettingsVersion", 1],
      ["boldStep", 200],
      ["terminalFontSize", 17],
      ["fontSize", 20],
    ];
    const prefs = await loadPreferences();
    expect(db.writes).toEqual([]);
    expect(prefs.terminalFontOverride).toBe(false);
    expect(terminalBaseFontSize(prefs)).toBe(20);
    expect(prefs.boldStep).toBe(200);
  });
});

// DL-609 item 2: one bold step replaces the two bold pickers.
describe("loading bold weights saved before the bold step", () => {
  it("a chosen bold becomes the step that draws it again, and the old key stays", async () => {
    db.entries = [
      ["fontSettingsVersion", 1],
      ["codeFontWeight", "300"],
      ["codeFontBoldWeight", "500"],
    ];
    const prefs = await loadPreferences();
    expect(prefs.boldStep).toBe(200);
    expect(terminalFontBoldWeightOf(prefs)).toBe("500");
    // Written once; the retired key is never deleted.
    expect(db.writes).toEqual([["boldStep", 200]]);
  });

  it("Auto, the old +300, takes the shipped thin step", async () => {
    db.entries = [
      ["fontSettingsVersion", 1],
      ["codeFontWeight", "300"],
      ["codeFontBoldWeight", "auto"],
    ];
    const prefs = await loadPreferences();
    expect(prefs.boldStep).toBe(100);
    expect(terminalFontBoldWeightOf(prefs)).toBe("400");
  });

  it("a stored step no picker offers reads as the nearest offered one", async () => {
    db.entries = [
      ["fontSettingsVersion", 1],
      ["boldStep", 1000],
    ];
    expect((await loadPreferences()).boldStep).toBe(400);
  });
});
