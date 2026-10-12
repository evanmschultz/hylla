/**
 * The Archived lane: cards taken off the board, kept with their threads. It is
 * read only while it is shown, a page at a time, so a board with a long
 * history costs nothing until the person looks. Each card can be put back.
 */

import { Alert, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import type { HyllaClient, KanbanFreeCard } from "@/lib/hylla";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { type ReactElement, useCallback, useEffect, useState } from "react";

function message(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/**
 * @param count how many cards the lane holds, from the board read
 * @param shown whether the person shows the lane; it ships hidden
 * @param onChanged the board changed here (shown, hidden, a card put back)
 */
export function ArchivedLane({
  client,
  count,
  shown,
  onChanged,
}: {
  client: HyllaClient;
  count: number;
  shown: boolean;
  onChanged: () => void;
}): ReactElement | null {
  const [cards, setCards] = useState<KanbanFreeCard[]>([]);
  const [next, setNext] = useState<string | null>(null);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [said, setSaid] = useState<string | null>(null);
  const size = isPhoneBuild() ? "touch" : "sm";

  const load = useCallback(
    async (cursor: string | null) => {
      setLoading(true);
      setError(null);
      try {
        const page = await client.kanbanArchived(cursor);
        setCards((was) =>
          cursor === null ? page.cards : [...was, ...page.cards],
        );
        setNext(page.next);
        setTotal(page.total);
      } catch (err) {
        setError(message(err));
      } finally {
        setLoading(false);
      }
    },
    [client],
  );

  // Read from the top whenever the lane opens or what it holds changes.
  useEffect(() => {
    if (shown && count > 0) void load(null);
    if (!shown) setCards([]);
  }, [shown, count, load]);

  const showLane = async (show: boolean): Promise<void> => {
    setError(null);
    try {
      await client.boardArchivedLaneSet(show);
      onChanged();
    } catch (err) {
      setError(message(err));
    }
  };

  const restore = async (card: KanbanFreeCard): Promise<void> => {
    setError(null);
    try {
      await client.kanbanCardRestore(card.id, card.version);
      setSaid(`Put “${card.title}” back on the board.`);
      onChanged();
    } catch (err) {
      setError(message(err));
    }
  };

  if (count === 0 && said === null) return null;
  return (
    <section
      aria-label="Archived cards"
      data-testid="kanban-archived"
      className="flex flex-col gap-2 border-t pt-3"
    >
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="text-section">Archived ({count})</h2>
        <Button
          variant="ghost"
          size={size}
          data-testid="kanban-archived-toggle"
          aria-expanded={shown}
          onClick={() => void showLane(!shown)}
        >
          {shown ? "Hide archived cards" : "Show archived cards"}
        </Button>
      </div>
      <p role="status" className={said === null ? "sr-only" : "text-body"}>
        {said}
      </p>
      {error !== null && (
        <Alert variant="destructive" data-tone="error" role="alert">
          <AlertTitle>{error}</AlertTitle>
        </Alert>
      )}
      {shown && (
        <>
          <ul
            className="flex flex-col gap-2"
            data-testid="kanban-archived-list"
          >
            {cards.map((card) => (
              <li
                key={card.id}
                className="flex flex-wrap items-center gap-2 rounded-md border px-3 py-2"
              >
                <span className="min-w-0 flex-1 wrap-anywhere">
                  {card.title}
                </span>
                <Button
                  variant="outline"
                  size={size}
                  aria-label={`Put back ${card.title}`}
                  onClick={() => void restore(card)}
                >
                  Put back
                </Button>
              </li>
            ))}
          </ul>
          {loading && (
            <p role="status" className="text-muted-foreground">
              Loading archived cards…
            </p>
          )}
          {!loading && next !== null && (
            <Button
              variant="outline"
              size={size}
              data-testid="kanban-archived-more"
              onClick={() => void load(next)}
            >
              Show more ({total - cards.length} left)
            </Button>
          )}
        </>
      )}
    </section>
  );
}
