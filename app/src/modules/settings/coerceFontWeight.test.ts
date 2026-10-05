import { beforeEach, describe, expect, it, vi } from "vitest";

const stored = vi.hoisted(() => ({ entries: [] as [string, unknown][] }));

vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async set() {},
    async save() {},
    async entries() {
      return stored.entries;
    },
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));

const {
  coerceFontWeight,
  loadPreferences,
  FONT_WEIGHTS: TERMINAL_FONT_WEIGHTS,
} = await import("./store");

beforeEach(() => {
  stored.entries = [];
});

describe("coerceFontWeight", () => {
  it("keeps supported weights", () => {
    for (const w of ["100", "200", "300", "normal", "500", "600", "bold"]) {
      expect(coerceFontWeight(w)).toBe(w);
    }
  });

  it("trims surrounding whitespace", () => {
    expect(coerceFontWeight("  bold  ")).toBe("bold");
  });

  it("falls back to normal for unsupported or empty values", () => {
    expect(coerceFontWeight("")).toBe("normal");
    expect(coerceFontWeight("900")).toBe("normal");
    expect(coerceFontWeight("heavy")).toBe("normal");
  });

  // A weight the picker offers but the allowlist drops snaps back on reload.
  it("accepts every weight the picker offers", () => {
    for (const w of TERMINAL_FONT_WEIGHTS) {
      expect(coerceFontWeight(w.value)).toBe(w.value);
    }
  });

  it("the picker offers the thin weights", () => {
    const offered = TERMINAL_FONT_WEIGHTS.map((w) => w.value);
    expect(offered).toEqual(expect.arrayContaining(["100", "200", "300"]));
  });

  it("a stored thin weight survives reload", async () => {
    stored.entries = [["terminalFontWeight", "200"]];
    const prefs = await loadPreferences();
    expect(prefs.terminalFontWeight).toBe("200");
  });

  it("the General code weight is read through the same list, normal when unset", async () => {
    stored.entries = [["codeFontWeight", "100"]];
    expect((await loadPreferences()).codeFontWeight).toBe("100");
    stored.entries = [["codeFontWeight", "900"]];
    expect((await loadPreferences()).codeFontWeight).toBe("normal");
    stored.entries = [];
    expect((await loadPreferences()).codeFontWeight).toBe("normal");
  });
});
