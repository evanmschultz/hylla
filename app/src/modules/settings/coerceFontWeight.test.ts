// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { answerIpc, freshStore } from "./store.test-support";

afterEach(() => {
  clearMocks();
  vi.unstubAllEnvs();
  vi.resetModules();
});

/** The real store over a desktop whose settings rows are `rows`. */
async function storeHolding(rows: Record<string, unknown> = {}) {
  answerIpc({ desktop: { ...rows }, files: {} });
  return freshStore("desktop");
}

describe("coerceFontWeight", () => {
  it("keeps supported weights", async () => {
    const { coerceFontWeight } = await storeHolding();
    for (const w of ["100", "200", "300", "normal", "500", "600", "bold"]) {
      expect(coerceFontWeight(w)).toBe(w);
    }
  });

  it("trims surrounding whitespace", async () => {
    const { coerceFontWeight } = await storeHolding();
    expect(coerceFontWeight("  bold  ")).toBe("bold");
  });

  // DL-609 item 2: the shipped weight is Light.
  it("falls back to the shipped Light for unsupported or empty values", async () => {
    const { coerceFontWeight } = await storeHolding();
    expect(coerceFontWeight("")).toBe("300");
    expect(coerceFontWeight("900")).toBe("300");
    expect(coerceFontWeight("heavy")).toBe("300");
  });

  // A weight the picker offers but the allowlist drops snaps back on reload.
  it("accepts every weight the picker offers", async () => {
    const { coerceFontWeight, FONT_WEIGHTS } = await storeHolding();
    for (const w of FONT_WEIGHTS) {
      expect(coerceFontWeight(w.value)).toBe(w.value);
    }
  });

  it("the picker offers the thin weights", async () => {
    const { FONT_WEIGHTS } = await storeHolding();
    const offered = FONT_WEIGHTS.map((w) => w.value);
    expect(offered).toEqual(expect.arrayContaining(["100", "200", "300"]));
  });

  it("a stored thin weight survives reload", async () => {
    const store = await storeHolding({ terminalFontWeight: "200" });
    const prefs = await store.loadPreferences();
    expect(prefs.terminalFontWeight).toBe("200");
  });

  it("the General code weight is read through the same list, Light when unset", async () => {
    const read = async (rows: Record<string, unknown>) =>
      (await (await storeHolding(rows)).loadPreferences()).codeFontWeight;
    expect(await read({ codeFontWeight: "100" })).toBe("100");
    expect(await read({ codeFontWeight: "900" })).toBe("300");
    expect(await read({})).toBe("300");
    // A saved Normal is the person's, and stays.
    expect(await read({ codeFontWeight: "normal" })).toBe("normal");
  });
});
