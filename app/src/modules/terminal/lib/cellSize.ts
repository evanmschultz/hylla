import type { Terminal } from "@xterm/xterm";

type Size = { width: number; height: number };

type Viewport = {
  _latestYDisp?: number;
  _sync?: (ydisp?: number) => void;
};

type Core = {
  _renderService?: { dimensions?: { css?: { cell?: Size } } };
  _charSizeService?: Size & { hasValidSize?: boolean };
  _viewport?: Viewport;
};

/** xterm 6.0.0 says neither size through its public API. */
function core(term: Terminal): Core | undefined {
  return (term as unknown as { _core?: Core })._core;
}

/**
 * The cell as drawn now, in CSS px. Null until the renderer has measured, so
 * no caller scales off a zero cell.
 */
export function drawnCell(term: Terminal): Size | null {
  const cell = core(term)?._renderService?.dimensions?.css?.cell;
  if (!cell || !(cell.width > 0) || !(cell.height > 0)) return null;
  return cell;
}

/**
 * Puts xterm's scroll area back in step with the cell as drawn now. xterm
 * 6.0.0 keeps the history's scroll offset in pixels and re-reads it only when
 * the buffer scrolls or resizes, never when the font alone changes. Left
 * alone after a new font on an unchanged grid, every `scrollLines` counts
 * rows off pixels of the old cell: a drag back into the history from the
 * newest line moved nowhere, or the wrong number of rows. Forgetting the last
 * row xterm put there makes it place the row it shows now afresh.
 *
 * Reaches into xterm's viewport, which has no public hook; an opened terminal
 * without one throws here rather than silently scrolling the wrong rows again.
 * One not yet opened has no scroll area to be out of step.
 */
export function resyncScrollArea(term: Terminal): void {
  if (!term.element) return;
  const viewport = core(term)?._viewport;
  if (typeof viewport?._sync !== "function") {
    throw new Error(
      "xterm's viewport has no scroll sync to call; the history's scroll offset cannot follow a font change",
    );
  }
  viewport._latestYDisp = undefined;
  viewport._sync();
}

/**
 * One glyph of the terminal's font as the page lays it out, before the cell's
 * snap to device pixels and its letter spacing. Null until measured.
 */
export function glyphSize(term: Terminal): Size | null {
  const glyph = core(term)?._charSizeService;
  if (!glyph || !(glyph.width > 0) || !(glyph.height > 0)) return null;
  return glyph;
}
