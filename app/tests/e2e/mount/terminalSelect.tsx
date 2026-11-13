/**
 * A phone terminal's grid with its text laid over it, for a spec to select in
 * a real engine: a real xterm drawn as the phone draws it (WebGL, cells sized
 * by the page's own measure), the real text layer, the phone's own selection
 * rules, and the phone's drag handler on the surface, yielding to a handle.
 *
 * Served by Vite as source, as `terminalCover.tsx` is.
 */
import "@xterm/xterm/css/xterm.css";
import "@/mobile/phoneSelect.css";
import { ensureMonoFontsLoaded, resolveFontFamily } from "@/lib/fonts";
import { installDomCharMeasure } from "@/modules/terminal/lib/charMeasure";
import {
  copyOnPhoneKey,
  holdWordAt,
  selectionHandleNear,
  TextLayerAddon,
} from "@/modules/terminal/lib/textLayer";
import { trackTouchScroll } from "@/modules/terminal/lib/touchScroll";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";

declare global {
  interface Window {
    __term: Terminal;
    __renderer: "webgl" | "dom";
    /** The phone's long-press: the word under a finger, held by its cells. */
    __holdWordAt: typeof holdWordAt;
  }
}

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

export async function mountTerminalSelect(lines: string[]): Promise<void> {
  const surface = document.createElement("div");
  surface.setAttribute("data-testid", "terminal-surface");
  Object.assign(surface.style, {
    position: "fixed",
    inset: "0",
    zIndex: "40",
    background: "var(--background)",
    touchAction: "none",
  });
  const host = document.createElement("div");
  host.style.cssText = "width:100%;height:100%;";
  surface.append(host);
  document.body.append(surface);

  // The terminal font loaded before the grid measures its cell, as the app's
  // own session waits for it (`useTerminalSession`). Measured on a fallback
  // face, the cell and the laid-over text's spacing are the fallback's, and
  // the text drifts off its cells once the real face arrives.
  await ensureMonoFontsLoaded();
  await document.fonts.ready;

  const term = new Terminal({
    cols: 40,
    rows: 20,
    scrollback: 1000,
    fontSize: 14,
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
  term.loadAddon(new TextLayerAddon());
  // A hardware Cmd+C, as the renderer pool's key handler takes it on the phone.
  term.attachCustomKeyEventHandler((e) => !copyOnPhoneKey(term, e));
  trackTouchScroll(surface, {
    term: () => term,
    rowHeight: () => rowHeight(term),
    yields: (at) => selectionHandleNear(surface, at.x, at.y),
  });
  await new Promise<void>((done) => term.write(lines.join("\r\n"), done));
  window.__holdWordAt = holdWordAt;
  window.__term = term;
}
