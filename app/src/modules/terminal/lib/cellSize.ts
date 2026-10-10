import type { Terminal } from "@xterm/xterm";

type Size = { width: number; height: number };

type Core = {
  _renderService?: { dimensions?: { css?: { cell?: Size } } };
  _charSizeService?: Size & { hasValidSize?: boolean };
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
 * One glyph of the terminal's font as the page lays it out, before the cell's
 * snap to device pixels and its letter spacing. Null until measured.
 */
export function glyphSize(term: Terminal): Size | null {
  const glyph = core(term)?._charSizeService;
  if (!glyph || !(glyph.width > 0) || !(glyph.height > 0)) return null;
  return glyph;
}
