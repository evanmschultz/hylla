import { Button } from "@/components/ui/button";
import { appliedZoom } from "@/lib/useZoom";
import { cn } from "@/lib/utils";
import {
  restingLayoutHeight,
  type ViewportBox,
  viewportBox,
} from "@/mobile/viewport";
import type { Tab } from "@/modules/tabs";
import { KeyboardIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type RefObject,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { createPortal, flushSync } from "react-dom";
import { useDesktopPlatform } from "../lib/desktopPlatform";
import {
  type ChordAction,
  type ChordContext,
  getModifiers,
  pasteBytes,
  resetModifiers,
  subscribeModifiers,
  tapModifier,
  wordAt,
} from "../lib/keyBar";
import { KEYS_OPEN_FLAG, useTerminalKeysSlot } from "../lib/keysSlot";
import { clampZoom, MAGNIFY_MIN, trackPinch } from "../lib/pinchGesture";
import { focusSlot, getSlotForLeaf } from "../lib/rendererPool";
import {
  applySoftKeyboard,
  hideSoftKeyboard,
  showSoftKeyboard,
  softKeyboardHidden,
  subscribeSoftKeyboard,
} from "../lib/softKeyboard";
import {
  readTerminalClipboard,
  writeTerminalClipboard,
} from "../lib/terminalClipboard";
import { writeToSession } from "../lib/useTerminalSession";
import { NerdFontNotice } from "./NerdFontNotice";
import { TerminalKeySheet } from "./TerminalKeySheet";

const LONG_PRESS_MS = 500;
/** A finger drifting further than this is a scroll, not a long-press. */
const TOUCH_SLOP_PX = 10;

/** 44 pt: the smallest target a finger hits reliably. */
const KEY = "h-11 min-w-11 shrink-0 px-2.5 font-mono text-sm select-none";

/** Ctrl+L: every shell and TUI repaints on it. */
const REDRAW = "\x0c";

// A key that took focus would drop the soft keyboard mid-sequence.
const keepFocus = (e: { preventDefault: () => void }) => e.preventDefault();

/** Return rides in the same write so it can never overtake the paste. */
function sendPaste(leafId: number, text: string, enter = false): void {
  if (text.length === 0) return;
  const bracketed =
    getSlotForLeaf(leafId)?.term.modes.bracketedPasteMode ?? false;
  writeToSession(leafId, pasteBytes(text, bracketed) + (enter ? "\r" : ""));
}

function useKeyboardBox(): ViewportBox | null {
  const [box, setBox] = useState<ViewportBox | null>(null);
  useEffect(() => {
    const vv = window.visualViewport;
    if (!vv) return;
    const apply = () =>
      setBox(
        viewportBox(
          restingLayoutHeight(),
          vv.height,
          vv.offsetTop,
          appliedZoom(),
        ),
      );
    apply();
    vv.addEventListener("resize", apply);
    vv.addEventListener("scroll", apply);
    return () => {
      vv.removeEventListener("resize", apply);
      vv.removeEventListener("scroll", apply);
    };
  }, []);
  return box;
}

/**
 * iOS's own dismiss glyph (SF Symbol `keyboard.chevron.compact.down`), drawn
 * here because the icon set has no keyboard-down, and a reader looks for the
 * shape the system taught them rather than for a word.
 */
function KeyboardDownGlyph() {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      width={22}
      height={22}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <rect x="2.5" y="3" width="19" height="12.5" rx="2.2" />
      <path d="M6 7h.01M9.3 7h.01M12.6 7h.01M15.9 7h.01M18 7h.01M6.6 10h.01M9.9 10h.01M13.2 10h.01M16.5 10h.01M8 12.6h8" />
      <path d="M9 18.5l3 2.3 3-2.3" />
    </svg>
  );
}

/**
 * Hides the soft keyboard while it is up and brings it back while it is down.
 * The label follows the keyboard itself, so it never offers what already is.
 */
function KeyboardKey({ leafId, up }: { leafId: number; up: boolean }) {
  const hidden = useSyncExternalStore(
    subscribeSoftKeyboard,
    softKeyboardHidden,
  );
  const field = () => getSlotForLeaf(leafId)?.term.textarea;
  // biome-ignore lint/correctness/useExhaustiveDependencies: `hidden` is the trigger; the field is read fresh because a rebound leaf has a new one.
  useEffect(() => {
    applySoftKeyboard(getSlotForLeaf(leafId)?.term.textarea);
  }, [leafId, hidden]);
  const label = up ? "Hide keyboard" : "Show keyboard";
  return (
    <Button
      variant="outline"
      className={cn(KEY, "px-0")}
      aria-label={label}
      title={label}
      onMouseDown={keepFocus}
      onClick={() => {
        if (up) hideSoftKeyboard(field());
        else showSoftKeyboard(field(), () => focusSlot(leafId));
      }}
    >
      {up ? (
        <KeyboardDownGlyph />
      ) : (
        <HugeiconsIcon icon={KeyboardIcon} size={22} strokeWidth={1.6} />
      )}
    </Button>
  );
}

/** "Ctrl" or "Ctrl Alt" while held for the next typed key; else nothing. */
function useArmed(): string {
  return useSyncExternalStore(subscribeModifiers, () => {
    const mods = getModifiers();
    return [mods.ctrl !== "off" ? "Ctrl" : "", mods.alt !== "off" ? "Alt" : ""]
      .filter(Boolean)
      .join(" ");
  });
}

type Props = { leafId: number };

/**
 * The keys a phone keyboard lacks, behind one button. A standing row of them
 * took two rows from every terminal, and a full-screen program's prompt and
 * status lines were what it pushed out of view.
 */
export function TerminalKeyBar({ leafId }: Props) {
  const box = useKeyboardBox();
  const slot = useTerminalKeysSlot();
  const desktopIsMac = useDesktopPlatform() === "macos";
  const armed = useArmed();
  const [open, setOpen] = useState(false);
  const [sheetHeight, setSheetHeight] = useState(0);
  const [pad, setPad] = useState(0);
  const [composing, setComposing] = useState(false);
  const [draft, setDraft] = useState("");
  const composeRef = useRef<HTMLTextAreaElement>(null);
  const padRef = useRef<HTMLDivElement>(null);
  // Whether closing the sheet should hand the keyboard back.
  const keyboardWasUp = useRef(false);

  // An armed modifier, and the sheet's hold on the terminal's height, must
  // not outlive the terminal they belong to.
  useEffect(
    () => () => {
      resetModifiers();
      delete document.documentElement.dataset[KEYS_OPEN_FLAG];
    },
    [],
  );

  const setSheet = (next: boolean, refocus = true) => {
    if (next === open) return;
    if (next) {
      keyboardWasUp.current = box?.keyboard === true;
      // Before focus moves: the keyboard dropping must not read as this
      // screen growing, which would resize the terminal.
      document.documentElement.dataset[KEYS_OPEN_FLAG] = "open";
      setOpen(true);
      return;
    }
    delete document.documentElement.dataset[KEYS_OPEN_FLAG];
    // Committed before the focus below: an open sheet traps focus and would
    // pull it straight back.
    flushSync(() => setOpen(false));
    // Inside the closing tap: iOS raises the keyboard only for a gesture.
    if (refocus && keyboardWasUp.current && !softKeyboardHidden()) {
      focusSlot(leafId);
    }
  };

  // The sheet covers the bottom of the screen. The terminal ends above it,
  // so a key's effect on the prompt is seen while the sheet is still open.
  useLayoutEffect(() => {
    const column = padRef.current?.parentElement;
    if (!open || sheetHeight === 0 || !column) {
      setPad(0);
      return;
    }
    const measure = () => {
      const below = window.innerHeight - column.getBoundingClientRect().bottom;
      setPad(Math.max(0, Math.round(sheetHeight - below)));
    };
    measure();
    // The column's own box moves after the sheet opens: the keyboard the
    // sheet replaced is still sliding away, and the tab bar it hid returns.
    // The pad sits inside the column, so it never moves the box it reads.
    const ro = new ResizeObserver(measure);
    ro.observe(column);
    return () => ro.disconnect();
  }, [open, sheetHeight]);

  const context = (): ChordContext => {
    const term = getSlotForLeaf(leafId)?.term;
    return {
      applicationCursor: term?.modes.applicationCursorKeysMode ?? false,
      altScreen: term?.buffer?.active?.type === "alternate",
      desktopIsMac,
    };
  };

  const act = (action: Exclude<ChordAction, { kind: "none" }>) => {
    if (action.kind === "bytes") {
      writeToSession(leafId, action.data);
    } else if (action.kind === "paste") {
      void readTerminalClipboard().then((t) => sendPaste(leafId, t));
    } else {
      const term = getSlotForLeaf(leafId)?.term;
      const text = term?.getSelection() ?? "";
      if (text) void writeTerminalClipboard(text);
    }
  };

  const openCompose = () => {
    setSheet(false, false);
    // Focus inside the tap itself: iOS raises the keyboard only for a gesture.
    flushSync(() => setComposing(true));
    composeRef.current?.focus();
  };
  const closeCompose = () => {
    setComposing(false);
    focusSlot(leafId);
  };
  // One paste, so a shell or an agent's prompt sees the draft whole; Send
  // then presses Return, Insert leaves the line for editing.
  const deliverCompose = (enter: boolean) => {
    sendPaste(leafId, draft, enter);
    setDraft("");
    closeCompose();
  };

  const buttons = (
    <div
      role="toolbar"
      aria-label="Terminal keys"
      className="flex shrink-0 items-center gap-1"
    >
      <Button
        variant={armed ? "default" : "outline"}
        className={KEY}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={armed ? `Keys. ${armed} held for the next key.` : "Keys"}
        onMouseDown={keepFocus}
        onClick={() => setSheet(true)}
      >
        {armed ? `${armed} +` : "Keys"}
      </Button>
      <KeyboardKey leafId={leafId} up={box?.keyboard === true} />
    </div>
  );

  return (
    <>
      {composing ? (
        <div className="flex shrink-0 flex-col gap-1 border-t bg-background p-1">
          <textarea
            ref={composeRef}
            aria-label="Compose"
            rows={3}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            // Commands must arrive as typed; the keyboard's dictation key is
            // offered with these off, as xterm's own input already shows.
            autoCorrect="off"
            autoCapitalize="off"
            spellCheck={false}
            className="w-full resize-none rounded-md border bg-background p-2 text-base"
          />
          <div className="flex justify-end gap-1">
            <Button variant="ghost" className="h-11" onClick={closeCompose}>
              Cancel
            </Button>
            <Button
              variant="outline"
              className="h-11"
              title="Paste into the line without pressing Return"
              onClick={() => deliverCompose(false)}
            >
              Insert
            </Button>
            <Button
              className="h-11"
              title="Paste and press Return"
              onClick={() => deliverCompose(true)}
            >
              Send
            </Button>
          </div>
        </div>
      ) : null}
      {slot ? (
        createPortal(buttons, slot)
      ) : (
        // No status strip to borrow from: the buttons take a strip of their own.
        <div className="flex shrink-0 justify-end border-t bg-background px-1">
          {buttons}
        </div>
      )}
      <div
        ref={padRef}
        aria-hidden="true"
        data-testid="terminal-keys-pad"
        className="shrink-0"
        style={{ height: pad }}
      />
      <TerminalKeySheet
        open={open}
        onOpenChange={(next) => setSheet(next)}
        context={context}
        desktopIsMac={desktopIsMac}
        onAction={act}
        onArm={(mods) => {
          resetModifiers();
          if (mods.ctrl) tapModifier("ctrl");
          if (mods.alt) tapModifier("alt");
        }}
        onPaste={() =>
          void readTerminalClipboard().then((t) => sendPaste(leafId, t))
        }
        onCompose={openCompose}
        onRedraw={() => writeToSession(leafId, REDRAW)}
        onHeight={setSheetHeight}
      />
    </>
  );
}

/**
 * xterm 6.0.0 owns no touch gesture (pinch, long-press select), so the phone
 * gets them here: pinch magnifies the pixels for as long as the fingers are
 * down, a long-press selects the word under the finger and offers Copy.
 *
 * The magnifier is deliberately not a font change: the font is what the grid
 * is measured from, so writing it would refit, resize the pty, and reflow the
 * desktop's own terminal — a gesture must not reach that far, and it must not
 * reach the saved size either, which the phone sets in Settings.
 */
function useTerminalGestures(
  surface: RefObject<HTMLElement | null> | undefined,
  leafId: number,
): { at: { x: number; y: number } | null; dismiss: () => void } {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  useEffect(() => {
    const el = surface?.current;
    if (!el) return;
    // A transformed element is not clipped by its own overflow, so the scaled
    // surface would paint over the chrome around it. The clip that bounds it
    // has to sit on the parent, and only while the fingers are down: a
    // standing clip would cut anything a pane wants to overhang with.
    const clip = el.parentElement;
    const unpinch = trackPinch(el, {
      onStart: (at) => {
        el.style.transformOrigin = `${at.x}px ${at.y}px`;
        if (clip) clip.style.overflow = "hidden";
      },
      onScale: (s) => {
        el.style.transform = `scale(${clampZoom(s, MAGNIFY_MIN)})`;
      },
      onRelease: () => {
        el.style.transform = "";
        el.style.transformOrigin = "";
        if (clip) clip.style.overflow = "";
      },
      // A mirrored pane sizes itself to the desktop's grid and owns its pinch.
      ignore: (t) =>
        t instanceof Element && t.closest("[data-mirror-scroll]") !== null,
    });
    let press: {
      x: number;
      y: number;
      timer: ReturnType<typeof setTimeout>;
    } | null = null;
    let pressed = false;
    const cancelPress = () => {
      if (press) clearTimeout(press.timer);
      press = null;
    };
    const selectWord = (x: number, y: number) => {
      const term = getSlotForLeaf(leafId)?.term;
      const screen = term?.element?.querySelector(".xterm-screen");
      if (!term || !screen) return;
      const r = screen.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return;
      const col = Math.floor((x - r.left) / (r.width / term.cols));
      const row = Math.floor((y - r.top) / (r.height / term.rows));
      if (col < 0 || col >= term.cols || row < 0 || row >= term.rows) return;
      const bufRow = term.buffer.active.viewportY + row;
      const line =
        term.buffer.active.getLine(bufRow)?.translateToString(false) ?? "";
      const word = wordAt(line, col);
      if (!word) return;
      term.select(word.start, bufRow, word.length);
      pressed = true;
      setAt({ x, y });
    };
    const onStart = (e: TouchEvent) => {
      setAt(null);
      cancelPress();
      if (e.touches.length !== 1) return;
      const { clientX: x, clientY: y } = e.touches[0];
      press = {
        x,
        y,
        timer: setTimeout(() => {
          press = null;
          selectWord(x, y);
        }, LONG_PRESS_MS),
      };
    };
    const onMove = (e: TouchEvent) => {
      if (press) {
        const t = e.touches[0];
        if (
          Math.hypot(t.clientX - press.x, t.clientY - press.y) > TOUCH_SLOP_PX
        )
          cancelPress();
      }
    };
    const onEnd = (e: TouchEvent) => {
      cancelPress();
      // The tap that ends a long-press would otherwise raise the keyboard.
      if (pressed) {
        pressed = false;
        e.preventDefault();
      }
    };
    const opts = { capture: true, passive: false } as const;
    el.addEventListener("touchstart", onStart, opts);
    el.addEventListener("touchmove", onMove, opts);
    el.addEventListener("touchend", onEnd, opts);
    el.addEventListener("touchcancel", onEnd, opts);
    return () => {
      cancelPress();
      unpinch();
      // Unbinding mid-pinch reports no release, and a left-behind scale or
      // clip would outlive the gesture on a surface that is still on screen.
      el.style.transform = "";
      el.style.transformOrigin = "";
      if (clip) clip.style.overflow = "";
      el.removeEventListener("touchstart", onStart, opts);
      el.removeEventListener("touchmove", onMove, opts);
      el.removeEventListener("touchend", onEnd, opts);
      el.removeEventListener("touchcancel", onEnd, opts);
    };
  }, [surface, leafId]);
  return { at, dismiss: () => setAt(null) };
}

function CopyWord({
  leafId,
  at,
  dismiss,
}: {
  leafId: number;
  at: { x: number; y: number };
  dismiss: () => void;
}) {
  return (
    <Button
      className="fixed z-50 h-11 -translate-x-1/2 -translate-y-full shadow-md"
      style={{ left: at.x, top: at.y - 12 }}
      onMouseDown={keepFocus}
      onClick={() => {
        const term = getSlotForLeaf(leafId)?.term;
        const text = term?.getSelection() ?? "";
        if (text) void writeTerminalClipboard(text);
        term?.clearSelection();
        dismiss();
      }}
    >
      Copy
    </Button>
  );
}

function PhoneTerminalControls({
  leafId,
  surface,
}: {
  leafId: number;
  surface?: RefObject<HTMLElement | null>;
}) {
  const { at, dismiss } = useTerminalGestures(surface, leafId);
  return (
    <>
      <NerdFontNotice />
      <TerminalKeyBar leafId={leafId} />
      {at ? <CopyWord leafId={leafId} at={at} dismiss={dismiss} /> : null}
    </>
  );
}

/**
 * Mounts the keys button and touch gestures for the focused pane of the
 * active terminal tab. `compact` is the phone BUILD (useCompactLayout), never
 * a width, so a narrow desktop window gets neither.
 */
export function ActiveTerminalKeyBar({
  tabs,
  activeId,
  compact,
  surface,
}: {
  tabs: Tab[];
  activeId: number;
  compact: boolean;
  surface?: RefObject<HTMLElement | null>;
}) {
  if (!compact) return null;
  const tab = tabs.find((t) => t.id === activeId);
  if (tab?.kind !== "terminal" || tab.cold) return null;
  return (
    <PhoneTerminalControls
      key={tab.activeLeafId}
      leafId={tab.activeLeafId}
      surface={surface}
    />
  );
}
