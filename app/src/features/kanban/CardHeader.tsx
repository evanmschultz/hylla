import type { KanbanColumn, KanbanFreeCard, KanbanTag } from "@/lib/hylla";
import { boardColourToken } from "@/modules/theme/boardColours";
import type { CSSProperties, ReactElement, ReactNode } from "react";
import { useEffect, useState } from "react";
import { columnLabel } from "./board";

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

/** Shared card identity keeps state and kind readable without colour. */
export function CardHeader({
  card,
  columns,
  kinds = [],
  title,
  children,
  onMove,
  compact = false,
  attention,
}: {
  compact?: boolean;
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
  const column = columns.find((c) => c.name === card.column);
  const kind = kinds.find((k) => k.name === card.kind);
  const colour = column?.colour;
  const [missing, setMissing] = useState(false);
  const [kindMissing, setKindMissing] = useState(false);
  useEffect(() => {
    const check = () => {
      const styles = getComputedStyle(document.documentElement);
      const absent = (name: string | null | undefined) =>
        !name || styles.getPropertyValue(boardColourToken(name)).trim() === "";
      setMissing(absent(colour));
      setKindMissing(kind !== undefined && absent(kind.colour));
    };
    check();
    const observer = new MutationObserver(check);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["style", "class"],
    });
    return () => observer.disconnect();
  }, [colour, kind]);
  const kindBadge = kind && (
    <span
      data-card-kind-colour={kind.colour ?? undefined}
      style={colourStyle(kind.colour)}
      className={
        compact
          ? "max-w-full shrink-0 rounded-sm border border-l-4 px-1 text-small text-foreground wrap-anywhere"
          : "w-fit max-w-full rounded-sm border border-l-4 px-1 text-small text-foreground wrap-anywhere"
      }
      title={kind.label ?? kind.name}
    >
      {kind.label ?? kind.name}
    </span>
  );
  return (
    <div data-card-header="" className="flex min-w-0 flex-col gap-1">
      <div className="flex min-w-0 flex-wrap items-center gap-1">
        {/* Room for a readable title beside a row's expand button, never
          more than the row has; the title is cut before the state chip
          leaves the title's line. */}
        {title !== undefined && (
          <div className="min-w-[min(10rem,100%)] max-w-full flex-1">
            {title}
          </div>
        )}
        {compact && kindBadge}
        {compact && attention}
        <span className="flex max-w-full shrink-0 items-center gap-1 rounded-md border bg-card px-1 text-small">
          <span
            aria-hidden
            className="size-2 shrink-0 rounded-full"
            style={{
              backgroundColor: colour
                ? `var(${boardColourToken(colour)}, var(--muted-foreground))`
                : "var(--muted-foreground)",
            }}
          />
          {onMove ? (
            <span className="relative grid min-h-(--touch-target) min-w-18">
              <span
                aria-hidden
                className="invisible col-start-1 row-start-1 whitespace-nowrap pr-8"
              >
                {columnLabel(columns, card.column)}
              </span>
              <select
                aria-label={`State of ${card.title}`}
                value={card.column}
                disabled={busy}
                className="absolute inset-0 min-h-(--touch-target) w-full min-w-0 bg-transparent text-foreground focus-visible:outline-2 focus-visible:outline-ring"
                onChange={async (e) => {
                  const next = e.target.value;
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
                }}
              >
                {columns.map((c) => (
                  <option key={c.name} value={c.name}>
                    {columnLabel(columns, c.name)}
                  </option>
                ))}
              </select>
            </span>
          ) : (
            <span data-card-state="" className="min-w-0 wrap-anywhere">
              {columnLabel(columns, card.column)}
            </span>
          )}
        </span>
      </div>
      {!compact && kindBadge}
      {!compact && attention}
      {children}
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
