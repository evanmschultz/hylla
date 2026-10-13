// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { answerIpc, type Disk, freshStore, writes } from "./store.test-support";

afterEach(() => {
  clearMocks();
  vi.unstubAllEnvs();
  vi.resetModules();
});

/** The real desktop store over settings rows `rows`, at Tauri's IPC. */
async function desktopStore(rows: Record<string, unknown> = {}) {
  const disk: Disk = { desktop: { ...rows }, files: {} };
  const calls = answerIpc(disk);
  const store = await freshStore("desktop");
  return { store, disk, written: () => writes(calls) };
}

// DL-598 R6: one way to give any surface its own size, or hand it back.
describe("a surface's own size", () => {
  it("is kept per surface, and clearing one leaves the others", async () => {
    const { store, disk } = await desktopStore();
    await store.setSurfaceFontSize("board", 15);
    await store.setSurfaceFontSize("sidebar", 13);
    expect(disk.desktop.surfaceFontSizes).toEqual({
      board: 15,
      sidebar: 13,
    });
    await store.setSurfaceFontSize("board", null);
    expect(disk.desktop.surfaceFontSizes).toEqual({ sidebar: 13 });
  });

  it("clamps a size to the range the picker offers", async () => {
    const { store, disk } = await desktopStore();
    await store.setSurfaceFontSize("board", 400);
    expect(disk.desktop.surfaceFontSizes).toEqual({ board: 24 });
  });

  // The developer's saved state: a terminal size kept while its switch is
  // off. It loads unchanged and still follows General.
  it("an existing saved override loads unchanged", async () => {
    const { store, written } = await desktopStore({
      fontSettingsVersion: 1,
      fontSize: 11,
      terminalFontSize: 12,
      terminalFontOverride: false,
    });
    const prefs = await store.loadPreferences();
    expect({
      terminalFontOverride: prefs.terminalFontOverride,
      terminalFontSize: prefs.terminalFontSize,
      surfaceFontSizes: prefs.surfaceFontSizes,
    }).toEqual({
      terminalFontOverride: false,
      terminalFontSize: 12,
      surfaceFontSizes: {},
    });
    // Only the bold step, once, which this store never had.
    expect(written()).toEqual([["boldStep", 100]]);
  });
});
