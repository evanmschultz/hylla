// @vitest-environment jsdom

import { Terminal } from "@xterm/xterm";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  installTerminalHost,
  slotAdapter,
  slotParams,
} from "../terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

installTerminalHost();
const {
  acquireSlot,
  configureRendererPool,
  focusSlot,
  focusSlotOnShow,
  releaseSlot,
} = await import("./rendererPool");

/** Which leaf each terminal is showing, as the test bound it. */
const leafOf = new Map<Terminal, number>();
/** Every focus xterm was asked for, by the leaf its terminal shows. */
const focusCalls = vi.spyOn(Terminal.prototype, "focus");
const focused = () =>
  focusCalls.mock.contexts.map((t) => leafOf.get(t as Terminal));

beforeAll(() => {
  // Every leaf here is the one its tab shows, so the pool would focus it.
  configureRendererPool(slotAdapter({ isLeafFocused: () => true }));
});

afterEach(() => {
  vi.unstubAllEnvs();
  focusCalls.mockClear();
});

/** Binds a leaf to a slot, as a terminal tab coming on screen does. */
function show(leafId: number) {
  const { term } = acquireSlot(slotParams(leafId));
  leafOf.set(term, leafId);
}

/** The pool unhides a new slot two frames on, then focuses it. */
const twoFrames = () =>
  new Promise<void>((r) =>
    requestAnimationFrame(() => requestAnimationFrame(() => r())),
  );

describe("a terminal coming on screen", () => {
  it("on the desktop, takes focus so typing starts at once", async () => {
    vi.stubEnv("MODE", "production");
    show(11);
    focusSlotOnShow(11);
    await twoFrames();
    await twoFrames();
    expect(focused()).toContain(11);
  });

  it("on the phone, waits for a tap: focus would raise the keyboard", async () => {
    vi.stubEnv("MODE", "mobile");
    show(12);
    focusSlotOnShow(12);
    await twoFrames();
    await twoFrames();
    expect(focused()).toEqual([]);
  });

  it("on the phone, coming back to a terminal waits for a tap too", async () => {
    vi.stubEnv("MODE", "mobile");
    show(14);
    await twoFrames();
    releaseSlot(14);
    // The slot kept this leaf's screen, so it comes back the quick way.
    show(14);
    await twoFrames();
    expect(focused()).toEqual([]);
    vi.stubEnv("MODE", "production");
    releaseSlot(14);
    show(14);
    expect(focused()).toEqual([14]);
  });

  it("on the phone, a tap into it still focuses it", () => {
    vi.stubEnv("MODE", "mobile");
    show(13);
    focusSlot(13);
    expect(focused()).toEqual([13]);
  });
});
