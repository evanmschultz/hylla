/**
 * The column strip for ONE run plus every board card, rendered from the
 * work-graph board DTO. Columns
 * are the declaration's, in declared order, under their declared labels — this
 * component knows none of them. A card whose column is undeclared is refused in
 * a visible `[role="alert"]` naming that column by its id, which is what has to
 * be declared (HYLLA.md §9), never dropped and never given an improvised column.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import type { KanbanBoard, KanbanCard, KanbanFreeCard } from "@/lib/hylla";
import { cn } from "@/lib/utils";
import { type ReactElement, useId } from "react";
import { LinkMark } from "./Attachments";
import { attachmentCount, layoutBoard } from "./board";
import {
  DEFAULT_SORT,
  MATCH_MARK,
  type MatchMark,
  NO_FILTER,
  viewBoard,
} from "./boardView";
import { unseenOn } from "./seen";

/** Opens a card's detail; the button is handed back so focus can return to it. */
export type OpenCard = (cardId: string, opener: HTMLButtonElement) => void;

/** What a card's name adds while it wears the bubble. */
const NEW_WORDS = ", new";

/**
 * The bubble on a card's upper-right corner while it asks something, or holds
 * a comment someone else wrote, that this reader has not opened yet
 * (`seen.ts`). Drawn only: the card's own name says
 * "new", so it is read out once. While it shows, the card's words are bold at
 * their usual size: bold marks attention, never structure, and is never
 * larger (DL-598 items 3 and 4).
 */
function UnseenBubble(): ReactElement {
  return (
    <span
      aria-hidden
      data-unseen=""
      className="pointer-events-none absolute -top-1 -right-1 size-2.5 rounded-full bg-primary ring-2 ring-background"
    />
  );
}

/**
 * Who made a card, on its face. Heard after the card's name, as its
 * description: the name stays what a voice command says to open it. Never
 * bold, even on a card that is: who made it is not what is new.
 */
function CardAuthor({
  id,
  author,
}: {
  id: string;
  author: string;
}): ReactElement {
  return (
    <span
      id={id}
      data-card-author=""
      className="max-w-full truncate font-normal text-small text-muted-foreground"
    >
      by {author}
    </span>
  );
}

/** What a card's name adds while the search found it outside its own text. */
function markWords(mark: MatchMark | undefined): string {
  return mark === undefined ? "" : `, found ${MATCH_MARK[mark].toLowerCase()}`;
}

/**
 * Where the search found a card whose own text does not show why: in a
 * comment, a question, an answer, or by meaning (DL-560). Drawn only; the
 * card's name says it.
 */
function FoundMark({ mark }: { mark: MatchMark }): ReactElement {
  return (
    <Badge variant="secondary" aria-hidden data-match-mark={mark}>
      {MATCH_MARK[mark]}
    </Badge>
  );
}

/** One card: `data-step-key` is the step instance; annotation counts show only
 * when non-zero so an unannotated card stays a single line. A button, so the
 * detail opens from the keyboard as from the pointer. */
function StepCard({
  card,
  unseen,
  mark,
  onOpenCard,
}: {
  card: KanbanCard;
  unseen: boolean;
  mark?: MatchMark;
  onOpenCard?: OpenCard;
}): ReactElement {
  const comments = card.comments.length;
  const openQuestions = card.questions.filter(
    (q) => q.answers.length === 0,
  ).length;
  const authorId = useId();
  return (
    <button
      type="button"
      data-step-key={card.step_key}
      data-card-id={card.id}
      aria-label={`Open card ${card.step_key}${markWords(mark)}${unseen ? NEW_WORDS : ""}`}
      aria-describedby={authorId}
      onClick={(e) => onOpenCard?.(card.id, e.currentTarget)}
      data-attention={unseen ? "" : undefined}
      className={cn(
        "relative flex w-full items-center justify-between gap-2 rounded-md border bg-background px-2 py-1.5 text-left text-body text-foreground hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring",
        unseen && "font-bold",
      )}
      title={card.step_key}
    >
      {unseen && <UnseenBubble />}
      <span className="flex min-w-0 flex-col">
        <span className="truncate">{card.step_key}</span>
        <CardAuthor id={authorId} author={card.author} />
      </span>
      <span className="flex shrink-0 gap-1">
        {mark !== undefined && <FoundMark mark={mark} />}
        {comments > 0 && (
          <Badge variant="outline" aria-label={`${comments} comments`}>
            {comments}c
          </Badge>
        )}
        {openQuestions > 0 && (
          <Badge
            variant="secondary"
            aria-label={`${openQuestions} open questions`}
          >
            {openQuestions}?
          </Badge>
        )}
      </span>
    </button>
  );
}

/** A card tied to no run: its title leads, and open questions read as words,
 * since a board card exists to ask the developer something. */
function BoardCard({
  card,
  unseen,
  mark,
  onOpenCard,
}: {
  card: KanbanFreeCard;
  unseen: boolean;
  mark?: MatchMark;
  onOpenCard?: OpenCard;
}): ReactElement {
  const open = card.questions.filter((q) => q.answers.length === 0).length;
  const files = attachmentCount(card);
  const filesText = `${files} linked file${files === 1 ? "" : "s"}`;
  const authorId = useId();
  return (
    <button
      type="button"
      data-board-card-id={card.id}
      aria-label={`Open ${card.title}${markWords(mark)}${open > 0 ? `, ${open} open question${open === 1 ? "" : "s"}` : ""}${files > 0 ? `, ${filesText}` : ""}${unseen ? NEW_WORDS : ""}`}
      aria-describedby={authorId}
      onClick={(e) => onOpenCard?.(card.id, e.currentTarget)}
      data-attention={unseen ? "" : undefined}
      className={cn(
        "relative flex w-full flex-col items-start gap-1 rounded-md border border-primary/40 bg-background px-2 py-1.5 text-left text-body text-foreground hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring",
        unseen && "font-bold",
      )}
    >
      {unseen && <UnseenBubble />}
      {/* Capped to the card and breakable anywhere: an unbroken title would
          otherwise size the line past the card's border. */}
      <span className="max-w-full wrap-anywhere">{card.title}</span>
      <CardAuthor id={authorId} author={card.author} />
      {(mark !== undefined || open > 0 || files > 0) && (
        <span className="flex flex-wrap gap-1">
          {mark !== undefined && <FoundMark mark={mark} />}
          {open > 0 && (
            <Badge variant="secondary" aria-hidden>
              {open} open
            </Badge>
          )}
          {files > 0 && (
            <Badge
              variant="outline"
              aria-hidden
              data-testid="kanban-card-files"
            >
              <LinkMark size={12} />
              {filesText}
            </Badge>
          )}
        </span>
      )}
    </button>
  );
}

export function KanbanBoardView({
  board,
  shown,
  marks,
  onlyColumn = null,
  runId,
  seen,
  onOpenCard,
}: {
  /** The questions this reader has seen; a card asking others wears a bubble.
   * Absent, no card does. */
  seen?: ReadonlySet<string>;
  /** The whole board: every refusal is read from it, whatever is filtered. */
  board: KanbanBoard;
  /** The cards to show, in order ({@link viewBoard}); newest first by default. */
  shown?: KanbanBoard;
  /** Where the search found each card it added, by id ({@link viewBoard}). */
  marks?: ReadonlyMap<string, MatchMark>;
  /** Show this one declared column; `null` shows them all. */
  onlyColumn?: string | null;
  /** The run whose steps show; `null` shows board cards only. */
  runId: string | null;
  onOpenCard?: OpenCard;
}): ReactElement {
  const layout = layoutBoard(board, runId);
  const columns = layoutBoard(
    shown ?? viewBoard(board, runId, DEFAULT_SORT, NO_FILTER).board,
    runId,
  ).columns.filter((c) => onlyColumn === null || c.name === onlyColumn);
  return (
    <>
      {layout.undeclared.map(({ column, cards, boardCards }) => (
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
              {cards.length + boardCards.length} card
              {cards.length + boardCards.length === 1 ? "" : "s"} sit in a
              column the board declaration does not list. Declare it, or correct
              the cards.
            </p>
            <ul className="mt-1 flex flex-wrap gap-1">
              {cards.map((card) => (
                <li key={card.id} className="font-mono">
                  {card.step_key}
                </li>
              ))}
              {boardCards.map((card) => (
                <li key={card.id}>{card.title}</li>
              ))}
            </ul>
          </AlertDescription>
        </Alert>
      ))}
      {/* Horizontal scroll-snap column strip: the strip owns the overflow so
          the page body never grows a horizontal scrollbar at any column count. */}
      <div
        data-column-strip=""
        className="flex min-h-0 flex-1 snap-x snap-mandatory gap-3 overflow-x-auto pb-2"
      >
        {columns.map(({ name, label, cards, boardCards }) => (
          <section
            key={name}
            // The id is what cards and specs join on; the label is what a
            // person reads.
            data-column={name}
            aria-label={label}
            className="flex w-[78%] shrink-0 snap-start flex-col gap-2 rounded-lg border bg-card/40 p-2 @min-[28rem]:w-[44%] @min-[40rem]:w-56"
          >
            <div className="flex items-center justify-between px-1">
              <span data-column-label="" className="text-section">
                {label}
              </span>
              {/* A count: round, one digit a circle (DL-551). */}
              <Badge
                variant="outline"
                data-testid={`kanban-count-${name}`}
                className="h-5 min-w-5 rounded-full px-1.5"
              >
                {cards.length + boardCards.length}
              </Badge>
            </div>
            {/* The padding holds a bubble that sits out over a card's
                corner, which the scroller would otherwise cut off. */}
            <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-1">
              {boardCards.map((card) => (
                <BoardCard
                  key={card.id}
                  card={card}
                  unseen={seen !== undefined && unseenOn(card, seen)}
                  mark={marks?.get(card.id)}
                  onOpenCard={onOpenCard}
                />
              ))}
              {cards.map((card) => (
                <StepCard
                  key={card.id}
                  card={card}
                  unseen={seen !== undefined && unseenOn(card, seen)}
                  mark={marks?.get(card.id)}
                  onOpenCard={onOpenCard}
                />
              ))}
            </div>
          </section>
        ))}
      </div>
    </>
  );
}
