import { Button } from "@/components/ui/button";
import { KeyboardDownGlyph } from "@/components/ui/keyboard-down-glyph";
import { cn } from "@/lib/utils";
import { useTap } from "@/modules/terminal/lib/useTap";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ReactElement,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { createPortal } from "react-dom";
import {
  declareKeyboardKeys,
  declareStandingKeys,
  holdsBar,
  type KeyboardBarKey,
  type KeyboardBarKeys,
  keyboardKeysChanged,
  keyboardKeysVersion,
  keysFor,
  standingKeysFor,
  subscribeKeyboardKeys,
} from "./keyboardKeys";
import { setKeyboardBarHeight } from "./viewport";

/** Set on the document root while the bar is on screen. */
export const KEYBOARD_BAR_FLAG = "keyboardBar";

/** The bar itself: a touch on it is a touch on the keyboard's own keys. */
export const KEYBOARD_BAR = "[data-keyboard-bar]";

/** The bar's Hide keyboard key. */
export const KEYBOARD_BAR_HIDE = "[data-keyboard-bar-hide]";

/**
 * Declares the keys a screen puts on the bar, for every field inside the
 * element the returned ref is given. The screen's current keys are read at
 * each render of the bar, and each render of the screen tells the bar, so a
 * key's state follows the screen's own.
 */
export function useKeyboardKeys(
  keys: KeyboardBarKeys,
): (el: HTMLElement | null) => void {
  const latest = useRef(keys);
  latest.current = keys;
  const release = useRef<(() => void) | null>(null);
  useEffect(() => {
    keyboardKeysChanged();
  });
  return useCallback((el: HTMLElement | null) => {
    release.current?.();
    release.current = el ? declareKeyboardKeys(el, () => latest.current) : null;
  }, []);
}

/**
 * Declares the element the returned ref is given as a bar of the screen's own
 * that stands above the keyboard with a key to hide it, as the terminal's
 * strip does. A field on the same screen then gets no second bar under it.
 */
export function useStandingKeys(): (el: HTMLElement | null) => void {
  const release = useRef<(() => void) | null>(null);
  return useCallback((el: HTMLElement | null) => {
    release.current?.();
    release.current = el ? declareStandingKeys(el) : null;
  }, []);
}

/**
 * Marks a list's button while the list is open, and while it shuts until
 * focus is back where it was opened from.
 */
const LIST_ACTIVE = "data-list-active";

/**
 * The field the bar stands for, with focus now on `active`. A list opened
 * from the field's own form keeps the bar for the field while it is open and
 * until its close gives focus back: the bar does not go and come back, and
 * the screen it makes room in does not move twice.
 */
function barFieldFor(
  was: HTMLElement | null,
  active: Element | null,
): HTMLElement | null {
  if (holdsBar(active)) return active.isConnected ? active : null;
  if (was === null || !was.isConnected || !holdsBar(was)) return null;
  const form = was.closest("form");
  return form?.querySelector(`[${LIST_ACTIVE}]`) ? was : null;
}

/** The field the keyboard is up for, or what holds the bar in its place. */
function useTypingField(): HTMLElement | null {
  const [field, setField] = useState<HTMLElement | null>(() =>
    barFieldFor(null, document.activeElement),
  );
  useEffect(() => {
    let pending: ReturnType<typeof setTimeout> | null = null;
    const read = () => {
      pending = null;
      setField((was) => barFieldFor(was, document.activeElement));
    };
    const onFocusIn = () => {
      if (pending !== null) clearTimeout(pending);
      read();
    };
    // Later, not now: focus moving from one field to the next leaves the
    // first before it reaches the second, and the bar must not blink between.
    const onFocusOut = () => {
      if (pending === null) pending = setTimeout(read, 0);
    };
    // A field typed into can stop raising the keyboard where it stands, as one
    // made read-only or taken off the screen, and start again where it
    // stands, as that field made writable with focus still in it: no focus
    // moves either way, so no focus event says so.
    const onChange = () => {
      setField((was) => barFieldFor(was, document.activeElement));
    };
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("focusout", onFocusOut, true);
    const unsubscribe = subscribeKeyboardKeys(onChange);
    return () => {
      if (pending !== null) clearTimeout(pending);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("focusout", onFocusOut, true);
      unsubscribe();
    };
  }, []);
  // A list's close can end with focus on the page, as a press with no lift
  // does: no focus moves, so its mark going is what says the bar goes.
  useEffect(() => {
    const form = field?.closest("form");
    if (!form) return;
    const observer = new MutationObserver(() =>
      setField((was) => barFieldFor(was, document.activeElement)),
    );
    observer.observe(form, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: [LIST_ACTIVE],
    });
    return () => observer.disconnect();
  }, [field]);
  return field;
}

// A key that took focus would put the keyboard away under the finger.
const keepFocus = (e: { preventDefault: () => void }) => e.preventDefault();
// An open panel closes at a press outside it, and the bar is drawn outside
// every panel; a key pressed for a field inside one must leave it open.
const staysInside = (e: { stopPropagation: () => void }) => e.stopPropagation();

/** A panel drawn in from the side, over a dimmed screen, that holds `field`. */
function sidePanelOf(field: HTMLElement): HTMLElement | null {
  return field.closest<HTMLElement>(
    '[data-slot="sheet-content"][data-side="left"], [data-slot="sheet-content"][data-side="right"]',
  );
}

/**
 * The span the bar takes: the whole screen, or for a field in a side panel,
 * that panel's own width, so it is the panel's last row and never runs on
 * under the dimmed screen beside it.
 */
type BarSpan = { left: number; width: number; side: "left" | "right" };

function useBarSpan(field: HTMLElement): BarSpan | null {
  const [span, setSpan] = useState<BarSpan | null>(null);
  useLayoutEffect(() => {
    const panel = sidePanelOf(field);
    if (panel === null) {
      setSpan(null);
      return;
    }
    // Which edge faces the dimmed screen, and so carries the panel's line.
    const side = panel.dataset.side === "right" ? "right" : "left";
    const read = () => {
      const r = panel.getBoundingClientRect();
      setSpan((was) =>
        was !== null && was.left === r.left && was.width === r.width
          ? was
          : { left: r.left, width: r.width, side },
      );
    };
    read();
    // The panel's width is a share of the screen's, so it moves only when the
    // screen does, or as the panel slides in. Not a ResizeObserver: the panel
    // grows and shrinks with the keyboard and with this very bar, and reading
    // it there would chase the bar's own height round the frame.
    panel.addEventListener("animationend", read);
    window.addEventListener("resize", read);
    return () => {
      panel.removeEventListener("animationend", read);
      window.removeEventListener("resize", read);
    };
  }, [field]);
  return span;
}

function Bar({
  field,
  keys,
}: {
  field: HTMLElement;
  keys: Exclude<KeyboardBarKeys, "own">;
}): ReactElement {
  const bar = useRef<HTMLDivElement>(null);
  const span = useBarSpan(field);
  const [warning, setWarning] = useState(false);
  const [expanded, setExpanded] = useState(false);
  useLayoutEffect(() => {
    const form = field.closest<HTMLElement>("[data-composer]");
    if (form === null) return;
    const read = () => {
      const active =
        document.documentElement.dataset.keyboard === "open" &&
        window.matchMedia("(orientation: landscape) and (max-height: 26rem)")
          .matches &&
        form.querySelector("[data-composer-uncertain]") !== null;
      setWarning(active);
      if (active) form.setAttribute("data-phone-send-warning", "");
      else {
        form.removeAttribute("data-phone-send-warning");
        setExpanded(false);
      }
    };
    const observer = new MutationObserver(read);
    observer.observe(form, { childList: true, subtree: true });
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-keyboard"],
    });
    window.addEventListener("resize", read);
    read();
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", read);
      form.removeAttribute("data-phone-send-warning");
    };
  }, [field]);
  const collapsedWarning = warning && !expanded;
  // Before paint: the screen makes room for the bar in the frame it appears.
  useLayoutEffect(() => {
    const el = bar.current;
    if (el === null) return;
    const root = document.documentElement;
    root.dataset[KEYBOARD_BAR_FLAG] = "open";
    const measure = () =>
      setKeyboardBarHeight(
        collapsedWarning ? 0 : el.getBoundingClientRect().height,
      );
    measure();
    const observer =
      typeof ResizeObserver === "undefined"
        ? null
        : new ResizeObserver(measure);
    // The border box: the bar's padding for the home indicator drops as the
    // keyboard comes up, and its content box, the default, does not change,
    // so it would keep the taller height and the screen end short of it.
    observer?.observe(el, { box: "border-box" });
    return () => {
      observer?.disconnect();
      delete root.dataset[KEYBOARD_BAR_FLAG];
      setKeyboardBarHeight(0);
    };
  }, [collapsedWarning]);
  return (
    <div
      ref={bar}
      role="toolbar"
      aria-label="Keyboard keys"
      data-testid="keyboard-bar"
      data-keyboard-bar=""
      onMouseDown={keepFocus}
      onPointerDown={staysInside}
      // On the keyboard's top edge. The screen above has already ended there
      // (`setKeyboardBarHeight`); without a keyboard, at the screen's bottom.
      style={{
        bottom: collapsedWarning
          ? "var(--vv-bottom, 0px)"
          : "max(0px, calc(var(--vv-bottom, 0px) - var(--keyboard-bar-height, 0px)))",
        ...(span ? { left: span.left, width: span.width } : {}),
        ...(collapsedWarning
          ? {
              top: field.closest("form")?.parentElement?.getBoundingClientRect()
                .top,
              bottom: "auto",
              left: "auto",
              right: "var(--safe-right, 0px)",
              width: "auto",
            }
          : {}),
      }}
      data-span={span ? "panel" : "screen"}
      className={cn(
        "pointer-events-auto fixed z-[60] flex items-center gap-1 border-t bg-background pt-1 pb-[calc(var(--safe-bottom,0px)+var(--spacing))] [[data-keyboard=open]_&]:pb-1",
        // A side panel already keeps off the notch; its own edge is the bar's.
        // That edge is a faint line the panel's fill stops inside of, so the
        // bar draws the same line there, not a fill a line's width past it.
        span
          ? [
              "bg-clip-padding px-1",
              span.side === "left" ? "border-r" : "border-l",
            ]
          : "inset-x-0 pr-[calc(var(--safe-right,0px)+var(--spacing))] pl-[calc(var(--safe-left,0px)+var(--spacing))]",
      )}
    >
      {warning && (
        <Button
          variant="outline"
          size="touch"
          aria-label="Show formatting tools"
          aria-expanded={expanded}
          onMouseDown={keepFocus}
          onClick={() => setExpanded((was) => !was)}
        >
          {expanded ? "Hide formatting tools" : "Show formatting tools"}
        </Button>
      )}
      {!collapsedWarning && (
        <div className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto">
          {keys.map((key) => (
            <BarKey key={key.id} barKey={key} />
          ))}
        </div>
      )}
      <HideKey field={field} />
    </div>
  );
}

/**
 * A key on the bar. It acts on a finger's lift, not on the click after it:
 * iOS WebKit can hold that click back or never send it, as it did on the
 * terminal's keys, and a key that waited for it needed a second tap.
 */
function BarKey({ barKey }: { barKey: KeyboardBarKey }): ReactElement {
  const tap = useTap(barKey.run);
  const icon = barKey.icon;
  return (
    <Button
      variant={barKey.pressed ? "default" : "outline"}
      size={icon ? "icon-touch" : "touch"}
      data-testid={`keyboard-bar-${barKey.id}`}
      aria-label={icon ? barKey.label : undefined}
      aria-pressed={barKey.pressed}
      title={barKey.title ?? (icon ? barKey.label : undefined)}
      disabled={barKey.disabled}
      onMouseDown={keepFocus}
      className="shrink-0"
      {...tap}
    >
      {icon ? (
        <HugeiconsIcon icon={icon} strokeWidth={2} aria-hidden="true" />
      ) : (
        barKey.label
      )}
    </Button>
  );
}

function HideKey({ field }: { field: HTMLElement }): ReactElement {
  const tap = useTap(() => field.blur());
  return (
    <Button
      variant="outline"
      size="icon-touch"
      aria-label="Hide keyboard"
      title="Hide keyboard"
      data-testid="keyboard-bar-hide"
      data-keyboard-bar-hide=""
      onMouseDown={keepFocus}
      {...tap}
    >
      <KeyboardDownGlyph />
    </Button>
  );
}

/**
 * Hylla's own bar on top of the on-screen keyboard, for every text field
 * outside the terminal: a key that hides the keyboard, and the keys the
 * screen being typed on declares (`useKeyboardKeys`). iOS's own bar is turned
 * off for the whole app, so without this nothing puts the keyboard away.
 *
 * Mounted by the phone's own shell only (`MobileShell`); the desktop draws no
 * bar.
 */
export function KeyboardBar(): ReactElement | null {
  // What it draws is read from the page and from the screens' declarations,
  // never from its own props or state alone, so nothing here may be memoized.
  "use no memo";
  const field = useTypingField();
  useSyncExternalStore(subscribeKeyboardKeys, keyboardKeysVersion);
  if (field === null || !field.isConnected) return null;
  const keys = keysFor(field);
  if (keys === "own") return null;
  // A bar holding only the hide key, under one that already has it, is two
  // bars for one key.
  if (keys.length === 0 && standingKeysFor(field)) return null;
  // Keyed by field: a panel opened over the screen hides what was already on
  // the page from a screen reader, and a bar drawn afresh is not among it.
  return createPortal(
    <Bar key={fieldKey(field)} field={field} keys={keys} />,
    document.body,
  );
}

const ids = new WeakMap<HTMLElement, number>();
let nextId = 0;
function fieldKey(field: HTMLElement): number {
  let id = ids.get(field);
  if (id === undefined) {
    nextId += 1;
    id = nextId;
    ids.set(field, id);
  }
  return id;
}
