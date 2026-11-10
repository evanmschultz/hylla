/**
 * The Archived lane: cards taken off the board, kept with their threads,
 * drawn last in the column strip while the person shows it (from Columns).
 * It is read only while shown, a page at a time, so a board with a long
 * history costs nothing until the person looks. Each card can be restored,
 * through this one path: a second press while one is on its way is ignored,
 * since the desktop would refuse it as someone else's change when it was the
 * person's own.
 */

import { Alert, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { failedOnLink } from "@/lib/boardReader";
import type { HyllaClient, KanbanFreeCard } from "@/lib/hylla";
import { cn } from "@/lib/utils";
import { Undo02Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ReactElement,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { ARCHIVED_EMPTY_TEXT, ARCHIVED_LANE_FILL } from "./archivedLaneTone";
import {
  type ArchivedRead,
  NOTHING_READ,
  type Unread,
  without,
  withPage,
} from "./archivedPages";
import { ColumnCount } from "./KanbanBoardView";
import { refusalReason } from "./KanbanCardDetail";
import { WrittenTime } from "./WrittenTime";

function message(err: unknown): string {
  return refusalReason(err instanceof Error ? err.message : String(err));
}

/**
 * A refusal in the person's words: the card is named by its title, never by
 * the id the desktop stores it under.
 */
function sayRefusal(err: unknown, card: KanbanFreeCard): string {
  const title = `“${card.title}”`;
  return message(err)
    .split(JSON.stringify(card.id))
    .join(title)
    .split(card.id)
    .join(title);
}

/**
 * @param count how many cards the lane holds, from the board read
 * @param off the id of what says why changes are off, while they are
 * @param onRestored a card came back on the board
 * @param onRefused a restore was refused, with why in the person's words
 * @param onChanged the board changed here, so it is read again
 */
export function ArchivedLane({
  client,
  count,
  off = null,
  onRestored,
  onRefused,
  onChanged,
}: {
  client: HyllaClient;
  count: number;
  off?: string | null;
  onRestored: (card: KanbanFreeCard) => void;
  onRefused: (card: KanbanFreeCard, reason: string) => void;
  onChanged: () => void;
}): ReactElement {
  const [read, setRead] = useState<ArchivedRead>(NOTHING_READ);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Restores on their way, by card id: in a ref so two presses in one frame
  // see the first, and in state so the button says it is busy.
  const restoring = useRef(new Set<string>());
  const [pending, setPending] = useState<ReadonlySet<string>>(new Set());
  const { cards } = read;
  const held = read.total ?? count;
  // Nothing read yet, as when the lane opened with the desktop away: "Show
  // more" reads from the top, so the count and the way to it stay in view.
  const next: Unread | "top" | null =
    read.unread.length > 0
      ? read.unread[0]
      : read.total === null && held > 0
        ? "top"
        : null;

  const load = useCallback(
    async (from: Unread | null) => {
      setLoading(true);
      setError(null);
      try {
        const page = await client.kanbanArchived(
          from === null ? null : from.cursor,
        );
        // The pages already read stay, so the place in the lane is kept.
        setRead((was) => withPage(was, from, page));
      } catch (err) {
        // The link's own band says the desktop is away; the lane keeps what
        // it has read and its way to the rest, off until the link is back.
        if (!failedOnLink(err)) setError(message(err));
      } finally {
        setLoading(false);
      }
    },
    [client],
  );

  // The first page when the lane opens; the top again only when the count
  // rises above the one last caught up with, which is cards archived since.
  // A restore lowers the count, and never sends the reader back to page one.
  const known = useRef<number | null>(null);
  useEffect(() => {
    if (count === 0) return;
    if (known.current !== null && count <= known.current) {
      known.current = count;
      return;
    }
    known.current = count;
    void load(null);
  }, [count, load]);

  const restore = async (card: KanbanFreeCard): Promise<void> => {
    if (restoring.current.has(card.id)) return;
    restoring.current.add(card.id);
    setPending(new Set(restoring.current));
    try {
      await client.kanbanCardRestore(card.id, card.version);
      setRead((was) => without(was, card.id));
      onRestored(card);
    } catch (err) {
      onRefused(card, sayRefusal(err, card));
      // The card as it is now: back on the board already, or archived under
      // a newer version the next press restores by.
      try {
        const now = await client.kanbanCard(card.id);
        const fresh = now.free_card;
        setRead((was) =>
          fresh === null || fresh.archived !== true
            ? without(was, card.id)
            : {
                ...was,
                cards: was.cards.map((c) =>
                  c.id === card.id ? { ...c, version: fresh.version } : c,
                ),
              },
        );
      } catch {
        // Left as listed: the refusal already says what happened, and the
        // next press is refused again with the same words if it still holds.
      }
    } finally {
      restoring.current.delete(card.id);
      setPending(new Set(restoring.current));
      onChanged();
    }
  };

  return (
    <section
      data-archived-lane=""
      data-testid="kanban-archived"
      aria-label="Archived"
      className={cn(
        "flex w-[78%] shrink-0 snap-start flex-col gap-2 rounded-lg border border-dashed p-2 @min-[28rem]:w-[44%] @min-[40rem]:w-56",
        ARCHIVED_LANE_FILL,
      )}
    >
      <div className="flex items-center justify-between px-1">
        <span className="text-section">Archived</span>
        <ColumnCount name="archived" count={held} />
      </div>
      <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-1">
        {error !== null && (
          <Alert variant="destructive" data-tone="error" role="alert">
            <AlertTitle>{error}</AlertTitle>
          </Alert>
        )}
        {held === 0 && !loading && (
          <p className={cn("px-1 text-small", ARCHIVED_EMPTY_TEXT)}>
            Nothing archived.
          </p>
        )}
        <ul className="flex flex-col gap-2" data-testid="kanban-archived-list">
          {cards.map((card) => {
            const busy = pending.has(card.id);
            return (
              <li
                key={card.id}
                data-archived-card-id={card.id}
                className="flex flex-col items-start gap-1 rounded-md border border-dashed bg-background px-2 py-1.5 text-body text-muted-foreground"
              >
                <span className="max-w-full wrap-anywhere">{card.title}</span>
                <span className="max-w-full truncate text-small">
                  by {card.author}
                </span>
                <WrittenTime at={card.sent_at} />
                <Button
                  type="button"
                  variant="outline"
                  size="touch"
                  aria-label={`Restore ${card.title}`}
                  disabled={busy || off !== null}
                  aria-disabled={busy || off !== null}
                  aria-busy={busy || undefined}
                  aria-describedby={off ?? undefined}
                  onClick={() => void restore(card)}
                >
                  <HugeiconsIcon icon={Undo02Icon} aria-hidden="true" />
                  {busy ? "Restoring…" : "Restore"}
                </Button>
              </li>
            );
          })}
        </ul>
        {loading && (
          <p
            role="status"
            className={cn("px-1 text-small", ARCHIVED_EMPTY_TEXT)}
          >
            Loading archived cards…
          </p>
        )}
        {!loading && next !== null && (
          <Button
            type="button"
            variant="outline"
            size="touch"
            data-testid="kanban-archived-more"
            disabled={off !== null}
            aria-describedby={off ?? undefined}
            onClick={() => void load(next === "top" ? null : next)}
          >
            Show more ({Math.max(0, held - cards.length)} left)
          </Button>
        )}
      </div>
    </section>
  );
}
