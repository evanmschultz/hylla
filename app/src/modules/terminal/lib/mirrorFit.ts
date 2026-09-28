import {
  type CellRatio,
  FIT_MIN_FONT,
  followsCursor,
  gridFontSize,
  gridPans,
  MAX_FONT,
  panScrollLeft,
  pinScrollTop,
  pinsToCursor,
  screenGrid,
} from "@/mobile/gridFit";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { terminalBaseFontSize } from "@/modules/settings/store";
import type { Terminal } from "@xterm/xterm";
import { type RefObject, useEffect, useRef } from "react";
import { clampZoom, REFIT_MIN, trackPinch } from "./pinchGesture";
import { getLiveSlotForLeaf } from "./rendererPool";
import { reportRemoteScreen } from "./useTerminalSession";

/**
 * Cell size per px of font, read from the renderer that measured this font.
 * Null until the renderer has measured, so no caller scales off a zero cell.
 */
function cellRatio(term: Terminal): CellRatio | null {
  const dims = (
    term as unknown as {
      _core?: {
        _renderService?: {
          dimensions?: { css?: { cell?: { width: number; height: number } } };
        };
      };
    }
  )._core?._renderService?.dimensions?.css?.cell;
  const font = term.options.fontSize;
  if (!dims || !font || dims.width <= 0 || dims.height <= 0) return null;
  return { advance: dims.width / font, line: dims.height / font };
}

type FontPrefs = Parameters<typeof terminalBaseFontSize>[0] & {
  terminalFontFamily: string;
  terminalLetterSpacing: number;
};

/**
 * Every reader setting that changes how many cells this screen holds. The
 * cell a renderer measures is left out on purpose: it moves with the grid
 * the screen asked for, so keying on it chases its own echo.
 */
function fontMetrics(p: FontPrefs): string {
  return `${terminalBaseFontSize(p)}|${p.terminalFontFamily}|${p.terminalLetterSpacing}`;
}

/**
 * Presentation for a grid sized by whichever device has control: the font
 * shrinks until its columns fit, pans below a legible size, and the view is
 * pinned to the cursor row so a growing prompt stays on screen. The grid is
 * never resized here: only the desktop's size word does that, after the PTY
 * itself has moved, so a repaint always lands on the grid it was drawn for.
 *
 * It also tells the desktop what this screen holds, from here rather than
 * through a caller's callback: a screen measured and never reported would leave
 * this phone taking control at the other device's size, and a seam a caller can
 * forget to wire is one no test of this hook can hold. It is said again only
 * when the view's box or the reader's font size, face or spacing changes, never
 * on the grid moving, so taking control resizes the terminal once.
 *
 * The pinch is a look, not a setting: it lasts while the fingers are down and
 * lets go of the fit on release.
 */
export function useMirrorFit(
  leafId: number,
  active: boolean,
  scrollRef: RefObject<HTMLDivElement | null>,
): void {
  const pinchRef = useRef(1);
  // The keyboard takes HEIGHT only, so the font is sized off the height the
  // view has with the keyboard shut; otherwise typing would reflow the text.
  const restHeightRef = useRef(0);

  useEffect(() => {
    if (!active) return;
    const view = scrollRef.current;
    if (!view) return;

    let frame = 0;
    let bound: Terminal | null = null;
    let subs: { dispose(): void }[] = [];
    let lastHeight = 0;
    let following = true;
    // The box and font the screen was last measured for. The cell a renderer
    // measures moves with the font drawn at, because it rounds to device
    // pixels, and the font drawn at moves with the grid the screen asked for:
    // measuring again on every layout makes the screen chase its own echo, and
    // while this phone has control each echo is another resize of the PTY.
    let measured = "";

    const apply = (): void => {
      frame = 0;
      const term = getLiveSlotForLeaf(leafId)?.term;
      if (!term) return;
      if (bound !== term) {
        for (const s of subs) s.dispose();
        bound = term;
        subs = [term.onCursorMove(schedule), term.onResize(schedule)];
      }
      const ratio = cellRatio(term);
      if (!ratio) return;

      const width = view.clientWidth;
      const height = view.clientHeight;
      if (height > 0 && document.documentElement.dataset.keyboard !== "open") {
        restHeightRef.current = height;
      }
      // Said before it is needed, owner or not, so the desktop already knows
      // this screen the moment this phone takes the terminal.
      const box = { width, height: restHeightRef.current || height };
      const prefs = usePreferencesStore.getState();
      const font = terminalBaseFontSize(prefs);
      const key = `${box.width}x${box.height}@${fontMetrics(prefs)}`;
      if (key !== measured) {
        const screen = screenGrid(box, ratio, font);
        if (screen) {
          measured = key;
          reportRemoteScreen(leafId, screen.cols, screen.rows);
        }
      }
      const base = gridFontSize(
        "read",
        { width, height: restHeightRef.current || height },
        term.cols,
        term.rows,
        ratio,
      );
      if (base === null) return;
      const scaled = base * pinchRef.current;
      const size =
        Math.round(Math.min(MAX_FONT, Math.max(FIT_MIN_FONT, scaled)) * 10) /
        10;
      if (term.options.fontSize !== size) term.options.fontSize = size;

      const rowHeight = ratio.line * size;
      const colWidth = ratio.advance * size;
      const top = pinScrollTop(
        term.buffer.active.cursorY,
        rowHeight,
        term.rows * rowHeight,
        height,
      );
      const resized = lastHeight !== height;
      lastHeight = height;
      if (pinsToCursor(resized, following, view.scrollTop, top, rowHeight)) {
        view.scrollTop = top;
      }
      following = followsCursor(view.scrollTop, top, rowHeight);
      if (gridPans(width, term.cols, ratio.advance, size)) {
        view.scrollLeft = panScrollLeft(
          term.buffer.active.cursorX,
          colWidth,
          term.cols * colWidth,
          width,
          view.scrollLeft,
        );
      }
    };

    const schedule = () => {
      if (frame === 0) frame = requestAnimationFrame(apply);
    };

    const unpinch = trackPinch(view, {
      onScale: (s) => {
        pinchRef.current = clampZoom(s, REFIT_MIN);
        schedule();
      },
      onRelease: () => {
        pinchRef.current = 1;
        schedule();
      },
    });

    const observer = new ResizeObserver(schedule);
    observer.observe(view);
    // A mirrored grid is never refit, so a new face or spacing moves nothing
    // this hook listens to; the reader's setting itself is the signal.
    const unprefs = usePreferencesStore.subscribe((now, before) => {
      if (fontMetrics(now) !== fontMetrics(before)) schedule();
    });
    apply();

    return () => {
      if (frame !== 0) cancelAnimationFrame(frame);
      for (const s of subs) s.dispose();
      observer.disconnect();
      unprefs();
      unpinch();
    };
  }, [leafId, active, scrollRef]);
}
