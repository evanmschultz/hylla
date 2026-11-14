import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  type ComponentProps,
  type ReactElement,
  type RefObject,
  useEffect,
  useRef,
  useState,
} from "react";

/** How long the rest of a press may still come: past WebKit's double-tap wait. */
const PRESS_REST_MS = 1000;

/** What ends a press's rest: the next press or key. */
const ENDS = ["pointerdown", "keydown"] as const;

/**
 * Keeps the rest of a press already stopped as it went down, its lift and
 * the click after, from everything on the page: the press shut a list, and
 * what lies under it must not act. `onLift` runs as a finger lifts, where iOS
 * still lets focus raise the keyboard. Ends at the click, at the next press
 * or key, at a cancelled press, as a scroll is, or once no click can still
 * come: a key's click, or a later press's, is never taken.
 */
export function swallowPress(finger: boolean, onLift: () => void): void {
  const stop = (e: Event): void => {
    e.stopPropagation();
    if (e.cancelable) e.preventDefault();
  };
  const lift = (e: Event): void => {
    stop(e);
    if (finger) onLift();
  };
  const click = (e: Event): void => {
    stop(e);
    end();
  };
  const kinds: [string, (e: Event) => void][] = [
    ["pointerup", stop],
    ["mousedown", stop],
    ["mouseup", stop],
    ["touchend", lift],
    ["click", click],
  ];
  let next = 0;
  const end = (): void => {
    window.clearTimeout(timer);
    window.clearTimeout(next);
    for (const [kind, on] of kinds)
      document.removeEventListener(kind, on, true);
    for (const kind of ENDS) document.removeEventListener(kind, end, true);
    document.removeEventListener("pointercancel", end, true);
  };
  for (const [kind, on] of kinds) document.addEventListener(kind, on, true);
  // Added once this press is over, so only the next one ends it.
  next = window.setTimeout(() => {
    for (const kind of ENDS) document.addEventListener(kind, end, true);
  }, 0);
  document.addEventListener("pointercancel", end, true);
  const timer = window.setTimeout(end, PRESS_REST_MS);
}

/**
 * A menu a press outside only shuts: what is under the press never hears
 * it, its lift or its click, so a tap meant to shut the list never acts on
 * the page beneath, as it folded the card's thread on the phone. Heard
 * before the page's own handlers, while the list is open. Each opens and
 * shuts on its own, as a second one drawn hidden for a narrower layout must
 * not open with it.
 */
export function OutsideOnlyShuts({
  trigger,
  onOpenChange,
  onPressOutside,
  contentRef,
  onCloseAutoFocus,
  children,
  ...content
}: {
  trigger: ReactElement;
  onOpenChange: (open: boolean) => void;
  /** A press outside shut it; `touch` where a finger or pen made it. */
  onPressOutside: (touch: boolean) => void;
  contentRef: RefObject<HTMLDivElement | null>;
} & Omit<ComponentProps<typeof DropdownMenuContent>, "ref">): ReactElement {
  const [open, setOpen] = useState(false);
  // Open, or shut and still drawn until its close puts focus back: what gave
  // way for the list stays away until then (`data-list-active`).
  const [active, setActive] = useState(false);
  const list = useRef<HTMLDivElement | null>(null);
  const change = (next: boolean): void => {
    setOpen(next);
    if (next) setActive(true);
    onOpenChange(next);
  };
  const latest = useRef({ change, onPressOutside });
  latest.current = { change, onPressOutside };
  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent): void => {
      const at = e.target;
      const shown = list.current;
      if (!(at instanceof Node) || shown === null || shown.contains(at)) return;
      // Its own button opens and shuts it as it always does.
      if (
        at instanceof Element &&
        shown.id !== "" &&
        at.closest(`[aria-controls="${CSS.escape(shown.id)}"]`) !== null
      )
        return;
      e.stopPropagation();
      if (e.cancelable) e.preventDefault();
      latest.current.onPressOutside(
        e.pointerType === "touch" || e.pointerType === "pen",
      );
      latest.current.change(false);
    };
    document.addEventListener("pointerdown", onDown, true);
    return () => document.removeEventListener("pointerdown", onDown, true);
  }, [open]);
  return (
    <DropdownMenu modal={false} open={open} onOpenChange={change}>
      <DropdownMenuTrigger asChild data-list-active={active ? "" : undefined}>
        {trigger}
      </DropdownMenuTrigger>
      <DropdownMenuContent
        ref={(el) => {
          // Cleared only where it still names this list, not another's.
          if (el !== null || contentRef.current === list.current)
            contentRef.current = el;
          list.current = el;
        }}
        {...content}
        // Called once the list is gone, as focus is put back: the close is
        // done, with or without its animation.
        onCloseAutoFocus={(e) => {
          onCloseAutoFocus?.(e);
          setActive(false);
        }}
      >
        {children}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
