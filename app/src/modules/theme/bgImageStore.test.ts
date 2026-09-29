import { describe, expect, it } from "vitest";
import { type BgImageCarry, carryLegacyBgImages } from "./bgImageStore";

function blob(text: string): Blob {
  return new Blob([text]);
}

/** Two databases as maps; `legacy` is `null` when the old one never existed. */
function databases(
  legacy: Map<string, Blob> | null,
  current = new Map<string, Blob>(),
  failPut = false,
) {
  const state = { legacy, current };
  const carry: BgImageCarry = {
    readLegacy: async () => (state.legacy ? [...state.legacy.entries()] : null),
    putMissing: async (images) => {
      if (failPut) throw new Error("quota");
      for (const [id, b] of images) {
        if (!state.current.has(id)) state.current.set(id, b);
      }
    },
    deleteLegacy: async () => {
      state.legacy = null;
    },
  };
  return { state, carry };
}

describe("background images the forked app saved", () => {
  it("are moved into the current database, and the old one is deleted", async () => {
    const old = blob("old");
    const { state, carry } = databases(new Map([["a", old]]));
    await carryLegacyBgImages(carry);
    expect(state.current.get("a")).toBe(old);
    expect(state.legacy).toBeNull();
  });

  it("lose to an image already in the current database", async () => {
    const mine = blob("mine");
    const { state, carry } = databases(
      new Map([["a", blob("old")]]),
      new Map([["a", mine]]),
    );
    await carryLegacyBgImages(carry);
    expect(state.current.get("a")).toBe(mine);
  });

  it("stay in the old database when the copy fails", async () => {
    const { state, carry } = databases(
      new Map([["a", blob("old")]]),
      undefined,
      true,
    );
    await expect(carryLegacyBgImages(carry)).rejects.toThrow("quota");
    expect(state.legacy?.has("a")).toBe(true);
  });

  it("do nothing when there never was an old database", async () => {
    const { state, carry } = databases(null);
    await carryLegacyBgImages(carry);
    expect(state.current.size).toBe(0);
  });
});
