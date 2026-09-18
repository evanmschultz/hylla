/**
 * The column strip for ONE run, rendered from the work-graph board DTO. Columns
 * are the declaration's, in declared order, under their declared names — this
 * component knows none of them. A card whose column is undeclared is refused in
 * a visible `[role="alert"]` naming that column (HYLLA.md §9), never dropped and
 * never given an improvised column.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import type { KanbanBoard, KanbanCard } from "@/lib/hylla";
import type { ReactElement } from "react";
import { layoutBoard } from "./board";

/** One card: `data-step-key` is the step instance; annotation counts show only
 * when non-zero so an unannotated card stays a single line. */
function StepCard({ card }: { card: KanbanCard }): ReactElement {
  return (
    <div
      data-step-key={card.step_key}
      data-card-id={card.id}
      className="flex items-center justify-between gap-2 rounded-md border bg-background px-2 py-1.5 text-xs font-medium text-foreground"
      title={card.step_key}
    >
      <span className="truncate">{card.step_key}</span>
      <span className="flex shrink-0 gap-1">
        {card.comments > 0 && (
          <Badge variant="outline" aria-label={`${card.comments} comments`}>
            {card.comments}c
          </Badge>
        )}
        {card.open_questions > 0 && (
          <Badge
            variant="secondary"
            aria-label={`${card.open_questions} open questions`}
          >
            {card.open_questions}?
          </Badge>
        )}
      </span>
    </div>
  );
}

export function KanbanBoardView({
  board,
  runId,
}: {
  board: KanbanBoard;
  runId: string;
}): ReactElement {
  const layout = layoutBoard(board, runId);
  return (
    <>
      {layout.undeclared.map(({ column, cards }) => (
        <Alert
          key={column}
          variant="destructive"
          data-tone="error"
          data-testid="kanban-undeclared-column"
          data-column-undeclared={column}
        >
          <AlertTitle>Undeclared board column "{column}"</AlertTitle>
          <AlertDescription>
            <p>
              {cards.length} card{cards.length === 1 ? "" : "s"} sit in a column
              the board declaration does not list. Declare it, or correct the
              cards.
            </p>
            <ul className="mt-1 flex flex-wrap gap-1">
              {cards.map((card) => (
                <li key={card.id} className="font-mono">
                  {card.step_key}
                </li>
              ))}
            </ul>
          </AlertDescription>
        </Alert>
      ))}
      {/* Horizontal scroll-snap column strip: the strip owns the overflow so
          the page body never grows a horizontal scrollbar at any column count. */}
      <div className="flex min-h-0 flex-1 snap-x snap-mandatory gap-3 overflow-x-auto pb-2">
        {layout.columns.map(({ name, cards }) => (
          <section
            key={name}
            data-column={name}
            aria-label={name}
            className="flex w-[78vw] shrink-0 snap-start flex-col gap-2 rounded-lg border bg-card/40 p-2 md:w-[44%] xl:w-56"
          >
            <div className="flex items-center justify-between px-1">
              <span className="text-sm font-medium">{name}</span>
              <Badge variant="outline" data-testid={`kanban-count-${name}`}>
                {cards.length}
              </Badge>
            </div>
            <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto">
              {cards.map((card) => (
                <StepCard key={card.id} card={card} />
              ))}
            </div>
          </section>
        ))}
      </div>
    </>
  );
}
