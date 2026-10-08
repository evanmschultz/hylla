// @vitest-environment jsdom

import { beforeAll, describe, expect, it, vi } from "vitest";
import {
  bufferText,
  installTerminalHost,
  parsed,
  slotAdapter,
  slotParams,
} from "../terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

const kicks: number[] = [];

installTerminalHost();
const { acquireSlot, configureRendererPool } = await import("./rendererPool");

beforeAll(() => {
  configureRendererPool(
    slotAdapter({
      resolveLeaf: (leafId) => ({
        writeToPty() {},
        inputRefusal: () => null,
        resizePty() {},
        kickPty: () => {
          kicks.push(leafId);
        },
      }),
    }),
  );
});

/**
 * A leaf coming back on screen after its slot was taken: the screen it had
 * then, and what arrived for it since. Returns what the terminal shows.
 */
async function comeBack(leafId: number, ownsSize: boolean): Promise<string> {
  kicks.length = 0;
  const { term } = acquireSlot(
    slotParams(leafId, {
      snapshot: "SCREEN-AT-9AM",
      altScreen: true,
      drainRing: (write) => write(new TextEncoder().encode("OUTPUT-SINCE-9AM")),
      ownsSize,
    }),
  );
  await parsed(term);
  return bufferText(term);
}

describe("a full-screen program's leaf coming back on screen", () => {
  it("a mirrored leaf draws everything that arrived while it had no slot", async () => {
    // It cannot make the program redraw: the computer owns the terminal's
    // size. Dropping what arrived leaves the screen from when the slot was
    // taken, hours old, under a terminal that still takes typing.
    const shown = await comeBack(41, false);
    expect(shown).toContain("SCREEN-AT-9AMOUTPUT-SINCE-9AM");
    expect(kicks).toEqual([]);
  });

  it("a leaf that owns its size drops it and makes the program redraw", async () => {
    const shown = await comeBack(42, true);
    // Control: the screen it had is drawn, so the missing output is dropped.
    expect(shown).toContain("SCREEN-AT-9AM");
    expect(shown).not.toContain("OUTPUT-SINCE-9AM");
    expect(kicks).toEqual([42]);
  });
});
