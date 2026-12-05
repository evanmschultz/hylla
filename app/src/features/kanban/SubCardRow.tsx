import {
  fieldDraftKey,
  installedDeviceDrafts,
  readFieldDraft,
  readFieldDraftsUnder,
} from "@/lib/fieldDraft";
import type { KanbanColumn, KanbanFreeCard, KanbanTag } from "@/lib/hylla";
import { type ReactNode, useMemo, useState, useSyncExternalStore } from "react";
import { CardHeader, colourStyle, UnseenBubble } from "./CardHeader";
import { subCardExpandedKey } from "./subCardExpanded";

const NO_SUBSCRIPTION = () => () => {};

type DraftMark = "none" | "draft" | "unavailable";

/** What the device's store holds unsent for card `cardId`, now. */
function draftMarkOf(cardId: string): DraftMark {
  const answers = readFieldDraftsUnder(fieldDraftKey("board-answer", cardId));
  if (
    readFieldDraft(fieldDraftKey("board-comment", cardId)).trim() !== "" ||
    answers?.some((d) => d.text.trim() !== "")
  ) {
    return "draft";
  }
  return answers === null ? "unavailable" : "none";
}

/**
 * The card's draft mark, kept up to date as a box of it is written or cleared
 * and as the store opens: a row stays mounted while its drafts change.
 */
function useDraftMark(cardId: string): DraftMark {
  const drafts = installedDeviceDrafts();
  const subscribe = useMemo(
    () =>
      drafts === null
        ? NO_SUBSCRIPTION
        : (onChange: () => void) => drafts.subscribeAll(onChange),
    [drafts],
  );
  return useSyncExternalStore(subscribe, () => draftMarkOf(cardId));
}

export function SubCardRow({
  card,
  columns,
  kinds,
  title,
  children,
  onOpen,
  openLabel,
  attention,
  unseen,
  onChangeState,
  moving = false,
  moveFailure = null,
}: {
  attention?: ReactNode;
  openLabel?: string;
  unseen?: boolean;
  card: KanbanFreeCard;
  columns: readonly KanbanColumn[];
  kinds?: readonly KanbanTag[];
  title: ReactNode;
  children?: ReactNode;
  onOpen: (button: HTMLButtonElement) => void;
  /** Opens the list's one column picker for this card, from its state chip. */
  onChangeState?: (chip: HTMLButtonElement) => void;
  moving?: boolean;
  /** Why this card's last move did not happen. */
  moveFailure?: string | null;
}) {
  const key = subCardExpandedKey(card.id);
  const [expanded, setExpanded] = useState(() => {
    try {
      return localStorage.getItem(key) === "true";
    } catch {
      return false;
    }
  });
  const [failure, setFailure] = useState<string | null>(null);
  const mark = useDraftMark(card.id);
  const draft = mark === "draft";
  const open = card.questions.filter((q) => q.answers.length === 0).length;
  const unavailable = mark === "unavailable";
  // One wording for tooltip and screen reader, so neither names a mark that is not there.
  const said = [
    open > 0 && `${open} open question${open === 1 ? "" : "s"}`,
    draft && "Unsent draft",
    unavailable && "Draft status unavailable",
  ]
    .filter(Boolean)
    .join(" · ");
  const shown = [
    open > 0 && `${open} open`,
    draft && "Draft",
    unavailable && "Draft ?",
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <div
      data-sub-card-row={card.id}
      // `relative` keeps its screen-reader-only words inside the column strip,
      // which clips them; placed from the page, they widen the page sideways.
      className="relative min-w-0 rounded-md border border-l-4 bg-background p-1"
      style={colourStyle(columns.find((c) => c.name === card.column)?.colour)}
    >
      <CardHeader
        card={card}
        columns={columns}
        kinds={kinds}
        compact={!expanded}
        onChangeState={onChangeState}
        busy={moving}
        attention={
          said !== "" && (
            <span
              data-sub-card-attention=""
              className={
                expanded
                  ? "text-small"
                  : "shrink-0 whitespace-nowrap text-small"
              }
              title={said}
            >
              {expanded ? (
                said
              ) : (
                <>
                  <span className="sr-only">{said}</span>
                  <span aria-hidden>{shown}</span>
                </>
              )}
            </span>
          )
        }
        title={
          <div className="flex min-w-0 items-center gap-1">
            <button
              type="button"
              aria-label={`${expanded ? "Collapse" : "Expand"} ${card.title}`}
              aria-expanded={expanded}
              className="min-h-(--touch-target) min-w-(--touch-target) rounded-md focus-visible:outline-2 focus-visible:outline-ring"
              onClick={() => {
                const next = !expanded;
                setExpanded(next);
                try {
                  localStorage.setItem(key, String(next));
                } catch {
                  setFailure(
                    "This device cannot remember the card's expanded state.",
                  );
                }
              }}
            >
              {expanded ? "▾" : "▸"}
            </button>
            <button
              type="button"
              data-sub-card-id={card.id}
              data-attention={!expanded && unseen ? "" : undefined}
              title={card.title}
              aria-label={openLabel ?? `Open ${card.title}`}
              className={`min-h-(--touch-target) min-w-0 flex-1 rounded-md text-left focus-visible:outline-2 focus-visible:outline-ring ${expanded ? "wrap-anywhere" : "truncate"}${!expanded && unseen ? " font-bold" : ""}`}
              onClick={(e) => onOpen(e.currentTarget)}
            >
              {title}
            </button>
            {/* The caller's children render only expanded, so the row itself
                carries the cue while collapsed; expanded, the body's own cue
                takes over. */}
            {!expanded && unseen && <UnseenBubble />}
          </div>
        }
      >
        {expanded && (
          <>
            <span className="text-small text-muted-foreground">
              by {card.author}
            </span>
            {children}
          </>
        )}
        {attention}
        {failure && (
          <p role="alert" data-tone="error">
            {failure}
          </p>
        )}
        {moveFailure && (
          <p
            role="alert"
            data-tone="error"
            className="text-small text-destructive"
          >
            {moveFailure}
          </p>
        )}
      </CardHeader>
    </div>
  );
}
