import type { KanbanColumn, KanbanFreeCard, KanbanTag } from "@/lib/hylla";
import { boardColourToken } from "@/modules/theme/boardColours";
import { ArrowDown01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import type { CSSProperties, ReactElement, ReactNode } from "react";
import { useSyncExternalStore } from "react";
import { columnLabel } from "./board";

/**
 * Whether the theme lacks each board colour, as last read. The theme sets
 * its colours on the page's root, so one watch on that root serves every
 * card, and each colour is read once per change of the theme, not once per
 * card: a large board read them per card and was slow on the phone (card
 * phone-board-redraws-everything-slow-2026-11-12).
 */
const absentColours = new Map<string, boolean>();
const themeListeners = new Set<() => void>();
let themeWatch: MutationObserver | null = null;

function onThemeChange(listener: () => void): () => void {
  themeListeners.add(listener);
  if (themeWatch === null) {
    absentColours.clear();
    themeWatch = new MutationObserver(() => {
      absentColours.clear();
      for (const heard of themeListeners) heard();
    });
    themeWatch.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["style", "class"],
    });
  }
  return () => {
    themeListeners.delete(listener);
    if (themeListeners.size === 0) {
      themeWatch?.disconnect();
      themeWatch = null;
    }
  };
}

function colourAbsent(name: string | null | undefined): boolean {
  if (!name) return true;
  let absent = absentColours.get(name);
  if (absent === undefined) {
    absent =
      getComputedStyle(document.documentElement)
        .getPropertyValue(boardColourToken(name))
        .trim() === "";
    absentColours.set(name, absent);
  }
  return absent;
}

/** Whether the theme has no colour `name`, kept in step with the theme. */
function useColourAbsent(name: string | null | undefined): boolean {
  return useSyncExternalStore(onThemeChange, () => colourAbsent(name));
}

export function colourStyle(colour: string | null | undefined): CSSProperties {
  return colour
    ? {
        borderLeftColor: `var(${boardColourToken(colour)}, var(--muted-foreground))`,
      }
    : { borderLeftColor: "var(--muted-foreground)" };
}

/**
 * The bubble on a card's upper-right corner while it asks something, or holds
 * a comment someone else wrote, that this reader has not opened yet
 * (`seen.ts`). Drawn only: the card's own name says "new", so it is read out
 * once. While it shows, the card's words are bold at their usual size: bold
 * marks attention, never structure, and is never larger.
 */
export function UnseenBubble(): ReactElement {
  return (
    <span
      aria-hidden
      data-unseen=""
      className="pointer-events-none absolute -top-1 -right-1 size-2.5 rounded-full bg-primary ring-2 ring-background"
    />
  );
}

/** The state's colour, from the theme's token for the column, muted without one. */
export function stateColour(colour: string | null | undefined): string {
  return colour
    ? `var(${boardColourToken(colour)}, var(--muted-foreground))`
    : "var(--muted-foreground)";
}

/**
 * A card's state as one small chip: its colour dot and its words. With
 * `onMove` the chip is the column picker: a native select laid over the
 * whole chip, so the target stays touch-sized while the drawn chip stays one
 * text line tall. The words before the select size it, so the whole state
 * fits; where the row is narrower still, they are cut, never wrapped.
 *
 * With `onPress` instead the chip is a button that hands its press to a
 * picker kept elsewhere, as a list of sub-cards does: a list with a select
 * per row is slow to draw. While `busy` it stays focusable, so focus is not
 * lost while the card moves, and a press does nothing.
 */
export function StateChip({
  card,
  columns,
  busy = false,
  onMove,
  onPress,
}: {
  card: Pick<KanbanFreeCard, "column" | "title">;
  columns: readonly KanbanColumn[];
  busy?: boolean;
  onMove?: (column: string) => void | Promise<void>;
  onPress?: (chip: HTMLButtonElement) => void;
}): ReactElement {
  const colour = columns.find((c) => c.name === card.column)?.colour;
  const words = columnLabel(columns, card.column);
  const dot = (
    <span
      aria-hidden
      className="size-2 shrink-0 rounded-full"
      style={{ backgroundColor: stateColour(colour) }}
    />
  );
  const arrow = (
    <HugeiconsIcon
      icon={ArrowDown01Icon}
      aria-hidden="true"
      className="size-3 shrink-0 text-muted-foreground"
    />
  );
  if (onPress)
    return (
      <button
        type="button"
        data-state-chip=""
        aria-label={`State of ${card.title}: ${words}. Change`}
        aria-haspopup="dialog"
        aria-disabled={busy ? "true" : undefined}
        title={words}
        className="group inline-flex min-h-(--touch-target) max-w-full min-w-0 shrink items-center rounded-md focus-visible:outline-2 focus-visible:outline-ring aria-disabled:cursor-default"
        onClick={(e) => {
          if (!busy) onPress(e.currentTarget);
        }}
      >
        <span className="inline-flex min-h-6 min-w-0 items-center gap-1 rounded-md border bg-card px-2 text-small group-hover:bg-accent group-aria-disabled:opacity-60">
          {dot}
          <span data-card-state="" className="min-w-0 truncate">
            {words}
          </span>
          {arrow}
        </span>
      </button>
    );
  if (!onMove)
    return (
      <span className="inline-flex min-h-6 max-w-full min-w-0 shrink items-center gap-1 rounded-md border bg-card px-2 text-small">
        {dot}
        <span data-card-state="" className="min-w-0 truncate" title={words}>
          {words}
        </span>
      </span>
    );
  return (
    <span
      data-state-chip=""
      className="group relative inline-flex min-h-(--touch-target) max-w-full min-w-0 shrink items-center has-[select:disabled]:[&>span]:opacity-60 has-[select:focus-visible]:[&>span]:outline-2 has-[select:focus-visible]:[&>span]:outline-ring"
    >
      <span
        title={words}
        className="pointer-events-none inline-flex min-h-6 min-w-0 items-center gap-1 rounded-md border bg-card px-2 text-small group-hover:bg-accent"
      >
        {dot}
        <span aria-hidden className="min-w-0 truncate">
          {words}
        </span>
        {arrow}
      </span>
      <select
        aria-label={`State of ${card.title}`}
        value={card.column}
        disabled={busy}
        className="absolute inset-0 w-full min-w-0 cursor-pointer appearance-none opacity-0 disabled:cursor-default"
        onChange={(e) => void onMove(e.target.value)}
      >
        {columns.map((c) => (
          <option key={c.name} value={c.name}>
            {columnLabel(columns, c.name)}
          </option>
        ))}
      </select>
    </span>
  );
}

/** A card's kind, edged in the kind's colour and named in words. */
export function KindBadge({
  kind,
  className,
}: {
  kind: KanbanTag;
  className?: string;
}): ReactElement {
  return (
    <span
      data-card-kind-colour={kind.colour ?? undefined}
      style={colourStyle(kind.colour)}
      className={`max-w-full rounded-md border border-l-4 px-1 text-small text-foreground wrap-anywhere ${className ?? ""}`}
      title={kind.label ?? kind.name}
    >
      {kind.label ?? kind.name}
    </span>
  );
}

/**
 * What a card says when the theme lacks its state's colour, or its kind's:
 * the colour then falls back to muted, and the words keep it readable.
 */
export function ColourWarnings({
  colour,
  kind,
}: {
  colour: string | null | undefined;
  kind: KanbanTag | undefined;
}): ReactElement | null {
  const missing = useColourAbsent(colour);
  const kindColourAbsent = useColourAbsent(kind?.colour);
  const kindMissing = kind !== undefined && kindColourAbsent;
  if (!missing && !kindMissing) return null;
  return (
    <>
      {missing && (
        <span
          data-board-colour-warning=""
          className="text-small text-muted-foreground"
        >
          {colour
            ? `Theme has no board colour “${colour}”.`
            : "No state colour declared."}
        </span>
      )}
      {kindMissing && (
        <span
          data-board-kind-colour-warning=""
          className="text-small text-muted-foreground"
        >
          {kind?.colour
            ? `Theme has no board colour “${kind.colour}” for this kind.`
            : "No kind colour declared."}
        </span>
      )}
    </>
  );
}

/**
 * A sub-card row's identity: title, kind and state, readable without colour.
 * With `onChangeState` the state chip is a button that opens the list's one
 * column picker for this card; the row draws no select of its own, since a
 * select per row made a large parent slow to open.
 */
export function CardHeader({
  card,
  columns,
  kinds = [],
  title,
  children,
  compact = false,
  attention,
  onChangeState,
  busy = false,
}: {
  compact?: boolean;
  attention?: ReactNode;
  card: KanbanFreeCard;
  columns: readonly KanbanColumn[];
  kinds?: readonly KanbanTag[];
  title: ReactNode;
  children?: ReactNode;
  onChangeState?: (chip: HTMLButtonElement) => void;
  /** The card is moving: the chip takes no press until it ends. */
  busy?: boolean;
}) {
  const kind = kinds.find((k) => k.name === card.kind);
  const kindBadge = kind && (
    <KindBadge kind={kind} className={compact ? "shrink-0" : "w-fit"} />
  );
  return (
    <div data-card-header="" className="flex min-w-0 flex-col gap-1">
      <div className="flex min-w-0 flex-wrap items-center gap-1">
        {/* Room for a readable title beside a row's expand button, never
          more than the row has; the title is cut before the state chip
          leaves the title's line. */}
        <div className="min-w-[min(10rem,100%)] max-w-full flex-1">{title}</div>
        {compact && kindBadge}
        {compact && attention}
        <StateChip
          card={card}
          columns={columns}
          busy={busy}
          onPress={onChangeState}
        />
      </div>
      {!compact && kindBadge}
      {!compact && attention}
      {children}
      <ColourWarnings
        colour={columns.find((c) => c.name === card.column)?.colour}
        kind={kind}
      />
    </div>
  );
}
