import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type { KanbanColumn, KanbanFreeCard } from "@/lib/hylla";
import { Tick02Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { type ReactElement, useId, useState } from "react";
import { columnLabel, parentChoices } from "./board";
import type { DetailCard } from "./KanbanCardDetail";

/**
 * The "Put under" picker's Find box and its list of cards. It holds a row
 * for nearly every board card, so it is drawn only inside the picker's
 * dialog: while the picker is closed, nothing here is worked out. Each time
 * the picker opens, the Find box starts empty.
 */
export function ParentPickerList({
  card,
  columns,
  boardCards,
  onPick,
}: {
  card: KanbanFreeCard;
  columns: readonly KanbanColumn[];
  boardCards: readonly DetailCard[];
  onPick: (to: KanbanFreeCard) => void;
}): ReactElement {
  const [find, setFind] = useState("");
  const findId = useId();
  const choices = parentChoices(card, boardCards);
  const words = find.trim().toLowerCase();
  const found =
    words === ""
      ? choices
      : choices.filter((c) => c.title.toLowerCase().includes(words));
  return (
    <>
      <label htmlFor={findId} className="shrink-0 text-body">
        Find a card
      </label>
      <Input
        id={findId}
        value={find}
        autoComplete="off"
        onChange={(e) => setFind(e.target.value)}
        className="shrink-0"
      />
      {found.length === 0 ? (
        <p role="status" className="text-body text-muted-foreground">
          {choices.length === 0
            ? "No other card can hold it."
            : "No card has those words in its title."}
        </p>
      ) : (
        <ul
          aria-label="Cards"
          className="flex min-h-0 flex-col gap-1 overflow-y-auto"
        >
          {found.map((c) => {
            const here = c.id === card.parent;
            return (
              <li key={c.id}>
                <Button
                  type="button"
                  variant={here ? "secondary" : "ghost"}
                  size="touch"
                  disabled={here}
                  aria-current={here ? "true" : undefined}
                  data-parent-choice={c.id}
                  className="h-auto min-h-(--touch-target) w-full flex-col items-start justify-start gap-0 whitespace-normal py-1 text-left"
                  onClick={() => onPick(c)}
                >
                  <span className="flex max-w-full items-start gap-1">
                    {here && (
                      <HugeiconsIcon
                        icon={Tick02Icon}
                        aria-hidden="true"
                        className="mt-1 shrink-0"
                      />
                    )}
                    <span className="min-w-0 wrap-anywhere">{c.title}</span>
                  </span>
                  <span className="text-small font-normal text-muted-foreground">
                    In {columnLabel(columns, c.column)}
                  </span>
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </>
  );
}
