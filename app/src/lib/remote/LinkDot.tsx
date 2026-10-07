import * as React from "react";

/**
 * A small link indicator, in the spirit of the system microphone dot: present
 * enough to notice, quiet enough to ignore, and tappable for the detail and
 * the two things anyone wants in a hurry — hold the link, or drop the device.
 * Never a banner and never alarming: an encrypted link that is working is not
 * a warning. `fault` is the one exception: a link that is broken is.
 */
export type LinkTone = "live" | "waiting" | "off" | "fault";

export type LinkAction = {
  label: string;
  onClick: () => void;
  /** Dropping a device is not undone by tapping again. */
  destructive?: boolean;
};

const TONE: Record<LinkTone, string> = {
  live: "bg-emerald-500",
  waiting: "bg-amber-500",
  off: "bg-muted-foreground/50",
  fault: "bg-destructive",
};

export function LinkDot({
  tone,
  label,
  detail,
  actions = [],
  touch = false,
  strip = false,
  dotOnly = false,
}: {
  tone: LinkTone;
  /** What the dot means, read out and shown beside it. */
  label: string;
  detail: string[];
  actions?: LinkAction[];
  /** A finger, not a pointer, taps it: the dot and its actions take 44 pt. */
  touch?: boolean;
  /** THROWAWAY (dev options build): drawn in a thin strip, smaller words. */
  strip?: boolean;
  /** THROWAWAY (dev options build): the dot alone; its word shows on a tap. */
  dotOnly?: boolean;
}): React.ReactElement {
  const [open, setOpen] = React.useState(false);
  const [place, setPlace] = React.useState<"below" | "above">("below");
  const trigger = React.useRef<HTMLButtonElement>(null);

  /**
   * The side with more room wins, measured at the tap: the desktop dot lives in
   * the status bar, one line off the bottom of the window, where a panel opening
   * downward lands outside it and takes Pause and Revoke with it.
   */
  function toggle(): void {
    const at = trigger.current?.getBoundingClientRect();
    if (at) {
      setPlace(window.innerHeight - at.bottom < at.top ? "above" : "below");
    }
    setOpen((was) => !was);
  }

  const wrap = React.useRef<HTMLSpanElement>(null);
  const panel = React.useRef<HTMLSpanElement>(null);

  /** Keyboard and action closes hand focus back to the dot that opened it. */
  const close = React.useCallback((returnFocus: boolean) => {
    setOpen(false);
    if (returnFocus) trigger.current?.focus();
  }, []);

  // Focus lands on the panel so its detail is read first and Tab reaches the
  // actions. An outside click closes without pulling focus back: the click
  // already put it where the user wanted.
  React.useEffect(() => {
    if (!open) return;
    panel.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") close(true);
    };
    const onDown = (event: PointerEvent) => {
      if (!wrap.current?.contains(event.target as Node)) close(false);
    };
    document.addEventListener("keydown", onKey);
    document.addEventListener("pointerdown", onDown);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("pointerdown", onDown);
    };
  }, [open, close]);

  return (
    <span ref={wrap} className="relative inline-flex items-center">
      <button
        ref={trigger}
        type="button"
        aria-label={label}
        aria-expanded={open}
        title={label}
        onClick={toggle}
        className={`inline-flex max-w-full items-center gap-1.5 rounded-sm px-1.5 text-muted-foreground hover:bg-muted/60 ${
          strip || dotOnly
            ? `min-h-9 text-xs ${dotOnly ? "min-w-11 justify-center" : ""}`
            : touch
              ? "min-h-(--touch-target) text-[0.8125rem]"
              : "py-0.5 text-[0.625rem]"
        }`}
      >
        <span
          data-testid="link-dot"
          data-tone={tone}
          aria-hidden="true"
          className={`${dotOnly ? "size-2" : "size-1.5"} shrink-0 rounded-full ${TONE[tone]}`}
        />
        <span className={dotOnly ? "sr-only" : "truncate"}>{label}</span>
      </button>
      {open ? (
        <span
          ref={panel}
          role="dialog"
          tabIndex={-1}
          aria-label={`${label} detail`}
          data-place={place}
          // A phone reads the panel at body size, held further off than a
          // desktop's status bar; a sentence it is owed is not fine print.
          className={`absolute ${strip || dotOnly ? "left-0" : "right-0"} z-50 flex w-56 flex-col gap-1 rounded-md border bg-popover p-2 shadow-md ${
            touch ? "text-[0.8125rem]" : "text-[0.6875rem]"
          } ${place === "above" ? "bottom-full mb-1" : "top-full mt-1"}`}
        >
          {/* Wraps rather than truncates: a line here is a sentence the user is
              owed in full, and an ellipsis would hide its end. */}
          {dotOnly ? (
            <span className="font-medium text-foreground">{label}</span>
          ) : null}
          {detail.map((line) => (
            <span key={line} className="break-words text-muted-foreground">
              {line}
            </span>
          ))}
          {actions.length > 0 ? (
            <span className="mt-1 flex flex-wrap gap-1">
              {actions.map((action) => (
                <button
                  key={action.label}
                  type="button"
                  onClick={() => {
                    close(true);
                    action.onClick();
                  }}
                  className={`rounded-sm border px-2 hover:bg-muted ${
                    touch
                      ? "min-h-(--touch-target) min-w-(--touch-target)"
                      : "py-0.5"
                  } ${action.destructive ? "text-destructive" : ""}`}
                >
                  {action.label}
                </button>
              ))}
            </span>
          ) : null}
        </span>
      ) : null}
    </span>
  );
}
