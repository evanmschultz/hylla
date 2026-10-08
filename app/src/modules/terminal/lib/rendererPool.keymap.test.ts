// @vitest-environment jsdom

import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  installTerminalHost,
  keyHandlerOf,
  parsed,
  recordKeyHandlers,
  slotAdapter,
  slotParams,
} from "../terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

const written: string[] = [];

installTerminalHost();
recordKeyHandlers();
const { acquireSlot, configureRendererPool } = await import("./rendererPool");

beforeAll(() => {
  configureRendererPool(
    slotAdapter({
      resolveLeaf: () => ({
        writeToPty: (d: string) => written.push(d),
        inputRefusal: () => null,
        resizePty() {},
        kickPty() {},
      }),
    }),
  );
});

function bind(leafId: number) {
  return acquireSlot(slotParams(leafId)).term;
}

const optRight = () =>
  new KeyboardEvent("keydown", {
    altKey: true,
    key: "ArrowRight",
    code: "ArrowRight",
  });

// The rewrite is only real if the pool feeds it the slot's live buffer.
describe("the pool's key handler reads the slot's screen", () => {
  it("rewrites for a shell prompt", () => {
    written.length = 0;
    const term = bind(1);
    expect(keyHandlerOf(term)(optRight())).toBe(false);
    expect(written).toEqual(["\x1bf"]);
  });

  it("hands native keys to a TUI on the alternate screen", async () => {
    const term = bind(2);
    // What a full-screen program writes as it starts.
    term.write("\x1b[?1049h");
    await parsed(term);
    expect(term.buffer.active.type).toBe("alternate");
    written.length = 0;
    expect(keyHandlerOf(term)(optRight())).toBe(true);
    expect(written).toEqual([]);
  });
});

const space = () =>
  new KeyboardEvent("keydown", { key: " ", code: "Space", cancelable: true });

// Wiring only; phoneTyping.test.ts drives a real xterm through the taps.
describe("the pool's key handler and the phone's typing", () => {
  afterEach(() => vi.unstubAllEnvs());

  it("the phone build types a space from its keydown and cancels it", () => {
    vi.stubEnv("MODE", "mobile");
    const term = bind(3);
    written.length = 0;
    const e = space();
    expect(keyHandlerOf(term)(e)).toBe(false);
    expect(e.defaultPrevented).toBe(true);
    expect(written).toEqual([" "]);
  });

  it("the desktop leaves the space to xterm, as before", () => {
    vi.stubEnv("MODE", "production");
    const term = bind(4);
    written.length = 0;
    const e = space();
    expect(keyHandlerOf(term)(e)).toBe(true);
    expect(e.defaultPrevented).toBe(false);
    expect(written).toEqual([]);
  });
});
