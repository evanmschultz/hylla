import type { IconSvgElement } from "@hugeicons/react";
import { HugeiconsIcon } from "@hugeicons/react";
import type { ReactNode } from "react";

/**
 * A thin bar over a view with no heading of its own: its name on the left,
 * what you can do with it on the right.
 */
export function ViewFrame({
  label,
  actions,
  children,
}: {
  label: string;
  actions: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex h-full min-h-0 flex-col" data-view-frame={label}>
      <div className="flex h-8 shrink-0 items-center gap-2 border-b border-border/60 pr-1 pl-3">
        {/* The view's title: a panel title, the size of every panel's. */}
        <span
          data-panel-title=""
          className="min-w-0 flex-1 shrink-0 text-panel whitespace-nowrap text-muted-foreground"
        >
          {label}
        </span>
        {actions}
      </div>
      {/* The page's `fixed` overlays stay inside the body, under the bar. */}
      <div className="relative min-h-0 flex-1 [transform:translateZ(0)]">
        {children}
      </div>
    </div>
  );
}

/** One look for every view control, so a menu trigger matches its buttons. */
export const FRAME_BUTTON_CLASS =
  "inline-flex h-6 min-w-6 shrink-0 cursor-pointer items-center gap-1 rounded-md px-1.5 text-label text-muted-foreground outline-none hover:bg-foreground/[0.06] hover:text-foreground focus-visible:ring-2 focus-visible:ring-primary/40 disabled:cursor-default disabled:opacity-50";

/** Icon plus a short word; the accessible name says which view it acts on. */
export function FrameButton({
  icon,
  text,
  name,
  onClick,
}: {
  icon: IconSvgElement;
  text: string;
  name: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      aria-label={name}
      title={name}
      onClick={onClick}
      className={FRAME_BUTTON_CLASS}
    >
      <HugeiconsIcon icon={icon} size={13} strokeWidth={1.75} />
      {/* A very narrow view keeps the icon; the tooltip and name still say it.
          A view may hide the word sooner, by its mark, where its own header
          needs the room. */}
      <span data-frame-word="" className="@max-[15rem]:hidden">
        {text}
      </span>
    </button>
  );
}
