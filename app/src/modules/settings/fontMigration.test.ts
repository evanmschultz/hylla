// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { answerIpc, type Disk, freshStore, writes } from "./store.test-support";

afterEach(() => {
  clearMocks();
  vi.unstubAllEnvs();
  vi.resetModules();
});

/**
 * The real store loading `rows` as a build's settings hold them, over Tauri's
 * IPC: the desktop's settings.db rows, or the phone's own settings file.
 */
async function load(
  rows: Record<string, unknown>,
  build: "desktop" | "mobile" = "desktop",
) {
  const disk: Disk =
    build === "desktop"
      ? { desktop: { ...rows }, files: {} }
      : { desktop: {}, files: { "hylla-settings.json": { ...rows } } };
  const calls = answerIpc(disk);
  const store = await freshStore(build);
  const fonts = await import("./fontSettings");
  const prefs = await store.loadPreferences();
  return { prefs, store, fonts, disk, written: () => writes(calls) };
}

describe("loading settings saved before the General font", () => {
  it("keeps a saved terminal size by turning its override on, and says it ran", async () => {
    const { prefs, store, disk, written } = await load({
      terminalFontSize: 17,
    });
    expect(prefs.terminalFontOverride).toBe(true);
    expect(store.terminalBaseFontSize(prefs)).toBe(17);
    expect(written()).toEqual([
      ["boldStep", 100],
      ["terminalFontOverride", true],
      ["editorFontOverride", false],
      ["fontSettingsVersion", 1],
      ["terminalFontNotice", true],
    ]);
    // Every write is stored: a relaunch reads the migrated rows.
    expect(disk.desktop).toMatchObject({
      terminalFontSize: 17,
      terminalFontOverride: true,
      fontSettingsVersion: 1,
    });
  });

  it("a switch the upgrade turned on is flagged for Settings to say so once", async () => {
    // The old default, which the General default no longer is.
    const { prefs, store } = await load({ terminalFontSize: 14 });
    expect(prefs.terminalFontNotice).toBe(true);
    expect(store.terminalBaseFontSize(prefs)).toBe(14);
  });

  it("nothing to say when the upgrade left the switch off", async () => {
    const { FONT_SIZE_DEFAULT } = await import("./fontSettings");
    const { prefs, written } = await load({
      terminalFontSize: FONT_SIZE_DEFAULT,
    });
    expect(prefs.terminalFontNotice).toBe(false);
    expect(written()).not.toContainEqual(["terminalFontNotice", true]);
  });

  it("nothing to say when the switch was already the user's", async () => {
    const { prefs } = await load({
      terminalFontSize: 17,
      terminalFontOverride: true,
    });
    expect(prefs.terminalFontNotice).toBe(false);
  });

  it("once said, it stays said", async () => {
    const { prefs } = await load({
      fontSettingsVersion: 1,
      terminalFontOverride: true,
      terminalFontNotice: false,
    });
    expect(prefs.terminalFontNotice).toBe(false);
  });

  it("keeps a saved editor size the same way", async () => {
    const { prefs, fonts } = await load({ editorFontSize: 16 });
    expect(prefs.editorFontOverride).toBe(true);
    expect(fonts.editorFontSize(prefs)).toBe(16);
  });

  it("the phone keeps its own saved size", async () => {
    const { prefs, store } = await load(
      { phoneTerminalFontSize: 11 },
      "mobile",
    );
    expect(store.terminalBaseFontSize(prefs)).toBe(11);
  });

  it("never overwrites a switch the user already set", async () => {
    const { prefs, written } = await load({
      terminalFontSize: 17,
      terminalFontOverride: false,
    });
    expect(prefs.terminalFontOverride).toBe(false);
    expect(written()).not.toContainEqual(["terminalFontOverride", true]);
  });

  it("runs once: a migrated store is read, never written", async () => {
    const { prefs, store, written } = await load({
      fontSettingsVersion: 1,
      boldStep: 200,
      terminalFontSize: 17,
      fontSize: 20,
    });
    expect(written()).toEqual([]);
    expect(prefs.terminalFontOverride).toBe(false);
    expect(store.terminalBaseFontSize(prefs)).toBe(20);
    expect(prefs.boldStep).toBe(200);
  });
});

// DL-609 item 2: one bold step replaces the two bold pickers.
describe("loading bold weights saved before the bold step", () => {
  it("a chosen bold becomes the step that draws it again, and the old key stays", async () => {
    const { prefs, store, disk, written } = await load({
      fontSettingsVersion: 1,
      codeFontWeight: "300",
      codeFontBoldWeight: "500",
    });
    expect(prefs.boldStep).toBe(200);
    expect(store.terminalFontBoldWeightOf(prefs)).toBe("500");
    // Written once; the retired key is never deleted.
    expect(written()).toEqual([["boldStep", 200]]);
    expect(disk.desktop.codeFontBoldWeight).toBe("500");
  });

  it("Auto, the old +300, takes the shipped thin step", async () => {
    const { prefs, store } = await load({
      fontSettingsVersion: 1,
      codeFontWeight: "300",
      codeFontBoldWeight: "auto",
    });
    expect(prefs.boldStep).toBe(100);
    expect(store.terminalFontBoldWeightOf(prefs)).toBe("400");
  });

  it("a stored step no picker offers reads as the nearest offered one", async () => {
    const { prefs } = await load({ fontSettingsVersion: 1, boldStep: 1000 });
    expect(prefs.boldStep).toBe(400);
  });
});
