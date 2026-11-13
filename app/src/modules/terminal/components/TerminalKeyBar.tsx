import { Button } from "@/components/ui/button";
import { KeyboardDownGlyph } from "@/components/ui/keyboard-down-glyph";
import { Textarea } from "@/components/ui/textarea";
import { AddFiles, NotInserted } from "@/features/attachments/AddFiles";
import { createHyllaClient, type SavedAttachment } from "@/lib/hylla";
import { labelInName } from "@/lib/labelInName";
import { linkRemoved, onLinkRemoved } from "@/lib/remote/linkStatus";
import { appliedZoom } from "@/lib/useZoom";
import { useWorkingFolder } from "@/lib/workingFolder";
import { useKeyboardKeys, useStandingKeys } from "@/mobile/KeyboardKeysBar";
import { raisesKeyboard } from "@/mobile/keyboardKeys";
import {
  restingLayoutHeight,
  type ViewportBox,
  viewportBox,
} from "@/mobile/viewport";
import { usePreferencesStore } from "@/modules/settings/preferences";
import type { Tab } from "@/modules/tabs";
import {
  CommandIcon,
  KeyboardIcon,
  PencilEdit02Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import {
  type RefObject,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { createPortal, flushSync } from "react-dom";
import { useDesktopPlatform } from "../lib/desktopPlatform";
import {
  armModifiers,
  type ChordAction,
  type ChordContext,
  getModifiers,
  pasteBytes,
  resetModifiers,
  subscribeModifiers,
} from "../lib/keyBar";
import { KEYS_OPEN_FLAG, useTerminalKeysSlot } from "../lib/keysSlot";
import { noteTypedInto } from "../lib/mirrorFit";
import { findLeafCwd } from "../lib/panes";
import { clampZoom, MAGNIFY_MIN, trackPinch } from "../lib/pinchGesture";
import { trackTerminalPointer } from "../lib/pointerSelection";
import { formatDroppedPaths } from "../lib/quoteShellPath";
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
  reportPasteFailure,
  writeTerminalClipboard,
} from "../lib/terminalClipboard";
import {
  type HeldWord,
  holdWordAt,
  selectedText,
  selectionIn,
  wordCellsAt,
} from "../lib/textLayer";
import {
  LONG_PRESS_MS,
  TOUCH_SLOP_PX,
  touchSelectionFor,
  trackTerminalPress,
} from "../lib/touchSelection";
import { APP_DRAWS_TOUCH_SELECTION } from "../lib/touchSelectionSwitch";
import { useTap } from "../lib/useTap";
import {
  desktopPtyForLeaf,
  leafCwd,
  writeToSession,
} from "../lib/useTerminalSession";
import { NerdFontNotice } from "./NerdFontNotice";
import { modifierNames, TerminalKeySheet } from "./TerminalKeySheet";
import { TerminalTouchSelection } from "./TerminalTouchSelection";

/** Ctrl+L: every shell and TUI repaints on it. */
const REDRAW = "\x0c";

// A key that took focus would drop the soft keyboard mid-sequence.
const keepFocus = (e: { preventDefault: () => void }) => e.preventDefault();

/**
 * Return rides in the same write so it can never overtake the paste. False
 * when the terminal has no shell to take it.
 */
function sendPaste(leafId: number, text: string, enter = false): boolean {
  if (text.length === 0) return true;
  const bracketed =
    getSlotForLeaf(leafId)?.term.modes.bracketedPasteMode ?? false;
  const sent = writeToSession(
    leafId,
    pasteBytes(text, bracketed) + (enter ? "\r" : ""),
  );
  if (sent) noteTypedInto(leafId);
  return sent;
}

/**
 * A failed read is shown by the clipboard module; text read for a terminal
 * whose shell is gone is shown the same way, never dropped unseen.
 */
async function pasteClipboard(leafId: number): Promise<void> {
  const text = await readTerminalClipboard();
  if (text !== null && !sendPaste(leafId, text)) {
    reportPasteFailure("this terminal's shell is not running");
  }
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
      size="icon-touch"
      aria-label={label}
      title={label}
      data-testid="terminal-keyboard-toggle"
      onMouseDown={keepFocus}
      onClick={() => {
        // The one bar above the keyboard, so it hides it for any field on
        // this screen; only the terminal's own is a choice that lasts.
        const active = document.activeElement;
        if (up && raisesKeyboard(active)) active.blur();
        else if (up) hideSoftKeyboard(field());
        else showSoftKeyboard(field(), () => focusSlot(leafId));
      }}
    >
      {up ? (
        <KeyboardDownGlyph />
      ) : (
        <HugeiconsIcon icon={KeyboardIcon} strokeWidth={1.6} />
      )}
    </Button>
  );
}

/**
 * A strip button's face. Keys and Compose behave alike: each is its word, and
 * on a strip too narrow for the words beside the terminal's name and who holds
 * it, as under a big text size, each gives way to its mark together, at the
 * one size every mark on the strip takes (`Button`); the button's name stays
 * the word.
 */
function StripLabel({
  icon,
  word,
}: {
  icon: typeof CommandIcon;
  word: string;
}) {
  return (
    <>
      <HugeiconsIcon
        icon={icon}
        strokeWidth={1.6}
        aria-hidden="true"
        data-strip-mark
        className="hidden @max-[22rem]:block"
      />
      <span data-strip-word className="@max-[22rem]:sr-only">
        {word}
      </span>
    </>
  );
}

/**
 * What is held for the next typed key, as its marks ("⌃⌥") and in words
 * ("Control Option"); both empty while nothing is.
 */
function useArmed(macKeyNames: boolean): { marks: string; words: string } {
  const held = useSyncExternalStore(subscribeModifiers, () => {
    const mods = getModifiers();
    return modifierNames(macKeyNames)
      .filter((m) => m.mod !== "cmd" && mods[m.mod] !== "off")
      .map((m) => m.mod)
      .join(" ");
  });
  const defs = modifierNames(macKeyNames).filter((m) =>
    held.split(" ").includes(m.mod),
  );
  return {
    marks: defs.map((m) => m.label).join(""),
    words: defs.map((m) => m.name).join(" "),
  };
}

type Props = {
  leafId: number;
  /** The terminal's folder on the desktop; a file added in Compose belongs to its project. */
  cwd?: string | null;
};

/**
 * `path` written into `value` where the cursor is, as a dropped file's path
 * is written into a terminal: shell-quoted, with a space either side.
 */
export function withPathAt(
  value: string,
  path: string,
  start: number,
  end: number = start,
): { value: string; caret: number } {
  const before = value.slice(0, start);
  const lead = before === "" || /\s$/.test(before) ? "" : " ";
  const inserted = `${lead}${formatDroppedPaths([path])}`;
  return {
    value: before + inserted + value.slice(end),
    caret: start + inserted.length,
  };
}

/**
 * The keys a phone keyboard lacks, behind one button. A standing row of them
 * took two rows from every terminal, and a full-screen program's prompt and
 * status lines were what it pushed out of view.
 */
export function TerminalKeyBar({ leafId, cwd = null }: Props) {
  const box = useKeyboardBox();
  const client = useMemo(() => createHyllaClient(), []);
  const workingFolder = useWorkingFolder((s) => s.folder);
  const slot = useTerminalKeysSlot();
  const desktopOs = useDesktopPlatform();
  const desktopIsMac = desktopOs === "macos";
  const macKeyNames = desktopOs === null || desktopIsMac;
  const armed = useArmed(macKeyNames);
  const [open, setOpen] = useState(false);
  const [sheetHeight, setSheetHeight] = useState(0);
  const [pad, setPad] = useState(0);
  const [composing, setComposing] = useState(false);
  const [draft, setDraft] = useState("");
  // Said under the box when Insert or Send finds nothing in it.
  const [composeNote, setComposeNote] = useState<string | null>(null);
  const composeNoteId = useId();
  const autocorrect = usePreferencesStore((s) => s.terminalComposeAutocorrect);
  const composeRef = useRef<HTMLTextAreaElement>(null);
  const composeId = useId();
  // The terminal's keys stand above the keyboard; a second bar would bury them.
  const ownKeys = useKeyboardKeys("own");
  // Its keyboard key hides the keyboard for any field on this screen.
  const standing = useStandingKeys();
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

  // The sheet leaves the terminal free to touch, so a tap that types into it
  // brings the keyboard up under the sheet. The keyboard rising is the
  // reader going back to typing: the sheet goes, as the keyboard replaced it.
  // A rise, never the keyboard simply being up: it is still sliding away
  // as the sheet opens.
  const keyboardUp = box?.keyboard === true;
  const keyboardWasUpBefore = useRef(keyboardUp);
  // biome-ignore lint/correctness/useExhaustiveDependencies: the keyboard's rise is the trigger; `open` and `setSheet` are read as they stand then.
  useEffect(() => {
    const rose = keyboardUp && !keyboardWasUpBefore.current;
    keyboardWasUpBefore.current = keyboardUp;
    if (rose && open) setSheet(false, false);
  }, [keyboardUp]);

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
      if (writeToSession(leafId, action.data)) noteTypedInto(leafId);
    } else if (action.kind === "paste") {
      void pasteClipboard(leafId);
    } else {
      const term = getSlotForLeaf(leafId)?.term;
      const text = term ? selectedText(term) : "";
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
    setComposeNote(null);
    focusSlot(leafId);
  };
  // One paste, so a shell or an agent's prompt sees the draft whole; Send
  // then presses Return, Insert leaves the line for editing.
  const deliverCompose = (enter: boolean) => {
    // The box, never the last change event: dictation and a keyboard that
    // types for the reader fill it with no key pressed, and their event can
    // arrive after this tap or not at all.
    const text = composeRef.current?.value ?? draft;
    if (text.length === 0) {
      setComposeNote(enter ? "Nothing to send" : "Nothing to insert");
      composeRef.current?.focus();
      return;
    }
    if (!sendPaste(leafId, text, enter)) {
      // The reader's message outlives a shell that is not there to take it.
      setDraft(text);
      setComposeNote(enter ? "Not sent: no shell" : "Not inserted: no shell");
      composeRef.current?.focus();
      return;
    }
    setDraft("");
    closeCompose();
  };
  // The folder the shell is in, asked of the desktop as the bar appears and
  // again as Compose opens: a mirrored terminal's tab carries none, because
  // the link does not pass on the shell's own folder reports.
  const [shellDir, setShellDir] = useState<string | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `composing` is the trigger; the shell may have moved since the bar appeared.
  useEffect(() => {
    if (cwd !== null) return;
    const id = desktopPtyForLeaf(leafId);
    if (id === null) return;
    let live = true;
    invoke<string | null>("pty_cwd", { id }).then(
      (dir) => live && setShellDir(dir),
      // Not knowing is said where it matters: the "+" refuses then.
      (e: unknown) => console.warn("[hylla] the terminal's folder:", e),
    );
    return () => {
      live = false;
    };
  }, [composing, cwd, leafId]);
  // A file added here is saved on the desktop; its path there is what the
  // terminal's program is given: written where Compose's cursor was while
  // Compose is open, else typed into the terminal as one paste, never run.
  const givePath = (saved: SavedAttachment) => {
    const field = composeRef.current;
    if (field === null) {
      if (!sendPaste(leafId, formatDroppedPaths([saved.path]))) {
        throw new NotInserted(
          "Saved. No shell to type it into.",
          `Saved to ${saved.path}`,
        );
      }
      return;
    }
    const value = field.value;
    const start = field.selectionStart ?? value.length;
    const end = field.selectionEnd ?? start;
    const next = withPathAt(value, saved.path, start, end);
    flushSync(() => {
      setDraft(next.value);
      setComposeNote(null);
    });
    field.setSelectionRange(next.caret, next.caret);
  };

  const buttons = (
    <div
      ref={standing}
      role="toolbar"
      aria-label="Terminal keys"
      className="flex shrink-0 items-center gap-1"
    >
      {/* Far left, beside Compose: the one "+" on this bar (DL-532). */}
      <AddFiles
        client={client}
        dir={cwd ?? shellDir ?? leafCwd(leafId) ?? workingFolder}
        pasteFrom={composing ? composeRef : undefined}
        compact
        inBar
        onSaved={givePath}
      />
      <Button
        variant={armed.marks ? "default" : "outline"}
        size="touch"
        data-testid="terminal-keys-open"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={
          armed.words
            ? labelInName(
                armed.marks,
                `Keys. ${armed.words} held for the next key.`,
              )
            : "Keys"
        }
        onMouseDown={keepFocus}
        // It announces itself as expandable, so a second press collapses.
        onClick={() => setSheet(!open)}
      >
        {/* The strip's one font, as Compose beside it; the marks in the font
            that has them (`font-keys`). */}
        {armed.marks ? (
          <>
            <span data-key-marks className="font-keys">
              {armed.marks}
            </span>{" "}
            +
          </>
        ) : (
          <StripLabel icon={CommandIcon} word="Keys" />
        )}
      </Button>
      {/* On the bar itself, not only in the sheet: a longer message is
          written often enough that two taps to reach it were one too many. */}
      <Button
        variant={composing ? "default" : "outline"}
        size="touch"
        data-testid="terminal-compose-open"
        aria-expanded={composing}
        aria-controls={composing ? composeId : undefined}
        aria-label="Compose"
        title="Write a message, then send it to the terminal"
        onMouseDown={keepFocus}
        // It announces itself as expandable, so a second tap must collapse.
        onClick={composing ? closeCompose : openCompose}
      >
        <StripLabel icon={PencilEdit02Icon} word="Compose" />
      </Button>
      <KeyboardKey leafId={leafId} up={box?.keyboard === true} />
    </div>
  );

  return (
    <>
      {composing ? (
        // Stacked over the terminal above it: a mirrored grid is sized by the
        // desktop and overhangs its pane, and an unpositioned box would sit
        // under that overhang, its buttons under the terminal's own layers.
        <div
          id={composeId}
          ref={ownKeys}
          className="relative z-10 flex shrink-0 flex-col gap-1 border-t bg-background p-1"
        >
          <Textarea
            ref={composeRef}
            aria-label="Compose"
            // Says what the empty box is for; the name stays on the toggle's word.
            placeholder="Type here, then Insert or Send"
            value={draft}
            onChange={(e) => {
              setDraft(e.target.value);
              setComposeNote(null);
            }}
            aria-describedby={composeNote ? composeNoteId : undefined}
            // A writing app's keyboard by default, because Compose is where
            // prose is written; the setting gives commands back their raw
            // keyboard. The terminal's own input is untouched by either.
            autoCorrect={autocorrect ? "on" : "off"}
            autoCapitalize={autocorrect ? "sentences" : "off"}
            spellCheck
          />
          {/* On the page before it has anything to say: a live region added
              with its words already in it is not read out. */}
          <p id={composeNoteId} role="status" className="px-1 text-body">
            {composeNote}
          </p>
          <div className="flex justify-end gap-1">
            <Button variant="ghost" size="touch" onClick={closeCompose}>
              Cancel
            </Button>
            <Button
              variant="outline"
              size="touch"
              title="Paste into the line without pressing Return"
              onClick={() => deliverCompose(false)}
            >
              Insert
            </Button>
            <Button
              size="touch"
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
        <div
          data-testid="terminal-keys-strip"
          className="flex shrink-0 justify-end border-t bg-background p-1"
        >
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
        macKeyNames={macKeyNames}
        onAction={act}
        onArm={(mods) => armModifiers(mods, context)}
        onPaste={() => void pasteClipboard(leafId)}
        onCompose={openCompose}
        onRedraw={() => writeToSession(leafId, REDRAW)}
        onHeight={setSheetHeight}
      />
    </>
  );
}

/**
 * xterm 6.0.0 owns no touch gesture, so the phone gets them here: pinch
 * magnifies the pixels for as long as the fingers are down. A long-press on
 * a word selects it: in the terminal's own selection, with the app's handles
 * and Copy bar (`touchSelection.ts`), or, with the switch in
 * `touchSelectionSwitch.ts` off, in the text laid over the grid for iOS to
 * select (`textLayer.ts`). With the app's own, a mouse's drag over a program
 * that took the mouse selects in it too (`pointerSelection.ts`). A long-press
 * where there are none opens Paste, as
 * a text field's empty space does; the grid is no text field, so the system
 * offers no Paste of its own.
 *
 * The magnifier is deliberately not a font change: the font is what the grid
 * is measured from, so writing it would refit, resize the pty, and reflow the
 * desktop's own terminal — a gesture must not reach that far, and it must not
 * reach the saved size either, which the phone sets in Settings.
 */
function useTerminalGestures(
  surface: RefObject<HTMLElement | null> | undefined,
  leafId: number,
): { at: PressedAt | null; dismiss: () => void } {
  const [at, setAt] = useState<PressedAt | null>(null);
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
    const resetPinch = () => {
      unpinch();
      // Unbinding mid-pinch reports no release, and a left-behind scale or
      // clip would outlive the gesture on a surface that is still on screen.
      el.style.transform = "";
      el.style.transformOrigin = "";
      if (clip) clip.style.overflow = "";
    };
    if (APP_DRAWS_TOUCH_SELECTION) {
      const term = () => getSlotForLeaf(leafId)?.term;
      const unpress = trackTerminalPress(el, {
        term,
        onPress: () => setAt(null),
        onEmptyHold: (p) => setAt(p),
        wordAt: wordCellsAt,
      });
      const unpoint = trackTerminalPointer(el, { term });
      return () => {
        unpress();
        unpoint();
        resetPinch();
        // A selection in a terminal no longer shown ends with it.
        const t = term();
        if (t) touchSelectionFor(t).clear();
      };
    }
    let press: {
      x: number;
      y: number;
      timer: ReturnType<typeof setTimeout>;
    } | null = null;
    let pressed = false;
    /**
     * The word a press that ends now selects, held by its cells: output
     * arriving while the finger is down lays its row again.
     */
    let liftSelects: HeldWord | null = null;
    const dropLift = () => {
      liftSelects?.dispose();
      liftSelects = null;
    };
    const cancelPress = () => {
      if (press) clearTimeout(press.timer);
      press = null;
    };
    const longPress = (x: number, y: number) => {
      const term = getSlotForLeaf(leafId)?.term;
      if (!term || !wordCellsAt(term, x, y)) {
        pressed = true;
        setAt({ x, y });
        return;
      }
      // The system selects the word itself, except while the terminal's own
      // input has the focus: iOS then gives the press to that field. The
      // field lets go, which takes the keyboard down as a selection anywhere
      // else does, and the word is selected once the finger lifts: a
      // selection made under the finger is dropped when the press ends.
      const typing = document.activeElement;
      if (!(typing instanceof HTMLElement) || !el.contains(typing)) return;
      const word = holdWordAt(term, x, y);
      if (!word) return;
      pressed = true;
      dropLift();
      liftSelects = word;
      typing.blur();
    };
    const onStart = (e: TouchEvent) => {
      setAt(null);
      cancelPress();
      if (e.touches.length !== 1) return;
      // While words are selected a press is the selection's: its handles, or
      // the system's own press that moves or drops it. A menu of ours would
      // open over the system's.
      if (selectionIn(el)) return;
      const { clientX: x, clientY: y } = e.touches[0];
      press = {
        x,
        y,
        timer: setTimeout(() => {
          press = null;
          longPress(x, y);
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
      const word = liftSelects;
      liftSelects = null;
      if (word && e.type === "touchend") {
        setTimeout(() => {
          word.select();
          word.dispose();
        }, 0);
      } else word?.dispose();
    };
    const opts = { capture: true, passive: false } as const;
    el.addEventListener("touchstart", onStart, opts);
    el.addEventListener("touchmove", onMove, opts);
    el.addEventListener("touchend", onEnd, opts);
    el.addEventListener("touchcancel", onEnd, opts);
    return () => {
      cancelPress();
      dropLift();
      resetPinch();
      el.removeEventListener("touchstart", onStart, opts);
      el.removeEventListener("touchmove", onMove, opts);
      el.removeEventListener("touchend", onEnd, opts);
      el.removeEventListener("touchcancel", onEnd, opts);
    };
  }, [surface, leafId]);
  // A press on no words answers with Paste alone. iOS can still select the
  // nearest words for the same press, and its Copy menu would open over them
  // beside ours: while Paste is offered, any selection in the grid is that one.
  useEffect(() => {
    const el = surface?.current;
    if (!el || at === null) return;
    const drop = () => {
      if (selectionIn(el)) el.ownerDocument.getSelection()?.removeAllRanges();
    };
    drop();
    el.ownerDocument.addEventListener("selectionchange", drop);
    return () => el.ownerDocument.removeEventListener("selectionchange", drop);
  }, [surface, at]);
  return { at, dismiss: () => setAt(null) };
}

/** Where a long-press with no words under it landed. */
type PressedAt = { x: number; y: number };

/** Space kept between the menu and the screen's edge, and the finger. */
const MENU_GAP_PX = 12;

/** One item of the edit menu: it acts on the finger's tap, as the Keys sheet's do. */
function EditMenuItem({ label, onTap }: { label: string; onTap: () => void }) {
  const tap = useTap(onTap);
  return (
    <Button size="touch" variant="ghost" onMouseDown={keepFocus} {...tap}>
      {label}
    </Button>
  );
}

/**
 * The terminal's edit menu, above the finger as iOS puts a text field's.
 * Paste goes the Keys sheet's way, one paste the program sees whole; a
 * clipboard filled by another app is first offered to the person by iOS's
 * own Paste, which is the system's consent and not Hylla's to skip.
 */
function TerminalEditMenu({
  leafId,
  at,
  dismiss,
}: {
  leafId: number;
  at: PressedAt;
  dismiss: () => void;
}) {
  const menuRef = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState<{ left: number; top: number } | null>(
    null,
  );
  // Measured, so a press near an edge leaves the whole menu on screen.
  useLayoutEffect(() => {
    const el = menuRef.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    const maxLeft = window.innerWidth - width - MENU_GAP_PX;
    const left = Math.max(MENU_GAP_PX, Math.min(at.x - width / 2, maxLeft));
    const above = at.y - MENU_GAP_PX - height;
    setPlace({
      left,
      top: above >= MENU_GAP_PX ? above : at.y + MENU_GAP_PX * 2,
    });
  }, [at]);
  return (
    <div
      ref={menuRef}
      role="toolbar"
      aria-label="Edit"
      data-testid="terminal-edit-menu"
      className="fixed z-50 flex gap-1 rounded-lg border bg-background p-1 shadow-md"
      style={
        place
          ? { left: place.left, top: place.top }
          : { left: at.x, top: at.y, visibility: "hidden" }
      }
    >
      <EditMenuItem
        label="Paste"
        onTap={() => {
          dismiss();
          void pasteClipboard(leafId);
        }}
      />
    </div>
  );
}

function PhoneTerminalControls({
  leafId,
  cwd,
  surface,
}: {
  leafId: number;
  cwd: string | null;
  surface?: RefObject<HTMLElement | null>;
}) {
  const { at, dismiss } = useTerminalGestures(surface, leafId);
  return (
    <>
      <NerdFontNotice />
      <TerminalKeyBar leafId={leafId} cwd={cwd} />
      {APP_DRAWS_TOUCH_SELECTION ? <TerminalTouchSelection /> : null}
      {at ? (
        <TerminalEditMenu leafId={leafId} at={at} dismiss={dismiss} />
      ) : null}
    </>
  );
}

/**
 * Mounts the keys button and touch gestures for the focused pane of the
 * active terminal tab. `compact` is the phone BUILD (useCompactLayout), never
 * a width, so a narrow desktop window gets neither. A phone the computer
 * removed gets none of it: nothing it typed or added could arrive, and
 * Pair again, on the link's band, is its one way back.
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
  const removed = useSyncExternalStore(onLinkRemoved, linkRemoved);
  if (!compact || removed) return null;
  const tab = tabs.find((t) => t.id === activeId);
  if (tab?.kind !== "terminal" || tab.cold) return null;
  return (
    <PhoneTerminalControls
      key={tab.activeLeafId}
      leafId={tab.activeLeafId}
      cwd={findLeafCwd(tab.paneTree, tab.activeLeafId) ?? tab.cwd ?? null}
      surface={surface}
    />
  );
}
