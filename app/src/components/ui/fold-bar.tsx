/**
 * A part of the screen that folds away under a bar naming it (DL-564): the
 * whole bar is the one button. A press on its words, on the room between, or
 * on the arrow opens or closes it; the arrow only shows which way it goes.
 * Every expandable section, on the desktop and the phone, is this one.
 *
 * One button is the size of the whole bar, so a screen reader meets one
 * button with its state and its focus ring is drawn round the bar. The words
 * and the arrow are drawn above it, and a press on them folds as the bar does.
 * Other controls on the bar stay their own: a press on one never folds.
 *
 * A press never takes focus, so text being typed keeps the keyboard.
 */

import { FoldArrow } from "@/components/ui/fold-toggle";
import { cn } from "@/lib/utils";
import { type TapHandlers, useTap } from "@/modules/terminal/lib/useTap";
import {
  type HTMLAttributes,
  type ReactElement,
  type ReactNode,
  type SyntheticEvent,
  useId,
  useState,
} from "react";

/**
 * What on a bar is a control of its own: a press there is that control's,
 * never the fold's. A group's gaps count, so a press between two of its
 * buttons does nothing rather than fold the part away.
 *
 * The bar's words let a press through to its button, so a control among them
 * takes presses again by this class. The list is written once, here, as a
 * whole class: Tailwind finds a class only where it is written out.
 */
const OWN_CONTROL_TAKES_PRESSES =
  "[&_:is(a[href],button,input,select,textarea,[contenteditable]:not([contenteditable=false]),[role=button],[role=link],[role=checkbox],[role=switch],[role=radio],[role=group],[role=radiogroup],[role=toolbar],[role=menuitem],[role=tab]):not([data-fold-press])]:pointer-events-auto";
const OWN_CONTROL = OWN_CONTROL_TAKES_PRESSES.slice(
  "[&_:is(".length,
  -"):not([data-fold-press])]:pointer-events-auto".length,
);

/** True when the event began on a control of the bar's own, not the arrow. */
function onOwnControl(e: SyntheticEvent<HTMLElement>): boolean {
  const target = e.target;
  // React passes up events from what a control on the bar drew elsewhere, a
  // menu its button opened, as from inside the bar. A press there is that
  // menu's, never the fold's.
  if (target instanceof Node && !e.currentTarget.contains(target)) return true;
  if (!(target instanceof Element)) return false;
  const hit = target.closest(OWN_CONTROL);
  return (
    hit !== null &&
    e.currentTarget.contains(hit) &&
    !hit.hasAttribute("data-fold-press")
  );
}

/** The tap handlers, passed nothing that began on a control of the bar's own. */
function barTap(tap: TapHandlers): TapHandlers {
  return {
    onPointerDown: (e) => {
      if (!onOwnControl(e)) tap.onPointerDown(e);
    },
    onPointerMove: tap.onPointerMove,
    onPointerUp: (e) => {
      if (!onOwnControl(e)) tap.onPointerUp(e);
    },
    onPointerCancel: tap.onPointerCancel,
    onTouchEnd: (e) => {
      if (!onOwnControl(e)) tap.onTouchEnd(e);
    },
    onClick: (e) => {
      if (!onOwnControl(e)) tap.onClick(e);
    },
  };
}

/** "Details" names its arrow "Show details"; "LSP" stays "LSP". */
function nameOf(title: string): string {
  const second = title.charAt(1);
  return second !== "" &&
    second === second.toUpperCase() &&
    second !== second.toLowerCase()
    ? title
    : title.charAt(0).toLowerCase() + title.slice(1);
}

type FoldBarProps = Omit<
  HTMLAttributes<HTMLDivElement>,
  "onClick" | "onToggle" | "children"
> & {
  folded: boolean;
  onToggle: () => void;
  /** What folds, as the arrow's name ends: "comment" gives "Hide comment". */
  what: string;
  /** Where the part sits, so the arrow points the way it goes. */
  foldsTo?: "top" | "bottom";
  /** The id of what folds, so the arrow says what it opens. */
  bodyId?: string;
  /**
   * The element whose words are heard after the arrow's own where several
   * bars share their words, so each names what it opens.
   */
  ofId?: string;
  /** Controls of the bar's own, before the arrow; a press on one never folds. */
  controls?: ReactNode;
  /**
   * The arrow leads the controls in place of ending them, for a line whose
   * controls may not fit beside its words: they wrap under the arrow, so it
   * never stands alone on a line of its own.
   */
  arrowLeads?: boolean;
  /** The bar keeps the target; its arrow needs only its drawn width. */
  compactArrow?: boolean;
  pressTestId?: string;
  pressClassName?: string;
  /**
   * The bar reaches into the room left of its column, so its tint and focus
   * ring keep clear of the words while the words stay in line with the text
   * under the bar. False for a bar that is a whole row of a list and keeps
   * its words off its edge with its own padding: a list that scrolls cuts off
   * whatever reaches past it.
   */
  bleed?: boolean;
  /**
   * The bar's words, laid out by the caller as the row's first item. A
   * control among them, as Back leads a card's header, takes its own press;
   * the room around it folds as the rest of the bar does.
   */
  children: ReactNode;
};

export function FoldBar({
  folded,
  onToggle,
  what,
  foldsTo = "top",
  bodyId,
  ofId,
  controls,
  arrowLeads = false,
  compactArrow = false,
  pressTestId,
  pressClassName,
  bleed = true,
  className,
  children,
  ...rest
}: FoldBarProps): ReactElement {
  const verb = folded ? "Show" : "Hide";
  const nameId = useId();
  const tap = barTap(useTap(onToggle));
  const hasControls =
    controls !== undefined && controls !== null && controls !== false;
  const drawnArrow = (
    <span
      className={cn(
        "flex min-h-(--touch-target) shrink-0 items-center justify-center",
        compactArrow ? "w-5" : "w-(--touch-target)",
      )}
    >
      <FoldArrow folded={folded} foldsTo={foldsTo} className="size-5" />
    </span>
  );
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the bar's one button is the size of all of it; its Enter, Space and press end in a click that reaches here, and a press on the words or the arrow drawn above it does too
    <div
      data-fold-bar=""
      data-folded={folded}
      {...rest}
      // Down on the bar moves no focus: text being typed keeps the keyboard.
      onMouseDown={(e) => {
        if (!onOwnControl(e)) e.preventDefault();
      }}
      {...tap}
      className={cn(
        "relative flex min-h-(--touch-target) min-w-0 cursor-pointer flex-wrap items-center gap-x-3 gap-y-0.5 rounded-md select-none",
        "hover:bg-[color-mix(in_oklab,var(--color-muted)_50%,transparent)]",
        // The tint and the focus ring start a little left of the words, so
        // neither touches them, while the words keep their place: what the
        // bar gains on the left it gives back as padding. The right needs
        // none, the arrow having room of its own round it.
        bleed && "-ml-2 pl-2",
        // The words and the arrow are drawn above the button, never under
        // it, so a contrast check sees what they are drawn on, and a press
        // passes through them to it. A control among them keeps its own.
        "[&>:not([data-fold-press])]:pointer-events-none [&>:not([data-fold-press])]:relative",
        OWN_CONTROL_TAKES_PRESSES,
        className,
      )}
    >
      {/* The one button, the size of the whole bar: a press on the room
          between lands on it, and its focus ring is the bar's outline. Empty
          of words, so they are heard once, by its name. */}
      <button
        type="button"
        data-fold-press=""
        data-testid={pressTestId}
        aria-label={ofId === undefined ? `${verb} ${what}` : undefined}
        // Its own words, then the named element's words as shown, so
        // rendered Markdown is heard, never its marks. No separator of our
        // own: WebKit joins the parts of a name with a space, and a hidden
        // ": " between them was heard as "question : …".
        aria-labelledby={ofId === undefined ? undefined : `${nameId} ${ofId}`}
        aria-expanded={!folded}
        aria-controls={bodyId}
        className={cn(
          "absolute inset-0 cursor-pointer rounded-[inherit] outline-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-solid focus-visible:outline-ring data-[focus-ring]:outline-2 data-[focus-ring]:-outline-offset-2 data-[focus-ring]:outline-solid data-[focus-ring]:outline-ring",
          pressClassName,
        )}
      />
      {children}
      {/* After the words, so the bar's own text reads as shown. */}
      {ofId !== undefined && (
        <span id={nameId} hidden>
          {verb} {what}
        </span>
      )}
      {/* No wider than the bar: where a narrow line cannot hold every
          control, they wrap among themselves, each line at the right, and the
          arrow stays last. Where even the widest control leaves the arrow no
          room beside it, the arrow takes the line under them, still at the
          right, rather than be drawn over one. With `arrowLeads` the arrow
          comes first instead and never leaves the controls' side: they
          narrow and wrap among themselves beside it, so the row is as wide as
          the arrow and every control, and goes under the words whole where
          the line cannot hold it. The controls' own row is never narrower
          than its widest control (`min-w-min`), so no control overflows it: a
          row lined up at its right end pushes what overflows it out past its
          left edge, out of the bar and its card. */}
      <div
        className={cn(
          "ml-auto flex max-w-full shrink-0 justify-end gap-y-1",
          // Leading, the arrow sits level with the controls' first line,
          // not between their lines where they wrap.
          arrowLeads ? "flex-nowrap items-start" : "flex-wrap items-center",
        )}
      >
        {arrowLeads && drawnArrow}
        {/* Above the button, so each takes its own press. Their room on the
            right keeps them clear of the ring at the bar's edge: the gap
            before the arrow when it ends them, the bar's edge when it leads
            them or sits under them. */}
        {hasControls && (
          <div
            data-fold-controls=""
            className={cn(
              "pointer-events-auto mr-3 flex min-w-min flex-wrap items-center justify-end gap-x-3 gap-y-1",
              arrowLeads ? "shrink" : "grow basis-0",
            )}
          >
            {controls}
          </div>
        )}
        {!arrowLeads && drawnArrow}
      </div>
    </div>
  );
}

type FoldProps = {
  /** The bar's words, which also name the arrow: "Details" gives "Show details". */
  title: string;
  /** Drawn on the bar in place of the title, where it shows more than words. */
  label?: ReactNode;
  /** The arrow's name where the title alone would not say what opens. */
  what?: string;
  /** Held by the caller; left out, the part keeps its own. */
  folded?: boolean;
  /** Where the part keeps its own, how it starts. */
  defaultFolded?: boolean;
  onFoldedChange?: (folded: boolean) => void;
  ofId?: string;
  controls?: ReactNode;
  foldsTo?: "top" | "bottom";
  testId?: string;
  pressTestId?: string;
  className?: string;
  barClassName?: string;
  labelClassName?: string;
  bodyClassName?: string;
  children: ReactNode;
};

/**
 * A bar and the part it folds. Folded at first unless asked otherwise, so a
 * long text never lands on the reader first (Rule Zero).
 */
export function Fold({
  title,
  label,
  what,
  folded: held,
  defaultFolded = true,
  onFoldedChange,
  ofId,
  controls,
  foldsTo,
  testId,
  pressTestId,
  className,
  barClassName,
  labelClassName,
  bodyClassName,
  children,
}: FoldProps): ReactElement {
  const [own, setOwn] = useState(defaultFolded);
  const folded = held ?? own;
  const bodyId = useId();
  return (
    <div
      data-testid={testId}
      data-fold=""
      className={cn("flex flex-col", className)}
    >
      <FoldBar
        folded={folded}
        onToggle={() => {
          const next = !folded;
          if (held === undefined) setOwn(next);
          onFoldedChange?.(next);
        }}
        what={what ?? nameOf(title)}
        foldsTo={foldsTo}
        bodyId={bodyId}
        ofId={ofId}
        controls={controls}
        pressTestId={pressTestId}
        className={barClassName}
      >
        {/* A block, so a label that is a list sits in it as a list may. */}
        <div
          data-fold-label=""
          className={cn("min-w-0 flex-1", labelClassName)}
        >
          {label ?? title}
        </div>
      </FoldBar>
      <div
        id={bodyId}
        hidden={folded}
        data-fold-body=""
        className={bodyClassName}
      >
        {children}
      </div>
    </div>
  );
}
