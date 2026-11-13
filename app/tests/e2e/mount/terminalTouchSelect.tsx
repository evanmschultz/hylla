/**
 * A phone terminal's grid with the app's own touch selection, for a spec to
 * select in a real engine: a real xterm drawn as the phone draws it (WebGL,
 * cells sized by the page's own measure), the phone's press, drag and mouse
 * handlers on its surface, the phone's key handling for Cmd+C and Escape,
 * and the overlay with the handles and the Copy bar. No text is laid over
 * the grid: that is the old way, mounted by `terminalSelect.tsx`.
 *
 * Everything the program would receive is kept in `window.__sent`.
 *
 * Served by Vite as source, as `terminalSelect.tsx` is.
 */
import "@xterm/xterm/css/xterm.css";
import "@/mobile/phoneSelect.css";
import { ensureMonoFontsLoaded, resolveFontFamily } from "@/lib/fonts";
import { TerminalTouchSelection } from "@/modules/terminal/components/TerminalTouchSelection";
import { installDomCharMeasure } from "@/modules/terminal/lib/charMeasure";
import { trackTerminalPointer } from "@/modules/terminal/lib/pointerSelection";
import { copyOnPhoneKey, wordCellsAt } from "@/modules/terminal/lib/textLayer";
import {
  activeTouchSelection,
  type Cell,
  cellAt,
  endTouchSelectionOnEscape,
  gridOf,
  trackTerminalPress,
} from "@/modules/terminal/lib/touchSelection";
import { trackTouchScroll } from "@/modules/terminal/lib/touchScroll";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import { createRoot } from "react-dom/client";

declare global {
  interface Window {
    __term: Terminal;
    __renderer: "webgl" | "dom";
    /** Everything the terminal sent its program: keys, mouse and wheel reports. */
    __sent: string[];
    /** Long-presses that found no word, each of which offers Paste in the app. */
    __emptyHolds: number;
    /** The held selection's cells, in reading order; null when none. */
    __held: () => {
      start: { line: number; col: number };
      end: { line: number; col: number };
    } | null;
    /** The held selection's two ends as they were made: `b` is the moving one. */
    __ends: () => { a: Cell; b: Cell } | null;
    /** The cell boundary the selection takes for a pointer at (x, y). */
    __cellAt: (x: number, y: number) => Cell | null;
  }
}

/** The grid's size and face; the phone's own defaults when not given. */
export type MountOptions = { cols?: number; rows?: number; fontSize?: number };

/** One drawn row, as the renderer measured it. */
function rowHeight(term: Terminal): number {
  const core = (
    term as unknown as {
      _core: {
        _renderService: { dimensions: { css: { cell: { height: number } } } };
      };
    }
  )._core;
  return core._renderService.dimensions.css.cell.height;
}

export async function mountTerminalTouchSelect(
  lines: string[],
  opts: MountOptions = {},
): Promise<void> {
  const surface = document.createElement("div");
  surface.setAttribute("data-testid", "terminal-surface");
  Object.assign(surface.style, {
    position: "fixed",
    inset: "0",
    zIndex: "40",
    overflow: "hidden",
    background: "var(--background)",
    touchAction: "none",
  });
  const host = document.createElement("div");
  host.style.cssText = "width:100%;height:100%;";
  surface.append(host);
  document.body.append(surface);
  const overlay = document.createElement("div");
  document.body.append(overlay);

  // Measured on the face the grid draws, as the app's own session waits for.
  await ensureMonoFontsLoaded();
  await document.fonts.ready;

  const term = new Terminal({
    cols: opts.cols ?? 40,
    rows: opts.rows ?? 20,
    scrollback: 1000,
    fontSize: opts.fontSize ?? 14,
    fontFamily: resolveFontFamily(""),
    allowProposedApi: true,
  });
  term.open(host);
  installDomCharMeasure(term);
  try {
    term.loadAddon(new WebglAddon());
    window.__renderer = "webgl";
  } catch {
    window.__renderer = "dom";
  }
  window.__sent = [];
  term.onData((d) => window.__sent.push(d));
  // The phone's hardware keys, as the renderer pool's key handler takes them.
  term.attachCustomKeyEventHandler(
    (e) => !(endTouchSelectionOnEscape(term, e) || copyOnPhoneKey(term, e)),
  );
  trackTouchScroll(surface, {
    term: () => term,
    rowHeight: () => rowHeight(term),
  });
  window.__emptyHolds = 0;
  trackTerminalPress(surface, {
    term: () => term,
    onEmptyHold: () => {
      window.__emptyHolds++;
    },
    wordAt: wordCellsAt,
  });
  trackTerminalPointer(surface, { term: () => term });
  createRoot(overlay).render(<TerminalTouchSelection />);
  await new Promise<void>((done) => term.write(lines.join("\r\n"), done));
  window.__held = () => activeTouchSelection()?.range() ?? null;
  window.__ends = () => activeTouchSelection()?.ends() ?? null;
  window.__cellAt = (x, y) => {
    const grid = gridOf(term);
    return grid ? cellAt(grid, x, y) : null;
  };
  window.__term = term;
}
