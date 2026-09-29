import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import {
  shellPinnedToVisualViewport,
  type ViewportBox,
  viewportBox,
} from "@/mobile/viewport";
import type { Tab } from "@/modules/tabs";
import { KeyboardIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type RefObject,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { flushSync } from "react-dom";
import {
  applyTypedModifiers,
  type BarKey,
  barKeyBytes,
  consumeModifiers,
  getModifiers,
  lockModifier,
  type Modifier,
  pasteBytes,
  resetModifiers,
  subscribeModifiers,
  tapModifier,
  wordAt,
} from "../lib/keyBar";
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

/** Apple's own hold-to-repeat cadence, which Blink also uses. */
const REPEAT_DELAY_MS = 500;
const REPEAT_EVERY_MS = 100;
const LONG_PRESS_MS = 500;
/** A finger drifting further than this is a scroll, not a long-press. */
const TOUCH_SLOP_PX = 10;
/** 44 pt keys plus the row's padding; the spacer holds it while the row floats. */
const ROW_HEIGHT = "h-[52px]";

const ARROWS: { key: BarKey; label: string; glyph: string }[] = [
  { key: "left", label: "Left", glyph: "←" },
  { key: "down", label: "Down", glyph: "↓" },
  { key: "up", label: "Up", glyph: "↑" },
  { key: "right", label: "Right", glyph: "→" },
];

const SYMBOLS: { text: string; label: string }[] = [
  { text: "|", label: "Pipe" },
  { text: "/", label: "Slash" },
  { text: "-", label: "Dash" },
  { text: "~", label: "Tilde" },
];

const KEY = "h-11 min-w-11 shrink-0 px-2.5 font-mono text-sm select-none";

/** Ctrl+L: every shell and TUI repaints on it, so no armed modifier applies. */
const REDRAW = "\x0c";

// A key that took focus would drop the soft keyboard mid-sequence.
const keepFocus = (e: { preventDefault: () => void }) => e.preventDefault();

function sendKey(leafId: number, key: BarKey): void {
  const appCursor =
    getSlotForLeaf(leafId)?.term.modes.applicationCursorKeysMode ?? false;
  const { ctrl, alt } = consumeModifiers();
  writeToSession(leafId, barKeyBytes(key, appCursor, ctrl, alt));
}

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
      setBox(viewportBox(window.innerHeight, vv.height, vv.offsetTop));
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

/** Which edges the row continues past, so the fade never lies about an end. */
export function overflowEdges(
  scrollLeft: number,
  scrollWidth: number,
  clientWidth: number,
): "none" | "start" | "end" | "both" {
  // Sub-pixel layout leaves a fraction at either end; a fade there is a lie.
  const slack = 1;
  const start = scrollLeft > slack;
  const end = scrollLeft + clientWidth < scrollWidth - slack;
  if (start && end) return "both";
  if (start) return "start";
  if (end) return "end";
  return "none";
}

/**
 * iOS paints no resting scrollbar, so a row of keys clipped at the screen edge
 * reads as CUT OFF rather than scrollable, and the keys past the edge are never
 * looked for. The fade is the only thing that says there are more.
 */
export function useOverflowEdges(
  row: RefObject<HTMLDivElement | null>,
): string {
  const [edges, setEdges] = useState("none");
  useEffect(() => {
    const el = row.current;
    if (!el) return;
    const read = () =>
      setEdges(overflowEdges(el.scrollLeft, el.scrollWidth, el.clientWidth));
    read();
    el.addEventListener("scroll", read, { passive: true });
    const ro = new ResizeObserver(read);
    // The row is parent-sized, so its own box never moves when the KEYS do.
    // Every label is JetBrains Mono at `font-display: swap`, so the real font
    // arrives after the first paint and rewidths all of them at once; watching
    // only the row would leave the fade pointing at an end that had moved.
    ro.observe(el);
    for (const key of Array.from(el.children)) ro.observe(key);
    return () => {
      el.removeEventListener("scroll", read);
      ro.disconnect();
    };
  }, [row]);
  return edges;
}

function ModifierKey({ name, label }: { name: Modifier; label: string }) {
  const state = useSyncExternalStore(
    subscribeModifiers,
    () => getModifiers()[name],
  );
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const locked = useRef(false);
  const stop = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
  };
  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );
  return (
    <Button
      variant={state === "off" ? "outline" : "default"}
      className={cn(
        KEY,
        state === "once" && "bg-primary/60",
        state === "locked" && "underline decoration-2 underline-offset-4",
      )}
      aria-pressed={state !== "off"}
      data-state={state}
      title={
        state === "locked"
          ? `${label} locked; tap to release`
          : `${label}: tap for one key, hold to lock`
      }
      onMouseDown={keepFocus}
      onContextMenu={keepFocus}
      onPointerDown={() => {
        locked.current = false;
        stop();
        timer.current = setTimeout(() => {
          locked.current = true;
          lockModifier(name);
        }, LONG_PRESS_MS);
      }}
      onPointerUp={stop}
      onPointerCancel={stop}
      onPointerLeave={stop}
      onClick={() => {
        if (locked.current) {
          locked.current = false;
          return;
        }
        tapModifier(name);
      }}
    >
      {label}
    </Button>
  );
}

function ArrowKey({
  leafId,
  arrow,
}: {
  leafId: number;
  arrow: (typeof ARROWS)[number];
}) {
  const delay = useRef<ReturnType<typeof setTimeout> | null>(null);
  const every = useRef<ReturnType<typeof setInterval> | null>(null);
  const sentByPointer = useRef(false);
  const stop = () => {
    if (delay.current) clearTimeout(delay.current);
    if (every.current) clearInterval(every.current);
    delay.current = null;
    every.current = null;
  };
  useEffect(
    () => () => {
      if (delay.current) clearTimeout(delay.current);
      if (every.current) clearInterval(every.current);
    },
    [],
  );
  return (
    <Button
      variant="outline"
      className={KEY}
      aria-label={arrow.label}
      onMouseDown={keepFocus}
      onContextMenu={keepFocus}
      onPointerDown={() => {
        stop();
        sentByPointer.current = true;
        sendKey(leafId, arrow.key);
        delay.current = setTimeout(() => {
          sendKey(leafId, arrow.key);
          every.current = setInterval(
            () => sendKey(leafId, arrow.key),
            REPEAT_EVERY_MS,
          );
        }, REPEAT_DELAY_MS);
      }}
      onPointerUp={stop}
      onPointerCancel={stop}
      onPointerLeave={stop}
      onClick={() => {
        // A hardware-keyboard or assistive activation has no pointer press.
        if (sentByPointer.current) {
          sentByPointer.current = false;
          return;
        }
        sendKey(leafId, arrow.key);
      }}
    >
      {arrow.glyph}
    </Button>
  );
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

type Props = { leafId: number };

/**
 * The keys a phone keyboard lacks, pinned to the keyboard's top edge while it
 * is up and left in place when it is down so Esc/Ctrl stay one tap away.
 */
export function TerminalKeyBar({ leafId }: Props) {
  const box = useKeyboardBox();
  // Inside a pinned shell the row already sits on the keyboard; floating it
  // would strand its spacer as a blank strip above it.
  const floating = box?.keyboard === true && !shellPinnedToVisualViewport();
  const [composing, setComposing] = useState(false);
  const [draft, setDraft] = useState("");
  const composeRef = useRef<HTMLTextAreaElement>(null);
  const keyRow = useRef<HTMLDivElement>(null);
  const edges = useOverflowEdges(keyRow);

  // An armed modifier must not outlive the bar that shows it.
  useEffect(() => resetModifiers, []);

  const openCompose = () => {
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

  const bar = (
    <div
      className={cn(
        "border-t bg-background",
        floating && "fixed inset-x-0 z-50 -translate-y-full",
      )}
      style={
        floating && box
          ? {
              top: box.top + box.height,
              paddingLeft: "env(safe-area-inset-left)",
              paddingRight: "env(safe-area-inset-right)",
            }
          : undefined
      }
    >
      {composing ? (
        <div className="flex flex-col gap-1 border-b p-1">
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
      <div
        role="toolbar"
        aria-label="Terminal keys"
        className={cn(ROW_HEIGHT, "flex items-center gap-1.5 py-1 pr-1")}
      >
        <div
          ref={keyRow}
          data-overflow={edges}
          className={cn(
            "flex min-w-0 flex-1 items-center gap-1.5 self-stretch overflow-x-auto overscroll-x-contain pl-1 [-webkit-touch-callout:none]",
            "[scrollbar-width:none] [&::-webkit-scrollbar]:hidden",
            "data-[overflow=end]:[mask-image:linear-gradient(to_right,#000_calc(100%-2rem),transparent)]",
            "data-[overflow=start]:[mask-image:linear-gradient(to_left,#000_calc(100%-2rem),transparent)]",
            "data-[overflow=both]:[mask-image:linear-gradient(to_right,transparent,#000_2rem,#000_calc(100%-2rem),transparent)]",
          )}
        >
          <Button
            variant="outline"
            className={KEY}
            onMouseDown={keepFocus}
            onClick={() => sendKey(leafId, "esc")}
          >
            Esc
          </Button>
          {/* The phone cannot force a repaint, so a desynced grid would stay broken. */}
          <Button
            variant="outline"
            className={KEY}
            title="Repaint the screen"
            onMouseDown={keepFocus}
            onClick={() => writeToSession(leafId, REDRAW)}
          >
            Redraw
          </Button>
          <ModifierKey name="ctrl" label="Ctrl" />
          <ModifierKey name="alt" label="Alt" />
          <Button
            variant="outline"
            className={KEY}
            onMouseDown={keepFocus}
            onClick={() => sendKey(leafId, "tab")}
          >
            Tab
          </Button>
          <Button
            variant="outline"
            className={KEY}
            aria-label="Shift-Tab"
            onMouseDown={keepFocus}
            onClick={() => sendKey(leafId, "shift-tab")}
          >
            ⇧Tab
          </Button>
          {ARROWS.map((a) => (
            <ArrowKey key={a.key} leafId={leafId} arrow={a} />
          ))}
          {SYMBOLS.map((s) => (
            <Button
              key={s.label}
              variant="outline"
              className={KEY}
              aria-label={s.label}
              onMouseDown={keepFocus}
              onClick={() =>
                writeToSession(leafId, applyTypedModifiers(s.text))
              }
            >
              {s.text}
            </Button>
          ))}
          <Button
            variant="outline"
            className={KEY}
            onMouseDown={keepFocus}
            onClick={() => {
              void readTerminalClipboard().then((t) => sendPaste(leafId, t));
            }}
          >
            Paste
          </Button>
          <Button
            variant={composing ? "default" : "outline"}
            className={KEY}
            aria-expanded={composing}
            onClick={() => (composing ? closeCompose() : openCompose())}
          >
            Compose
          </Button>
        </div>
        {/* Outside the scroller: the one key that must never be past the edge. */}
        <KeyboardKey leafId={leafId} up={box?.keyboard === true} />
      </div>
    </div>
  );

  // While floating, the spacer holds the row's height so lifting it onto the
  // keyboard never resizes the grid, and so never resizes the pty.
  return <div className={cn("shrink-0", floating && ROW_HEIGHT)}>{bar}</div>;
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
    // surface would paint over the key bar and the chrome around it. The clip
    // that bounds it has to sit on the parent, and only while the fingers are
    // down: a standing clip would cut anything a pane wants to overhang with.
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
 * Mounts the key bar and touch gestures for the focused pane of the active
 * terminal tab. `compact` is the phone BUILD (useCompactLayout), never a
 * width, so a narrow desktop window gets neither the bar nor the gestures.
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
