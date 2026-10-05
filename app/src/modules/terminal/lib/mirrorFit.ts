import {
  type CellRatio,
  FIT_MIN_FONT,
  gridFontSize,
  gridPans,
  MAX_FONT,
  panScrollLeft,
  pinRow,
  pinScrollTop,
  pinsToCursor,
  screenGrid,
  slideScrollTop,
  steadyFontSize,
} from "@/mobile/gridFit";
import { keyboardInset } from "@/mobile/viewport";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  terminalBaseFontSize,
  terminalFontFamilyOf,
  terminalLetterSpacingOf,
} from "@/modules/settings/store";
import type { Terminal } from "@xterm/xterm";
import { type RefObject, useEffect, useRef } from "react";
import { keysSheetOpen } from "./keysSlot";
import { clampZoom, REFIT_MIN, trackPinch } from "./pinchGesture";
import { getLiveSlotForLeaf } from "./rendererPool";
import { reportRemoteScreen } from "./useTerminalSession";

type Core = {
  _renderService?: {
    dimensions?: { css?: { cell?: { width: number; height: number } } };
  };
  _charSizeService?: { width: number; height: number; hasValidSize?: boolean };
};

/**
 * The cell as drawn now, in CSS px. Null until the renderer has measured, so
 * no caller scales off a zero cell.
 */
function drawnCell(term: Terminal): { width: number; height: number } | null {
  const cell = (term as unknown as { _core?: Core })._core?._renderService
    ?.dimensions?.css?.cell;
  if (!cell || !(cell.width > 0) || !(cell.height > 0)) return null;
  return cell;
}

/** Height of one row as drawn, in CSS px; 0 until the renderer has measured. */
export function drawnRowHeight(term: Terminal | null | undefined): number {
  return term ? (drawnCell(term)?.height ?? 0) : 0;
}

/**
 * Cell size per px of font. The renderer snaps the cell it draws to device
 * pixels, so a ratio taken from that cell changes with the font it was drawn
 * at: a font chosen from it is drawn, re-measured, and chosen differently,
 * one tenth per keystroke until the grid overflows and snaps back. The glyph
 * measure under the snap scales with the font, so a font chosen from it holds.
 */
function fontRatio(term: Terminal): CellRatio | null {
  const font = term.options.fontSize;
  if (!font) return null;
  const glyph = (term as unknown as { _core?: Core })._core?._charSizeService;
  if (glyph && glyph.width > 0 && glyph.height > 0) {
    const lineHeight = term.options.lineHeight ?? 1;
    return {
      advance: glyph.width / font,
      line: (glyph.height * lineHeight) / font,
    };
  }
  const cell = drawnCell(term);
  return cell ? { advance: cell.width / font, line: cell.height / font } : null;
}

/**
 * The ratio a screen is counted in: never under the cell as drawn, so the grid
 * the desktop is asked for is one this screen holds whichever way the
 * renderer snapped.
 */
function screenRatio(term: Terminal): CellRatio | null {
  const ratio = fontRatio(term);
  const cell = drawnCell(term);
  const font = term.options.fontSize;
  if (!ratio || !cell || !font) return ratio;
  return {
    advance: Math.max(ratio.advance, cell.width / font),
    line: Math.max(ratio.line, cell.height / font),
  };
}

/** The lowest row with anything on it, never above the cursor's own. */
function lastContentRow(term: Terminal): number {
  const buffer = term.buffer.active;
  const cursor = buffer.cursorY;
  if (typeof buffer.getLine !== "function") return cursor;
  for (let row = term.rows - 1; row > cursor; row--) {
    const line = buffer.getLine(buffer.baseY + row);
    if (line && line.translateToString(true).length > 0) return row;
  }
  return cursor;
}

/**
 * How long a view's size must hold before it is said. A keyboard sliding in,
 * a rotation or a layout settling after control changes hands passes through
 * sizes on the way, and each one said is a resize of the PTY this phone may
 * control. Longer than iOS's keyboard animation.
 */
export const SCREEN_SETTLE_MS = 300;

/** Height of the part-row at the view's top that the pane clips away. */
export const ROW_CUT_VAR = "--mirror-row-cut";

/**
 * The view's height with nothing standing over it. The grid's box is never
 * shorter, so the keyboard covering the view resizes no program: the box
 * stays, and the view slides over it.
 */
export const REST_HEIGHT_VAR = "--phone-rest-height";

/** The grid's box, as tall as the view or as `REST_HEIGHT_VAR`, whichever is more. */
export const HELD_GRID_HEIGHT = `max(100%, var(${REST_HEIGHT_VAR}, 0px))`;

/**
 * What the phone's view shows. A mirror shows a grid another device sized, so
 * its font is fitted here and its screen is told to the desktop. The phone's
 * own terminal is fitted to its box by the pool, at the reader's font.
 */
export type PhoneView = "mirror" | "own";

type FontPrefs = Parameters<typeof terminalBaseFontSize>[0];

const typedListeners = new Map<number, Set<() => void>>();

/**
 * Says this phone typed into `leafId` from outside its grid, as the keys bar
 * and its paste do. Keys typed in the grid itself are seen there.
 */
export function noteTypedInto(leafId: number): void {
  for (const fn of typedListeners.get(leafId) ?? []) fn();
}

function onTypedInto(leafId: number, fn: () => void): () => void {
  let set = typedListeners.get(leafId);
  if (!set) {
    set = new Set();
    typedListeners.set(leafId, set);
  }
  set.add(fn);
  return () => {
    set.delete(fn);
    if (set.size === 0) typedListeners.delete(leafId);
  };
}

/**
 * Every reader setting that changes how many cells this screen holds, after
 * the override rule, so a General change reaches the terminal here too. The
 * cell a renderer measures is left out on purpose: it moves with the grid
 * the screen asked for, so keying on it chases its own echo.
 */
function fontMetrics(p: FontPrefs): string {
  return `${terminalBaseFontSize(p)}|${terminalFontFamilyOf(p)}|${terminalLetterSpacingOf(p)}`;
}

/**
 * Presentation for a grid sized by whichever device has control: the font
 * shrinks until its columns fit, pans below a legible size, and the view is
 * pinned to the lowest row in use so a growing prompt stays on screen. The grid is
 * never resized here: only the desktop's size word does that, after the PTY
 * itself has moved, so a repaint always lands on the grid it was drawn for.
 *
 * It also tells the desktop what this screen holds, from here rather than
 * through a caller's callback: a screen measured and never reported would leave
 * this phone taking control at the other device's size, and a seam a caller can
 * forget to wire is one no test of this hook can hold. It is said again only
 * when the view's box or the reader's font size, face or spacing changes, and
 * once more when a screen counted at another font is first drawn at the
 * reader's; never on the grid moving otherwise.
 *
 * The pinch is a look, not a setting: it lasts while the fingers are down and
 * lets go of the fit on release.
 *
 * `onBack` hears whether the reader has this view away from the live rows: a
 * grid taller than the view is read back by moving the view, before the
 * terminal's own history moves at all.
 *
 * With the keyboard, the keys sheet or Compose over the view's bottom, the
 * picture slides up by what covers it and the bottom lines stay in view
 * (DL-458). The phone's own terminal (`kind` "own") gets that slide and the
 * pin, never the font or the screen: its grid is the fit of its box.
 */
export function useMirrorFit(
  leafId: number,
  active: boolean,
  scrollRef: RefObject<HTMLDivElement | null>,
  kind: PhoneView = "mirror",
  /** Where the finger lands, when that is wider than the view: its cover too. */
  surfaceRef?: RefObject<HTMLElement | null>,
  onBack?: (back: boolean) => void,
): void {
  const pinchRef = useRef(1);
  // Heard without re-running the effect: a new function each render must not
  // drop the reader's place.
  const onBackRef = useRef(onBack);
  onBackRef.current = onBack;
  // The keyboard takes HEIGHT only, so the font is sized off the height the
  // view has with the keyboard shut; otherwise typing would reflow the text.
  // Kept per width: a height from before a rotation is another screen's, and
  // turning back finds the one measured there.
  const restRef = useRef(new Map<number, number>());

  useEffect(() => {
    if (!active) {
      onBackRef.current?.(false);
      return;
    }
    const view = scrollRef.current;
    if (!view) return;

    let frame = 0;
    let saidBack: boolean | null = null;
    let bound: Terminal | null = null;
    let subs: { dispose(): void }[] = [];
    let lastHeight = 0;
    let following = true;
    // A finger or a wheel moved the view since it was last placed.
    let readerMoved = false;
    // A finger is moving the view right now. It is the reader's until they let
    // go: a slow drag moves less than a row between two frames, and a view
    // still that near its pin would be put back on every one of them, so the
    // drag would never leave the prompt.
    let dragging = false;
    const onReader = () => {
      readerMoved = true;
      schedule();
    };
    const onDrag = () => {
      dragging = true;
      onReader();
    };
    const onLift = () => {
      if (!dragging) return;
      dragging = false;
      schedule();
    };
    // A drag that starts on the cover over the grid moves the view too.
    const fingerOn = surfaceRef?.current ?? view;
    view.addEventListener("wheel", onReader, { passive: true });
    fingerOn.addEventListener("touchmove", onDrag, { passive: true });
    fingerOn.addEventListener("touchend", onLift, { passive: true });
    fingerOn.addEventListener("touchcancel", onLift, { passive: true });
    // A flick keeps the view moving after the finger lifts, with no touch to
    // say so. Carried down past the prompt it would rest on the empty rows
    // under it: every move is looked at, and one that reaches the prompt
    // again is held there.
    const onScroll = () => schedule();
    view.addEventListener("scroll", onScroll, { passive: true });
    // Typing is looking at the line typed. A reader who dragged back through
    // the history and then types is brought to that line, above the keyboard:
    // the grid back to its newest rows, and the view following the cursor.
    const onTyped = () => {
      if (dragging) return;
      readerMoved = false;
      following = true;
      getLiveSlotForLeaf(leafId)?.term.scrollToBottom();
      schedule();
    };
    const typedOpts = { capture: true, passive: true } as const;
    view.addEventListener("keydown", onTyped, typedOpts);
    view.addEventListener("input", onTyped, typedOpts);
    const untyped = onTypedInto(leafId, onTyped);
    // Where the view actually landed the last time it was pinned, clamped or not.
    let pinnedAt: number | null = null;
    // Where this hook last left the view, after any clamp: a view found
    // anywhere else was moved by someone else.
    let placedAt: number | null = null;
    // The reader's place as scrollTop with nothing over the view, unclamped.
    let readAt: number | null = null;
    // The same sideways: where the pan last put the view, and whether the
    // reader has since panned it by hand.
    let pannedAt: number | null = null;
    let readerPanned = false;
    // The box and font the screen was last measured for. The cell a renderer
    // measures moves with the font drawn at, because it rounds to device
    // pixels, and the font drawn at moves with the grid the screen asked for:
    // measuring again on every layout makes the screen chase its own echo, and
    // while this phone has control each echo is another resize of the PTY.
    let measured = "";
    // That measure was taken with the grid drawn at the reader's font.
    let measuredAtReader = false;
    // The grid last said to the desktop: what this phone's own terminal is.
    let said: { cols: number; rows: number } | null = null;
    // The view's size once it last held still for `SCREEN_SETTLE_MS`, and the
    // size it is moving to now. Only a settled size is said.
    let settled: string | null = null;
    let pending: string | null = null;
    let settleTimer: ReturnType<typeof setTimeout> | null = null;

    // The keys sheet takes height as the keyboard does, and counts as one.
    const keyboardOpen = () =>
      document.documentElement.dataset.keyboard === "open" || keysSheetOpen();

    /**
     * The height the desktop is told this screen has, or null to leave what it
     * was last told. Nothing covering the view: the view. Under the keyboard, a
     * full-screen program is drawn for the rows that show: it anchors its
     * prompt to the last row and its newest output to the first, and the rows
     * between are the ones left on screen. A scrolling shell keeps the rows it
     * has with the keyboard shut, so a keyboard coming and going resizes
     * nothing. Where that height was never seen at this width, as after a turn
     * with the keyboard up, it is the view plus what the keyboard covers: a
     * few rows over, never the handful the keyboard leaves. The keys sheet is
     * gone in a moment and resizes nothing either way.
     */
    const screenHeight = (
      term: Terminal,
      height: number,
      rest: number,
    ): number | null => {
      if (!keyboardOpen()) return height;
      if (keysSheetOpen()) return null;
      if (term.buffer.active.type === "alternate") return height;
      return rest || height + keyboardInset();
    };

    const settle = (): void => {
      settleTimer = null;
      const height = view.clientHeight;
      settled = `${view.clientWidth}x${height}`;
      pending = null;
      if (height > 0 && !keyboardOpen()) {
        restRef.current.set(view.clientWidth, height);
      }
      schedule();
    };

    /**
     * A mirror's font, and the screen the desktop is told: the font it is
     * drawn at, or null where the view has not laid out yet.
     */
    const fitMirror = (
      term: Terminal,
      ratio: CellRatio,
      width: number,
      height: number,
      rest: number,
      shape: string,
    ): number | null => {
      // Said before it is needed, owner or not, so the desktop already knows
      // this screen the moment this phone takes the terminal.
      const prefs = usePreferencesStore.getState();
      const font = terminalBaseFontSize(prefs);
      const tall = screenHeight(term, height, rest);
      const key = `${width}x${tall}@${fontMetrics(prefs)}`;
      // Font metrics are whole pixels, so a cell measured at another font
      // does not scale to this one. A screen counted while the grid was drawn
      // at another size is counted once more when it is drawn at the
      // reader's, and never again for the same box.
      const atReader =
        term.options.fontSize === font && drawnCell(term) !== null;
      const recount = key === measured && atReader && !measuredAtReader;
      if (tall !== null && shape === settled && (key !== measured || recount)) {
        const screen = screenGrid(
          { width, height: tall },
          screenRatio(term) ?? ratio,
          font,
        );
        if (screen) {
          const same =
            said !== null &&
            said.cols === screen.cols &&
            said.rows === screen.rows;
          measured = key;
          measuredAtReader = atReader;
          said = screen;
          if (!(recount && same)) {
            reportRemoteScreen(leafId, screen.cols, screen.rows);
          }
        }
      }
      // The font follows the view at once; only what the desktop is told
      // waits. The keyboard takes height only, so it never reflows the text.
      // A grid of this screen's own asking was counted at the reader's font,
      // so that font draws it: fitting it again from a measured cell can only
      // land near it, and a tenth under is a visibly narrower grid.
      const own =
        said !== null && term.cols === said.cols && term.rows === said.rows;
      const base = own
        ? font
        : gridFontSize(
            "read",
            {
              width,
              height: keyboardOpen() ? rest || height : height,
            },
            term.cols,
            term.rows,
            ratio,
          );
      if (base === null) return null;
      const scaled = base * pinchRef.current;
      // The cap keeps a small desktop grid from drawing as billboard text; a
      // reader who chose a larger font than that chose it.
      const cap = own ? Math.max(MAX_FONT, font) : MAX_FONT;
      const size = steadyFontSize(
        term.options.fontSize,
        Math.round(Math.min(cap, Math.max(FIT_MIN_FONT, scaled)) * 10) / 10,
      );
      if (term.options.fontSize !== size) {
        term.options.fontSize = size;
        // Drawn at the reader's font for the first time: the recount above
        // waits for the next frame's cell, so it must have one.
        if (size === font && !measuredAtReader) schedule();
      }
      return size;
    };

    const apply = (): void => {
      frame = 0;
      const term = getLiveSlotForLeaf(leafId)?.term;
      if (!term) return;
      if (bound !== term) {
        for (const s of subs) s.dispose();
        bound = term;
        subs = [
          term.onCursorMove(schedule),
          term.onResize(schedule),
          // A program taking or leaving the whole screen changes which rows
          // the desktop is told this screen has.
          term.buffer.onBufferChange(schedule),
        ];
      }
      const ratio = fontRatio(term);
      if (!ratio) return;

      const width = view.clientWidth;
      const height = view.clientHeight;
      const shape = `${width}x${height}`;
      if (settled === null) {
        // The first measure has nothing to settle from.
        settled = shape;
        if (height > 0 && !keyboardOpen()) restRef.current.set(width, height);
      } else if (shape !== settled && shape !== pending) {
        // Re-armed only by a new size, so output streaming through a size
        // that is holding still cannot hold the settle off forever.
        pending = shape;
        if (settleTimer !== null) clearTimeout(settleTimer);
        settleTimer = setTimeout(settle, SCREEN_SETTLE_MS);
      } else if (shape === settled && settleTimer !== null) {
        // Back where it was: nothing to settle.
        clearTimeout(settleTimer);
        settleTimer = null;
        pending = null;
      }
      const rest = restRef.current.get(width) ?? 0;
      // Turned with the keyboard up, this width's height was never seen: the
      // view plus what the keyboard covers.
      const hold = rest || (keyboardOpen() ? height + keyboardInset() : 0);
      view.style.setProperty(REST_HEIGHT_VAR, `${hold}px`);
      const size =
        kind === "mirror"
          ? fitMirror(term, ratio, width, height, rest, shape)
          : null;
      if (kind === "mirror" && size === null) return;
      const drawnAt = size ?? term.options.fontSize ?? 0;

      // Scrolled by the rows as drawn, read after the font is set: an estimate
      // a pixel a row out puts the line being typed half under the view's edge.
      const cell = drawnCell(term);
      const rowHeight = cell?.height ?? ratio.line * drawnAt;
      const colWidth = cell?.width ?? ratio.advance * drawnAt;
      // Pinned as if nothing stood over the view, then slid up by what does:
      // following the cursor under the keyboard left a program's last lines,
      // its status and newest output, behind it (DL-458).
      const shown = keyboardOpen() ? Math.max(height, hold) : height;
      // How far what covers the view slides the picture up.
      const slide = shown - height;
      const grid = term.rows * rowHeight;
      const rests = pinRow(
        term.buffer.active.cursorY,
        lastContentRow(term),
        shown / rowHeight,
      );
      const top = slideScrollTop(
        pinScrollTop(rests, rowHeight, grid, shown),
        shown,
        height,
        Math.max(grid, shown),
        (rests + 1) * rowHeight,
      );
      const resized = lastHeight !== height;
      lastHeight = height;
      // Moved by anyone but this hook: the reader, a glide, the browser.
      const moved =
        readerMoved ||
        (!resized &&
          placedAt !== null &&
          Math.abs(view.scrollTop - placedAt) > 0.5);
      if (moved || readAt === null) readAt = view.scrollTop - slide;
      // Where the reader is, unclamped. With the keyboard down a view cannot
      // go above its top, and a place clamped there and slid back by the whole
      // keyboard lands rows away from where the reader left it.
      const at = readAt + slide;
      const pins = pinsToCursor(
        resized,
        following,
        at,
        top,
        rowHeight,
        pinnedAt,
      );
      // Only the reader stops the view following. The browser moves a
      // scroll offset too, when the view is briefly taller than the grid on
      // its way between two sizes, and that offset is nobody looking back.
      // Let go within a row of the pin, the view follows again.
      following = dragging ? false : readerMoved ? pins : following || pins;
      if (saidBack !== !following) {
        saidBack = !following;
        onBackRef.current?.(saidBack);
      }
      const touched = readerMoved;
      readerMoved = false;
      if (following) {
        view.scrollTop = top;
        pinnedAt = view.scrollTop;
        readAt = view.scrollTop - slide;
      } else if (resized) {
        // A reader's own place slides too: the lines at the bottom of what
        // they were reading stay at the bottom.
        view.scrollTop = at;
      }
      placedAt = view.scrollTop;
      // A view pinned by its bottom edge rarely holds a whole number of rows,
      // and the part of a row left at the top reads as broken text. While the
      // view follows, that part is clipped; a reader scrolling by hand keeps
      // every pixel.
      const over = following ? view.scrollTop % rowHeight : 0;
      view.style.setProperty(
        ROW_CUT_VAR,
        over > 0.5 && rowHeight - over > 0.5 ? `${rowHeight - over}px` : "0px",
      );
      if (gridPans(width, term.cols, ratio.advance, drawnAt)) {
        // Only a finger moves the view sideways off where it was last put. It
        // stays the reader's until they bring it back to the left edge.
        if (
          touched &&
          pannedAt !== null &&
          Math.abs(view.scrollLeft - pannedAt) > 1
        ) {
          readerPanned = true;
        }
        if (view.scrollLeft < colWidth) readerPanned = false;
        view.scrollLeft = panScrollLeft(
          term.buffer.active.cursorX,
          colWidth,
          term.cols * colWidth,
          width,
          view.scrollLeft,
          !readerPanned,
        );
        pannedAt = view.scrollLeft;
      } else {
        pannedAt = null;
        readerPanned = false;
      }
    };

    const schedule = () => {
      if (frame === 0) frame = requestAnimationFrame(apply);
    };

    // The phone's own grid is the fit of its box: a font changed here would
    // refit it and resize the program, so its pinch is the magnifier's.
    const unpinch =
      kind === "mirror"
        ? trackPinch(view, {
            onScale: (s) => {
              pinchRef.current = clampZoom(s, REFIT_MIN);
              schedule();
            },
            onRelease: () => {
              pinchRef.current = 1;
              schedule();
            },
          })
        : () => {};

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
      if (settleTimer !== null) clearTimeout(settleTimer);
      for (const s of subs) s.dispose();
      observer.disconnect();
      view.removeEventListener("wheel", onReader);
      fingerOn.removeEventListener("touchmove", onDrag);
      fingerOn.removeEventListener("touchend", onLift);
      fingerOn.removeEventListener("touchcancel", onLift);
      view.removeEventListener("scroll", onScroll);
      view.removeEventListener("keydown", onTyped, typedOpts);
      view.removeEventListener("input", onTyped, typedOpts);
      untyped();
      unprefs();
      unpinch();
    };
  }, [leafId, active, scrollRef, kind, surfaceRef]);
}
