import type { KanbanColumn, KanbanFreeCard, KanbanTag } from "@/lib/hylla";
import { boardColourToken } from "@/modules/theme/boardColours";
import { ArrowDown01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import type { CSSProperties, ReactElement, ReactNode } from "react";
import { useState, useSyncExternalStore } from "react";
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
 */
export function StateChip({
  card,
  columns,
  busy = false,
  onMove,
}: {
  card: Pick<KanbanFreeCard, "column" | "title">;
  columns: readonly KanbanColumn[];
  busy?: boolean;
  onMove?: (column: string) => void | Promise<void>;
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
      className="group relative inline-flex min-h-(--touch-target) max-w-full min-w-0 shrink items-center"
    >
      <span
        title={words}
        className="pointer-events-none inline-flex min-h-6 min-w-0 items-center gap-1 rounded-md border bg-card px-2 text-small group-hover:bg-accent group-has-[select:disabled]:opacity-60 group-has-[select:focus-visible]:outline-2 group-has-[select:focus-visible]:outline-ring"
      >
        {dot}
        <span aria-hidden className="min-w-0 truncate">
          {words}
        </span>
        <HugeiconsIcon
          icon={ArrowDown01Icon}
          aria-hidden="true"
          className="size-3 shrink-0 text-muted-foreground"
        />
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

/** Shared card identity keeps state and kind readable without colour. */
export function CardHeader({
  card,
  columns,
  kinds = [],
  title,
  children,
  onMove,
  compact = false,
  inline = false,
  attention,
}: {
  compact?: boolean;
  /**
   * A board tile's title: it gives the state chip room on its own first line
   * down to 6rem, so a tile gains a line for the chip only where even that
   * does not fit. The chip's words are never cut.
   */
  inline?: boolean;
  attention?: ReactNode;
  card: KanbanFreeCard;
  columns: readonly KanbanColumn[];
  kinds?: readonly KanbanTag[];
  /** Absent where the title is shown elsewhere, as in an opened card's bar. */
  title?: ReactNode;
  children?: ReactNode;
  onMove?: (column: string) => Promise<boolean>;
}) {
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const kind = kinds.find((k) => k.name === card.kind);
  const kindBadge = kind && (
    <KindBadge kind={kind} className={compact ? "shrink-0" : "w-fit"} />
  );
  return (
    <div data-card-header="" className="flex min-w-0 flex-col gap-1">
      <div
        className={
          inline
            ? "flex min-w-0 flex-wrap items-start gap-1"
            : "flex min-w-0 flex-wrap items-center gap-1"
        }
      >
        {/* Room for a readable title beside a row's expand button, never
          more than the row has; the title is cut before the state chip
          leaves the title's line. */}
        {title !== undefined && (
          <div
            className={
              inline
                ? "min-w-[min(6rem,100%)] flex-1"
                : "min-w-[min(10rem,100%)] max-w-full flex-1"
            }
          >
            {title}
          </div>
        )}
        {compact && kindBadge}
        {compact && attention}
        <StateChip
          card={card}
          columns={columns}
          busy={busy}
          onMove={
            onMove &&
            (async (next) => {
              setBusy(true);
              setFailure(null);
              try {
                if (!(await onMove(next)))
                  setFailure("Card not moved. Its state has not changed.");
              } catch (error) {
                setFailure(
                  error instanceof Error ? error.message : String(error),
                );
              } finally {
                setBusy(false);
              }
            })
          }
        />
      </div>
      {!compact && kindBadge}
      {!compact && attention}
      {children}
      <ColourWarnings
        colour={columns.find((c) => c.name === card.column)?.colour}
        kind={kind}
      />
      {failure && (
        <p
          role="alert"
          data-tone="error"
          className="text-small text-destructive"
        >
          {failure}
        </p>
      )}
    </div>
  );
}
