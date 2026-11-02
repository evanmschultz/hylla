// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { INK_DISCARD } from "./handwriting";
import { pictureNotRemoved } from "./InkSays";
import { holdKeptInk, resetKeptInkForTests, sentWithInk } from "./keptInk";
import { useLeftInk } from "./leftInk";

// Hylla's own hold and its ink client run for real; only the iPad's plugin
// answers, through Tauri's own IPC mock.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
});

afterEach(() => {
  clearMocks();
  resetKeptInkForTests();
  useLeftInk.setState({ left: [] });
});

/** Every delete the plugin heard, by the iPad path it named. */
function plugin(discard: () => unknown = () => null): string[] {
  const discarded: string[] = [];
  mockIPC((cmd, args) => {
    if (cmd !== INK_DISCARD) throw new Error(`no answer for ${cmd}`);
    discarded.push(String((args as { path: unknown }).path));
    return discard();
  });
  return discarded;
}

const SAVED_A = "/work/hylla/.hylla/attachments/Handwriting a.png";
const SAVED_B = "/work/hylla/.hylla/attachments/Handwriting b.png";
const INK_A = "/data/ink/a.png";
const INK_B = "/data/ink/b.png";

describe("the iPad's copy held until a send carrying it lands", () => {
  // Two sends carrying one path can land at once; the copy can go only once.
  it("two landings in one tick delete it once", async () => {
    const discarded = plugin();
    holdKeptInk(SAVED_A, INK_A);
    await Promise.all([sentWithInk([SAVED_A]), sentWithInk([SAVED_A])]);
    expect(discarded).toEqual([INK_A]);
  });

  it("a landing lets go only the paths it carried", async () => {
    const discarded = plugin();
    holdKeptInk(SAVED_A, INK_A);
    holdKeptInk(SAVED_B, INK_B);
    await sentWithInk([SAVED_B, "/work/hylla/.hylla/attachments/other.png"]);
    expect(discarded).toEqual([INK_B]);
    await sentWithInk([SAVED_A]);
    expect(discarded).toEqual([INK_B, INK_A]);
  });

  it("a landing that carried nothing held deletes nothing", async () => {
    const discarded = plugin();
    holdKeptInk(SAVED_A, INK_A);
    await sentWithInk([]);
    await sentWithInk([SAVED_B]);
    expect(discarded).toEqual([]);
  });

  // The box now carries the later picture under that path, not the earlier.
  it("a later hold of the same desktop path wins", async () => {
    const discarded = plugin();
    holdKeptInk(SAVED_A, INK_A);
    holdKeptInk(SAVED_A, INK_B);
    await sentWithInk([SAVED_A]);
    expect(discarded).toEqual([INK_B]);
  });

  // The send has landed, so a refused delete is told once and stops nothing.
  it("a refused delete says so once, and the next landing is still served", async () => {
    const discarded = plugin(() => {
      throw {
        code: "inkNotRemoved",
        message: "Hylla could not remove the kept picture: busy",
      };
    });
    holdKeptInk(SAVED_A, INK_A);
    holdKeptInk(SAVED_B, INK_B);
    await expect(sentWithInk([SAVED_A])).resolves.toBeUndefined();
    expect(useLeftInk.getState().left.map((l) => l.says)).toEqual([
      pictureNotRemoved("Hylla could not remove the kept picture: busy"),
    ]);
    // Taken once: a refused delete is not tried again by a later landing.
    await sentWithInk([SAVED_A, SAVED_B]);
    expect(discarded).toEqual([INK_A, INK_B]);
  });
});
