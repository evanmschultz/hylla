import * as React from "react";

/**
 * A small link indicator, in the spirit of the system microphone dot: present
 * enough to notice, quiet enough to ignore, and tappable for the detail and
 * the two things anyone wants in a hurry — hold the link, or drop the device.
 * Never a banner and never alarming: an encrypted link that is working is not
 * a warning.
 */
export type LinkTone = "live" | "waiting" | "off";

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
};

export function LinkDot({
  tone,
  label,
  detail,
  actions = [],
}: {
  tone: LinkTone;
  /** What the dot means, read out and shown beside it. */
  label: string;
  detail: string[];
  actions?: LinkAction[];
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

  return (
    <span className="relative inline-flex items-center">
      <button
        ref={trigger}
        type="button"
        aria-label={label}
        aria-expanded={open}
        title={label}
        onClick={toggle}
        className="inline-flex max-w-full items-center gap-1.5 rounded-full px-1.5 py-0.5 text-[10px] text-muted-foreground hover:bg-muted/60"
      >
        <span
          data-testid="link-dot"
          data-tone={tone}
          aria-hidden="true"
          className={`size-1.5 shrink-0 rounded-full ${TONE[tone]}`}
        />
        <span className="truncate">{label}</span>
      </button>
      {open ? (
        <span
          role="dialog"
          aria-label={`${label} detail`}
          data-place={place}
          className={`absolute right-0 z-50 flex w-56 flex-col gap-1 rounded-md border bg-popover p-2 text-[11px] shadow-md ${
            place === "above" ? "bottom-full mb-1" : "top-full mt-1"
          }`}
        >
          {/* Wraps rather than truncates: a line here is a sentence the user is
              owed in full, and an ellipsis would hide its end. */}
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
                    setOpen(false);
                    action.onClick();
                  }}
                  className={`rounded border px-2 py-0.5 hover:bg-muted ${
                    action.destructive ? "text-destructive" : ""
                  }`}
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
