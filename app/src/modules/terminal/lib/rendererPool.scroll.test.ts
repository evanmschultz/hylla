// @vitest-environment jsdom

import { cleanup } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  fitMeasures,
  installTerminalHost,
  layOutCells,
  mountSession,
  parsed,
} from "../terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.answer = shells.answering(() => null);

installTerminalHost();
/** A face whose glyph is 0.6 px wide and 1.25 px tall per px of font. */
layOutCells((font: number) => ({ width: 0.6 * font, height: 1.25 * font }));
/** A pane whose fit keeps 40x20 at either font, as a small font step does. */
fitMeasures({ cols: 40, rows: 20 });

const pool = await import("./rendererPool");
const session = await import("./useTerminalSession");

afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
});

const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));

const FONT = {
  family: "monospace",
  weight: "normal",
  boldWeight: "bold",
  letterSpacing: 0,
};

describe("a desktop font change that keeps the pane's rows", () => {
  it("leaves a drag back into the history moving exactly the rows asked", async () => {
    await mountSession(1);
    const slot = pool.getSlotForLeaf(1);
    if (!slot) throw new Error("leaf 1 has no grid");
    pool.applyTerminalFont({ ...FONT, size: 20 });
    expect(slot.term.rows).toBe(20);
    slot.term.write("history\r\n".repeat(200));
    await parsed(slot.term);
    await frame();
    await frame();
    const bottom = slot.term.buffer.active.viewportY;
    expect(bottom).toBeGreaterThan(30);

    pool.applyTerminalFont({ ...FONT, size: 10 });
    expect(slot.term.options.fontSize).toBe(10);
    expect(slot.term.rows).toBe(20);
    slot.term.scrollLines(-10);
    expect(slot.term.buffer.active.viewportY).toBe(bottom - 10);
  });
});
