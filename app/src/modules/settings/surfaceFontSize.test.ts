import { beforeEach, describe, expect, it, vi } from "vitest";

// The settings file as the app store keeps it: what `set` writes, `get` reads.
const saved = vi.hoisted(() => ({
  map: new Map<string, unknown>(),
  writes: [] as [string, unknown][],
}));
const build = vi.hoisted(() => ({ phone: false }));

vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async get(key: string) {
      return saved.map.get(key);
    },
    async set(key: string, value: unknown) {
      saved.map.set(key, value);
      saved.writes.push([key, value]);
    },
    async save() {},
    async entries() {
      return [...saved.map.entries()];
    },
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));
vi.mock("./settingsSheet", () => ({ isPhoneBuild: () => build.phone }));

beforeEach(() => {
  saved.map = new Map();
  saved.writes = [];
  build.phone = false;
});

// DL-598 R6: one way to give any surface its own size, or hand it back.
describe("a surface's own size", () => {
  it("is kept per surface, and clearing one leaves the others", async () => {
    const store = await import("./store");
    await store.setSurfaceFontSize("board", 15);
    await store.setSurfaceFontSize("sidebar", 13);
    expect(saved.map.get("surfaceFontSizes")).toEqual({
      board: 15,
      sidebar: 13,
    });
    await store.setSurfaceFontSize("board", null);
    expect(saved.map.get("surfaceFontSizes")).toEqual({ sidebar: 13 });
  });

  it("clamps a size to the range the picker offers", async () => {
    const store = await import("./store");
    await store.setSurfaceFontSize("board", 400);
    expect(saved.map.get("surfaceFontSizes")).toEqual({ board: 24 });
  });

  // The developer's saved state: a terminal size kept while its switch is
  // off. It loads unchanged and still follows General.
  it("an existing saved override loads unchanged", async () => {
    saved.map.set("fontSettingsVersion", 1);
    saved.map.set("fontSize", 11);
    saved.map.set("terminalFontSize", 12);
    saved.map.set("terminalFontOverride", false);
    const store = await import("./store");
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
    expect(saved.writes).toEqual([["boldStep", 100]]);
  });
});
