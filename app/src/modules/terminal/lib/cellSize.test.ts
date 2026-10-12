// @vitest-environment jsdom

import { Terminal } from "@xterm/xterm";
import { afterEach, describe, expect, it } from "vitest";
import {
  installTerminalHost,
  layOutCells,
  parsed,
  remeasure,
} from "../terminalBoundary.test-support";
import { resyncScrollArea } from "./cellSize";

installTerminalHost();
/** A face whose glyph is 0.6 px wide and 1.25 px tall per px of font. */
layOutCells((font: number) => ({ width: 0.6 * font, height: 1.25 * font }));

const made: Terminal[] = [];

afterEach(() => {
  for (const t of made.splice(0)) t.dispose();
  document.body.replaceChildren();
});

const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));

function opened(): Terminal {
  const host = document.createElement("div");
  document.body.append(host);
  const term = new Terminal({ cols: 40, rows: 20, fontSize: 20 });
  made.push(term);
  term.open(host);
  return term;
}

/**
 * A real xterm 200 lines deep, showing its newest line, with the scroll offset
 * xterm places a frame after output.
 */
async function withHistory(): Promise<Terminal> {
  const term = opened();
  term.write("history\r\n".repeat(200));
  await parsed(term);
  await frame();
  await frame();
  return term;
}

/** A new font on the same grid: no resize for xterm to re-place by. */
function newFontSameRows(term: Terminal, size: number): void {
  const rows = term.rows;
  term.options.fontSize = size;
  remeasure(term);
  expect(term.rows).toBe(rows);
}

type Viewport = { _sync?: unknown; _latestYDisp?: unknown };
const viewportOf = (term: Terminal) =>
  (term as unknown as { _core?: { _viewport?: Viewport } })._core?._viewport;

describe("xterm's history scroll offset after a font change on an unchanged grid", () => {
  it("xterm still has the viewport sync the resync calls", () => {
    // An xterm bump that renames these turns the fix into a throw, and this
    // names which member went.
    const viewport = viewportOf(opened());
    expect(viewport).toBeDefined();
    expect(typeof viewport?._sync).toBe("function");
  });

  it("left alone, a drag back into the history moves the wrong rows", async () => {
    // The control: the pinned xterm still has the bug the resync exists for.
    // When this fails, xterm re-places the offset itself and the resync can go.
    const term = await withHistory();
    const bottom = term.buffer.active.viewportY;
    newFontSameRows(term, 10);
    term.scrollLines(-10);
    expect(term.buffer.active.viewportY).not.toBe(bottom - 10);
  });

  it("after a resync, scrolling N rows back moves exactly N rows", async () => {
    const term = await withHistory();
    const bottom = term.buffer.active.viewportY;
    expect(bottom).toBeGreaterThan(30);
    newFontSameRows(term, 10);
    resyncScrollArea(term);
    term.scrollLines(-10);
    expect(term.buffer.active.viewportY).toBe(bottom - 10);
    // And on a larger font, from where it now stands.
    newFontSameRows(term, 30);
    resyncScrollArea(term);
    term.scrollLines(-7);
    expect(term.buffer.active.viewportY).toBe(bottom - 17);
    term.scrollToBottom();
    expect(term.buffer.active.viewportY).toBe(bottom);
  });

  it("an opened terminal whose viewport lost its sync throws, not a silent no-op", () => {
    const term = opened();
    const viewport = viewportOf(term) as Viewport;
    viewport._sync = undefined;
    expect(() => resyncScrollArea(term)).toThrow(/scroll sync/);
  });

  it("a terminal not yet opened has nothing to resync", () => {
    const term = new Terminal({ cols: 40, rows: 20 });
    made.push(term);
    expect(() => resyncScrollArea(term)).not.toThrow();
  });
});
