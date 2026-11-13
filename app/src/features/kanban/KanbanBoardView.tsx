/**
 * The column strip for ONE run plus every board card, rendered from the
 * work-graph board DTO. Columns
 * are the declaration's, in declared order, under their declared labels — this
 * component knows none of them. A card whose column is undeclared is refused in
 * a visible `[role="alert"]` naming that column by its id, which is what has to
 * be declared, never dropped and never given an improvised column.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { FoldArrow } from "@/components/ui/fold-toggle";
import type {
  KanbanBoard,
  KanbanCard,
  KanbanColumn,
  KanbanFreeCard,
  KanbanTag,
} from "@/lib/hylla";
import { cn } from "@/lib/utils";
import { PinIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  Fragment,
  memo,
  type ReactElement,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  type PointerEvent as ReactPointerEvent,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { LinkMark } from "./Attachments";
import {
  attachmentCount,
  columnLabel,
  layoutBoard,
  onBoardFace,
  subCardCounts,
} from "./board";
import {
  DEFAULT_SORT,
  MATCH_MARK,
  type MatchMark,
  NO_FILTER,
  viewBoard,
} from "./boardView";
import { growStep, WINDOW_PAGE } from "./boardWindow";
import {
  ColourWarnings,
  colourStyle,
  KindBadge,
  stateColour,
  UnseenBubble,
} from "./CardHeader";
import { type Box, ghostBox, keyOrder } from "./cardDrag";
import { unseenOn } from "./seen";
import { type Dragging, type MoveCard, useCardMover } from "./useCardMover";
import { WrittenTime } from "./WrittenTime";

/** Opens a card's detail; the button is handed back so focus can return to it. */
export type OpenCard = (cardId: string, opener: HTMLButtonElement) => void;

/** What a card's name adds while it wears the bubble. */
const NEW_WORDS = ", new";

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

/** How a card that can be moved says so to a screen reader. */
const MOVE_HINT = "Alt and the arrow keys move it.";

/** What a board card hands the board for moving it, by pointer or by key. */
interface CardMover {
  /** Also opens the card a press with no drag began on, as it is let go. */
  onPointerDown: (
    card: KanbanFreeCard,
    e: ReactPointerEvent<HTMLButtonElement>,
  ) => void;
  onKey: (card: KanbanFreeCard, e: ReactKeyboardEvent) => void;
  /** True once, for the click that ends a drag: it opens nothing. */
  takeClick: () => boolean;
}

/** What a board card shows of itself on its tile. */
interface CardMarks {
  pinned: boolean;
  /** Where the search found it outside its own text. */
  mark?: MatchMark;
  /**
   * For a sub-card the search shows, the card it sits directly under;
   * `undefined` for a card under no other.
   */
  within?: ParentName;
  /** Its open questions. */
  open: number;
  /** Its files, its thread's included. */
  files: number;
  /** Its declared kind, in the words the board shows; `null` for none. */
  kind: string | null;
  /** One of the board's colours; `null` for none. */
  colour: string | null;
}

/** The card a sub-card sits under, by title; `null` when the read lacks it. */
type ParentName = string | null;

/** The words a sub-card's place is said and shown in. */
function withinWords(within: ParentName): string {
  return `in: ${within ?? "another card"}`;
}

function cardMarks(
  card: KanbanFreeCard,
  mark: MatchMark | undefined,
  kinds: readonly KanbanTag[],
  within: ParentName | undefined,
): CardMarks {
  const kind =
    card.kind === undefined || card.kind === null
      ? null
      : (kinds.find((k) => k.name === card.kind)?.label ?? card.kind);
  return {
    pinned: card.pinned === true,
    mark,
    within,
    open: card.questions.filter((q) => q.answers.length === 0).length,
    files: attachmentCount(card),
    kind,
    colour: card.colour ?? null,
  };
}

const filesWords = (files: number): string =>
  `${files} linked file${files === 1 ? "" : "s"}`;

/** What a card's name adds for its marks after "pinned", which leads. */
function restWords(m: CardMarks): string {
  return `${m.within === undefined ? "" : `, ${withinWords(m.within)}`}${markWords(m.mark)}${m.open > 0 ? `, ${m.open} open question${m.open === 1 ? "" : "s"}` : ""}${m.files > 0 ? `, ${filesWords(m.files)}` : ""}${m.kind === null ? "" : `, kind ${m.kind}`}${m.colour === null ? "" : `, colour ${m.colour}`}`;
}

/**
 * What asks for attention on a card's face: where the search found it, its
 * open questions and its kind. Drawn only: the card's name says them. Facts
 * about the card wait in its {@link CardData}.
 */
function FaceMarks({
  m,
  kind,
}: {
  m: CardMarks;
  kind: KanbanTag | undefined;
}): ReactElement {
  return (
    <span aria-hidden className="flex min-w-0 flex-1 flex-wrap gap-1">
      {m.within !== undefined && (
        // Cut to the tile's width; the whole title is in the card's name.
        <Badge
          variant="outline"
          data-within=""
          title={withinWords(m.within)}
          className="max-w-full shrink justify-start"
        >
          <span className="min-w-0 truncate">{withinWords(m.within)}</span>
        </Badge>
      )}
      {m.mark !== undefined && <FoundMark mark={m.mark} />}
      {m.open > 0 && (
        <Badge variant="secondary" data-open-questions="">
          {m.open} open
        </Badge>
      )}
      {kind !== undefined && <KindBadge kind={kind} />}
    </span>
  );
}

/** One fact in a card's data: its name, then its value. */
function DataRow({
  name,
  children,
}: {
  name: string;
  children: ReactNode;
}): ReactElement {
  return (
    <>
      <dt className="text-muted-foreground">{name}</dt>
      <dd className="min-w-0 wrap-anywhere text-foreground">{children}</dd>
    </>
  );
}

/**
 * The facts about a board card, behind a down arrow at the foot of its tile:
 * its column, who made it, when, how many sub-cards sit directly under it and
 * its files. The sub-cards themselves show only in its opened card. Closed on
 * every draw of the board, never remembered per card. The column is said in
 * words beside its colour, as a reminder of what the board's colours mean; a
 * card moves by drag, by keys, or from its opened card.
 */
function CardData({
  card,
  columns,
  kind,
  files,
  subCards,
  marks,
}: {
  card: KanbanFreeCard;
  columns: readonly KanbanColumn[];
  kind: KanbanTag | undefined;
  files: number;
  /** How many sub-cards sit directly under it. */
  subCards: number;
  /** What sits beside the arrow, on the tile's last line. */
  marks: ReactNode;
}): ReactElement {
  const [open, setOpen] = useState(false);
  const regionId = useId();
  const colour = columns.find((c) => c.name === card.column)?.colour;
  return (
    <>
      {/* A compact row: the marks sit centred beside the arrow, and the arrow
          stays at the bottom right when many marks wrap. */}
      <div className="flex min-h-7 min-w-0 items-center gap-1 pl-2">
        {marks}
        <Button
          type="button"
          variant="ghost"
          size="icon-touch"
          data-card-data-toggle=""
          aria-expanded={open}
          aria-controls={regionId}
          // "Card data", never "details": the search's Details button and the
          // opened card's Details fold keep their names to themselves.
          aria-label={`${open ? "Hide" : "Show"} card data of ${card.title}`}
          title={open ? "Hide card data" : "Show card data"}
          // Drawn in a 28 px box so the row stays low; the pseudo-element
          // keeps the finger's 44 px target around it.
          className="relative ml-auto size-7 self-end after:absolute after:-inset-2 after:content-[''] aria-expanded:bg-transparent"
          onClick={() => setOpen(!open)}
        >
          {/* The data folds up into this row: down while closed, as it opens
              below, and up while open. */}
          <FoldArrow folded={!open} foldsTo="top" className="size-5" />
        </Button>
      </div>
      {open && (
        <div
          id={regionId}
          data-card-data=""
          className="flex flex-col gap-1 border-t px-2 pt-1.5 pb-1 text-small"
        >
          <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1">
            <DataRow name="Column">
              <span
                data-card-data-column=""
                className="inline-flex items-center gap-1.5"
              >
                <span
                  aria-hidden
                  data-card-data-colour=""
                  className="size-2.5 shrink-0 rounded-full"
                  style={{ backgroundColor: stateColour(colour) }}
                />
                {columnLabel(columns, card.column)}
              </span>
            </DataRow>
            <DataRow name="By">
              <span data-card-author="">{card.author}</span>
            </DataRow>
            <DataRow name="Written">
              <WrittenTime at={card.sent_at} />
            </DataRow>
            {subCards > 0 && (
              <DataRow name="Sub-cards">
                <span data-card-data-sub-cards="">{subCards}</span>
              </DataRow>
            )}
            {files > 0 && (
              <DataRow name="Files">
                <span
                  data-testid="kanban-card-files"
                  className="inline-flex items-center gap-1"
                >
                  <LinkMark size={12} />
                  {filesWords(files)}
                </span>
              </DataRow>
            )}
          </dl>
          <ColourWarnings colour={colour} kind={kind} />
        </div>
      )}
    </>
  );
}

/** A card's title, led by the pin while it is pinned. */
function CardTitle({
  title,
  pinned,
}: {
  title: string;
  pinned: boolean;
}): ReactElement {
  return (
    // Capped to the card and breakable anywhere: an unbroken title would
    // otherwise size the line past the card's border.
    <span className="flex max-w-full items-start gap-1">
      {pinned && (
        <HugeiconsIcon
          icon={PinIcon}
          size={14}
          aria-hidden="true"
          data-pinned-mark=""
          className="mt-1 shrink-0 text-primary"
        />
      )}
      <span className="min-w-0 max-w-full wrap-anywhere">{title}</span>
    </span>
  );
}

/** A card tied to no run: its title leads, and open questions read as words,
 * since a board card exists to ask the developer something. */
function BoardCard({
  card,
  unseen,
  mark,
  kinds = NO_KINDS,
  onOpenCard,
  mover,
  dragged = false,
  subCards = 0,
  within,
  columns,
}: {
  columns: readonly KanbanColumn[];
  card: KanbanFreeCard;
  unseen: boolean;
  mark?: MatchMark;
  /** For a sub-card the search shows, the card it sits directly under. */
  within?: ParentName;
  /** The board's declared card kinds, which name a card's kind. */
  kinds?: readonly KanbanTag[];
  onOpenCard?: OpenCard;
  mover?: CardMover;
  /** This card is being dragged now. */
  dragged?: boolean;
  /** How many sub-cards sit directly under it. */
  subCards?: number;
}): ReactElement {
  const marks = cardMarks(card, mark, kinds, within);
  const kind = kinds.find((k) => k.name === card.kind);
  const authorId = useId();
  const hintId = useId();
  const pinned = marks.pinned;
  return (
    // `relative` holds the bubble on the tile's own top right corner.
    <div
      data-board-card-tile=""
      className="relative flex min-w-0 flex-col rounded-md border border-l-4 bg-background p-1"
      style={colourStyle(columns.find((c) => c.name === card.column)?.colour)}
    >
      {unseen && <UnseenBubble />}
      {/* The title takes the tile's whole width. */}
      <button
        type="button"
        data-board-card-id={card.id}
        data-pinned={pinned ? "" : undefined}
        data-card-colour={marks.colour ?? undefined}
        data-dragging={dragged ? "" : undefined}
        aria-label={`Open ${card.title}${pinned ? ", pinned" : ""}${restWords(marks)}${unseen ? NEW_WORDS : ""}`}
        aria-describedby={mover ? `${authorId} ${hintId}` : authorId}
        // A pointer's press on a movable tile is opened by its mover when
        // it is let go, for the card the press began on, and its click
        // reaches nothing; a key's or a screen reader's click, which comes
        // with no press, opens here.
        onClick={(e) => {
          if (mover?.takeClick()) return;
          onOpenCard?.(card.id, e.currentTarget);
        }}
        onPointerDown={mover ? (e) => mover.onPointerDown(card, e) : undefined}
        onKeyDown={mover ? (e) => mover.onKey(card, e) : undefined}
        // A long press on a phone starts a drag, not the system's own menu.
        onContextMenu={mover ? (e) => e.preventDefault() : undefined}
        data-attention={unseen ? "" : undefined}
        className={cn(
          "flex min-h-(--touch-target) w-full min-w-0 flex-col items-start justify-center gap-1 rounded-md bg-background px-2 py-1.5 text-left text-body text-foreground hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring",
          unseen && "font-bold",
          mover && "select-none [-webkit-touch-callout:none]",
          dragged && "opacity-40",
        )}
      >
        <CardTitle title={card.title} pinned={pinned} />
        {/* Heard after the card's name, as its description, while the
            details stay closed: the name stays what a voice command says. */}
        <span id={authorId} className="sr-only">
          by {card.author}
        </span>
        {mover && (
          <span id={hintId} className="sr-only">
            {MOVE_HINT}
          </span>
        )}
      </button>
      <CardData
        card={card}
        columns={columns}
        kind={kind}
        files={marks.files}
        subCards={subCards}
        marks={<FaceMarks m={marks} kind={kind} />}
      />
    </div>
  );
}

/**
 * A board card drawn again only when what it shows changed: a read of a large
 * board changes a few cards, and drawing every card on each read made the
 * phone slow (card phone-board-redraws-everything-slow-2026-11-12). Every
 * prop is kept steady by the board, so a shallow compare holds.
 */
const SteadyBoardCard = memo(BoardCard);

/** A run's step card, drawn again only when what it shows changed. */
const SteadyStepCard = memo(StepCard);

/** Whether two columns show alike on a card: their order is not shown there. */
function sameLook(a: KanbanColumn, b: KanbanColumn): boolean {
  const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
  keys.delete("order");
  return [...keys].every((k) =>
    Object.is(a[k as keyof KanbanColumn], b[k as keyof KanbanColumn]),
  );
}

function sameColumnLooks(
  a: readonly KanbanColumn[],
  b: readonly KanbanColumn[],
): boolean {
  return a.length === b.length && a.every((c, i) => sameLook(c, b[i]));
}

function sameKinds(a: readonly KanbanTag[], b: readonly KanbanTag[]): boolean {
  return (
    a.length === b.length &&
    a.every((k, i) => JSON.stringify(k) === JSON.stringify(b[i]))
  );
}

/**
 * `value`, or the one kept from an earlier draw while `same` holds, so the
 * cards that take it are not drawn again for a new copy of the same thing.
 */
function useSteady<T>(value: T, same: (a: T, b: T) => boolean): T {
  const [kept, setKept] = useState(value);
  if (kept === value || same(kept, value)) return kept;
  setKept(value);
  return value;
}

/**
 * A function that stays the same across draws and calls the latest `f`;
 * `undefined` while `f` is, since a card without it draws differently.
 */
function useSteadyCall<A extends unknown[], R>(
  f: ((...args: A) => R) | undefined,
): ((...args: A) => R) | undefined {
  const latest = useRef(f);
  useLayoutEffect(() => {
    latest.current = f;
  });
  const call = useCallback(
    (...args: A): R => (latest.current as (...args: A) => R)(...args),
    [],
  );
  return f === undefined ? undefined : call;
}

const NO_KINDS: readonly KanbanTag[] = [];

/** A lane's count beside its name: round, one digit a circle (DL-551). */
export function ColumnCount({
  name,
  count,
}: {
  name: string;
  count: number;
}): ReactElement {
  return (
    <Badge
      variant="outline"
      data-testid={`kanban-count-${name}`}
      className="h-5 min-w-5 rounded-full px-1.5"
    >
      {count}
    </Badge>
  );
}

/** The ghost's width, `w-56`, and its gap from the pointer and the window. */
const GHOST_WIDTH = 224;
const GHOST_MARGIN = 8;

/** The window's box: where the ghost stays when the board's box is unknown. */
function windowBox(): Box {
  return {
    left: 0,
    top: 0,
    right: window.innerWidth,
    bottom: window.innerHeight,
  };
}

/**
 * What a dragged card looks like under the pointer: its title, drawn only.
 * Drawn on the page's body: a panel the board sits in may carry a transform,
 * which would make "fixed" mean fixed to that panel, not to the window.
 * Away from every column it says that letting go puts the card back, so a
 * card held over the rail beside the board is not mistaken for a move.
 * It stays inside the board's own box (`panel`), narrowed when the board is.
 */
function DragGhost({
  dragging,
  panel,
}: {
  dragging: Dragging;
  panel: HTMLElement | null;
}): ReactElement {
  const nowhere = dragging.landing === null;
  const self = useRef<HTMLDivElement | null>(null);
  // The drawn height, read after each draw: a long title wraps to two lines.
  const [height, setHeight] = useState(0);
  useLayoutEffect(() => {
    const h = self.current?.offsetHeight ?? 0;
    if (h !== height) setHeight(h);
  });
  const bounds = panel?.getBoundingClientRect() ?? windowBox();
  const box = ghostBox(
    bounds,
    dragging.x,
    dragging.y,
    GHOST_WIDTH,
    height,
    GHOST_MARGIN,
  );
  return createPortal(
    <div
      ref={self}
      aria-hidden
      data-drag-ghost=""
      data-nowhere={nowhere ? "" : undefined}
      style={{ left: box.left, top: box.top, width: box.width }}
      className={cn(
        "pointer-events-none fixed z-50 rounded-md border bg-background px-2 py-1.5 text-body text-foreground shadow-lg",
        nowhere ? "border-dashed border-muted-foreground" : "border-primary",
      )}
    >
      <span className="line-clamp-2 wrap-anywhere">{dragging.card.title}</span>
      {nowhere && (
        <span className="block text-small text-muted-foreground">
          Let go to put it back.
        </span>
      )}
    </div>,
    document.body,
  );
}

/** Where a moved card would land, drawn as a line between cards. */
function DropLine(): ReactElement {
  return (
    <div aria-hidden data-drop-line="" className="h-1 shrink-0 bg-primary" />
  );
}

/**
 * How many tiles before the drawn end more are drawn: about a screen, so the
 * reader never scrolls to an end that is not the column's.
 */
const WINDOW_LEAD = 10;
/**
 * The most tiles a column draws at once to reach a card: one open now, one
 * moved by key or drag, or where key presses will leave one. Farther, the
 * card is not drawn and focus goes to the column's heading: drawing hundreds
 * of tiles at once freezes the board.
 */
const REACH_BOUND = 2 * WINDOW_PAGE;

/**
 * Whether the engine can say what is near view. Without it every card is
 * drawn: slow on a large board, but no card is out of reach.
 */
function canWindow(): boolean {
  return typeof IntersectionObserver !== "undefined";
}

/** A cut column's {@link ColumnRoom}, the last element of its list. */
function roomOf(list: Element): Element | null {
  const last = list.lastElementChild;
  return last?.hasAttribute("data-window-room") === true ? last : null;
}

/**
 * The free space a cut column's list holds below its drawn end. The board
 * scrolls as one page, and every column stretches to the tallest, so a
 * column cut short shows blank space down to the page's end: this element
 * fills that space and nothing more (it grows from no size into what is
 * free, and its margin takes back the column's gap), so it makes nothing
 * taller. A column that scrolls in its own box has no free space, and this
 * is empty at the drawn end. It is never a scroll anchor: anchored to it, the
 * browser would hold the page end in place as the column grows, and each
 * growth would draw more again.
 */
function ColumnRoom(): ReactElement {
  return (
    <div
      data-window-room=""
      aria-hidden
      className="-mt-2 flex-1 [overflow-anchor:none]"
    />
  );
}

/**
 * Asks for more of a column while any part of it from its tenth tile
 * before the drawn end down to the bottom of its list is in view, so a cut
 * column never shows blank space where cards should be. It sits before the
 * first of the last {@link WINDOW_LEAD} drawn tiles; a band
 * (`data-window-more`) spans from there to the drawn end, and the column's
 * {@link ColumnRoom} spans from the drawn end to the list's bottom. Both are
 * watched: an element that scrolls cuts each to what it shows, so they count
 * in whichever element scrolls, a column clipped off to the side sees
 * nothing, and a jump of any size that ends at or past the mark finds them.
 *
 * Keyed by how much is drawn, so each new end gets a new watch, and a region
 * still in view after more is drawn asks again (a watch reports at once what
 * it sees). Growth stops once the mark is below what the scroller shows.
 */
function NearEnd({
  drawn,
  onNear,
}: {
  drawn: number;
  onNear: (by: number) => void;
}): ReactElement {
  const self = useRef<HTMLDivElement | null>(null);
  const band = useRef<HTMLDivElement | null>(null);
  const near = useRef(onNear);
  useLayoutEffect(() => {
    near.current = onNear;
  });
  // The band reaches the drawn end, the top of the column's room. Measured
  // after each draw, and again when a tile after the mark changes size, so
  // the band never ends short of the drawn end nor past it.
  useLayoutEffect(() => {
    const el = self.current;
    const list = el?.parentElement;
    if (el == null || list == null || band.current === null) return;
    const span = band.current;
    const room = roomOf(list);
    const measure = (): void => {
      const end = (room ?? list.lastElementChild)?.getBoundingClientRect()[
        room === null ? "bottom" : "top"
      ];
      const top = el.getBoundingClientRect().top;
      const height = `${Math.max(0, (end ?? top) - top)}px`;
      if (span.style.height !== height) span.style.height = height;
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const sizes = new ResizeObserver(measure);
    for (let s = el.nextElementSibling; s !== null; s = s.nextElementSibling)
      if (s !== room) sizes.observe(s);
    return () => sizes.disconnect();
  });
  // `drawn` is fixed for each mark: the mark is keyed by it.
  useEffect(() => {
    const el = band.current;
    const list = self.current?.parentElement;
    if (el === null || list == null || !canWindow()) return;
    const room = roomOf(list);
    const seen = new Map<Element, IntersectionObserverEntry>();
    let asked = false;
    const watch = new IntersectionObserver((entries) => {
      for (const e of entries) seen.set(e.target, e);
      if (asked) return;
      const shown = [...seen.values()].filter((e) => e.isIntersecting);
      if (shown.length === 0) return;
      asked = true;
      const bottom = Math.max(...shown.map((e) => e.intersectionRect.bottom));
      const end =
        room?.getBoundingClientRect().top ?? el.getBoundingClientRect().bottom;
      near.current(
        growStep(
          drawn,
          list.getBoundingClientRect().top - list.scrollTop,
          end,
          bottom,
        ),
      );
    });
    watch.observe(el);
    if (room !== null) watch.observe(room);
    return () => watch.disconnect();
  }, [drawn]);
  // No height and no gap of its own: the margin takes back the column's gap.
  // The band is out of the flow and takes no pointer, so nothing moves. Like
  // the room, it is never a scroll anchor.
  return (
    <div ref={self} aria-hidden className="relative -mt-2 h-0 shrink-0">
      <div
        ref={band}
        data-window-more=""
        className="pointer-events-none absolute inset-x-0 top-0 [overflow-anchor:none]"
      />
    </div>
  );
}

/**
 * The tile `id` shows in, as a column and a place in its tiles (its board
 * cards, then its run's steps). `null` when no column draws it, as for a
 * sub-card, which no column does.
 */
function tilePlace(
  columns: readonly {
    name: string;
    boardCards: readonly KanbanFreeCard[];
    cards: readonly KanbanCard[];
  }[],
  id: string,
): { column: string; index: number } | null {
  for (const c of columns) {
    const board = c.boardCards.findIndex((k) => k.id === id);
    if (board !== -1) return { column: c.name, index: board };
    const step = c.cards.findIndex((k) => k.id === id);
    if (step !== -1)
      return { column: c.name, index: c.boardCards.length + step };
  }
  return null;
}

export function KanbanBoardView({
  board,
  shown,
  marks,
  within,
  onlyColumn = null,
  runId,
  seen,
  onOpenCard,
  onMoveCard,
  onNotMoved,
  archivedLane,
  reveal = null,
}: {
  /**
   * A card that must be drawn wherever it is in its column, such as the one
   * open now: the way back focuses it, and a card opened by a link may sit
   * far below what the reader scrolled to. `null` for none.
   */
  reveal?: string | null;
  /**
   * The person put a card somewhere, by drag or by key. Absent, cards do
   * not move. A promise holds key presses made meanwhile until it settles.
   */
  onMoveCard?: MoveCard;
  /** What a key press did when no move says it, in words to say. */
  onNotMoved?: (words: string) => void;
  /**
   * The Archived lane (`ArchivedLane.tsx`), drawn last in the strip while
   * the person shows it and every column is.
   */
  archivedLane?: ReactNode;
  /** The questions this reader has seen; a card asking others wears a bubble.
   * Absent, no card does. */
  seen?: ReadonlySet<string>;
  /** The whole board: every refusal is read from it, whatever is filtered. */
  board: KanbanBoard;
  /** The cards to show, in order ({@link viewBoard}); newest first by default. */
  shown?: KanbanBoard;
  /** Where the search found each card it added, by id ({@link viewBoard}). */
  marks?: ReadonlyMap<string, MatchMark>;
  /**
   * The sub-cards the search shows, by id, each with the title of the card
   * it sits directly under ({@link viewBoard}). Absent, none is drawn.
   */
  within?: ReadonlyMap<string, string | null>;
  /** Show this one declared column; `null` shows them all. */
  onlyColumn?: string | null;
  /** The run whose steps show; `null` shows board cards only. */
  runId: string | null;
  onOpenCard?: OpenCard;
}): ReactElement {
  const layout = layoutBoard(board, runId);
  const shownBoard =
    shown ?? viewBoard(board, runId, DEFAULT_SORT, NO_FILTER).board;
  const shownColumns = layoutBoard(shownBoard, runId).columns;
  const drawnColumns = shownColumns.filter(
    (c) => onlyColumn === null || c.name === onlyColumn,
  );
  // A sub-card is drawn on a column only as a search result named in
  // `within`, whatever `shown` holds; otherwise it shows only in its parent's
  // opened card ({@link onBoardFace}). The filter runs before the window is
  // cut, so the count and every page are of the cards the column shows.
  const columns = drawnColumns.map((c) => {
    const boardCards = c.boardCards.filter(
      (card) => onBoardFace(card) || within?.has(card.id) === true,
    );
    return { ...c, count: c.cards.length + boardCards.length, boardCards };
  });
  const subCards = useMemo(() => subCardCounts(board), [board]);
  const kinds = useSteady(board.card_kinds ?? NO_KINDS, sameKinds);
  // What each card is handed stays the same while it shows the same, so a
  // read draws again only the cards it changed.
  const cardColumns = useSteady(board.columns, sameColumnLooks);
  const openCard = useSteadyCall(onOpenCard);
  const strip = useRef<HTMLDivElement | null>(null);
  // A card moved by key or drag, while its move is on its way: focus
  // follows a card moved by key, and a drop lands where the person sees, so
  // the card is drawn where it lands. Cleared on the first draw after the
  // move is done, so a later move by anyone else draws nothing more.
  const [followed, setFollowed] = useState<{
    id: string;
    done: boolean;
  } | null>(null);
  const followMove = useSteadyCall<Parameters<MoveCard>, ReturnType<MoveCard>>(
    onMoveCard &&
      ((card, to) => {
        const mark = { id: card.id, done: false };
        setFollowed(mark);
        const sent = onMoveCard(card, to);
        const settle = (): void =>
          setFollowed((f) => (f === mark ? { ...mark, done: true } : f));
        if (sent instanceof Promise) sent.then(settle, settle);
        else settle();
        return sent;
      }),
  );
  // The board read after the move is drawn by the time the move settles: the
  // move's own read is published first. Cleared after that draw commits, not
  // while drawing: a read and its settling can come in one draw, and a clear
  // while drawing would throw away the draw that marks a far card, whose
  // column heading the page then focuses.
  useEffect(() => {
    if (followed?.done === true) setFollowed(null);
  }, [followed]);
  const openTapped = useMemo(
    () =>
      openCard &&
      ((card: KanbanFreeCard, opener: HTMLButtonElement) =>
        openCard(card.id, opener)),
    [openCard],
  );
  const moving = useCardMover(
    strip,
    () => keyOrder(columns),
    followMove,
    onNotMoved,
    board.free_cards,
    openTapped,
  );
  const { dragging, onPointerDown, onKey, takeClick } = moving;
  const steadyMover = useMemo(
    () => ({ onPointerDown, onKey, takeClick }),
    [onPointerDown, onKey, takeClick],
  );
  const mover = onMoveCard === undefined ? undefined : steadyMover;
  // A drag shows where it would drop; key presses not yet made, where they
  // will leave the card.
  const landing = dragging?.landing ?? moving.planned;
  const archived =
    board.archived_lane_shown === true && onlyColumn === null
      ? archivedLane
      : null;
  // How many tiles each column draws, by column; a column not named draws
  // its first page. It only grows: a tile the reader has seen stays drawn,
  // so scrolling back never jumps.
  const [drawLimits, setDrawLimits] = useState<ReadonlyMap<string, number>>(
    () => new Map(),
  );
  const windowed = canWindow();
  const limitOf = (name: string): number =>
    windowed ? (drawLimits.get(name) ?? WINDOW_PAGE) : Number.POSITIVE_INFINITY;
  const drawMore = useCallback((name: string, by = WINDOW_PAGE): void => {
    setDrawLimits((was) =>
      new Map(was).set(name, (was.get(name) ?? WINDOW_PAGE) + by),
    );
  }, []);
  // A card focused past a column's mark, as Tab walks down the column, draws
  // more of it, so the next card is there to reach and to move past.
  useEffect(() => {
    const el = strip.current;
    if (el === null) return;
    const focused = (e: FocusEvent): void => {
      const target = e.target as Element;
      const section = target.closest<HTMLElement>("section[data-column]");
      const mark = section?.querySelector("[data-window-more]");
      if (
        section?.dataset.column !== undefined &&
        mark != null &&
        mark.compareDocumentPosition(target) & Node.DOCUMENT_POSITION_FOLLOWING
      )
        drawMore(section.dataset.column);
    };
    el.addEventListener("focusin", focused);
    return () => el.removeEventListener("focusin", focused);
  }, [drawMore]);
  /** Whether `n` tiles of `column` are within {@link REACH_BOUND} of drawn. */
  const inReach = (column: string, n: number): boolean =>
    n - limitOf(column) <= REACH_BOUND;
  // Cards that must show but sit past the bound, by column: the column's
  // heading takes focus in their place (`data-far-cards`).
  const far = new Map<string, string[]>();
  // Draws a card that must show, with a lead after it, so the way back finds
  // it and keys can move it on. Set while drawing, so no frame lacks it. Its
  // place is fixed, so a draw that reaches it never asks again.
  const reachCard = (id: string): void => {
    const place = tilePlace(columns, id);
    if (place === null) return;
    const n = place.index + 1 + WINDOW_LEAD;
    if (limitOf(place.column) >= n) return;
    if (!inReach(place.column, n)) {
      far.set(place.column, [...(far.get(place.column) ?? []), id]);
      return;
    }
    setDrawLimits((was) =>
      new Map(was).set(
        place.column,
        Math.max(was.get(place.column) ?? WINDOW_PAGE, n),
      ),
    );
  };
  if (reveal !== null) reachCard(reveal);
  if (followed !== null) reachCard(followed.id);
  // Where key presses not yet made will leave their card is drawn, even past
  // the drawn end, so the person sees the place before the move is made. Only
  // while it is planned, and measured from what was drawn before the presses:
  // a long burst steps one place at a time, and kept, each step would draw
  // one more, past any bound. The move, once sent, draws its landing.
  const plan = moving.planned;
  let planned: { column: string; n: number } | null = null;
  if (plan !== null) {
    const at = plan.before === null ? null : tilePlace(columns, plan.before);
    const whole = columns.find((c) => c.name === plan.column);
    const goal =
      at !== null
        ? { column: at.column, n: at.index + 1 + WINDOW_LEAD }
        : plan.before === null && whole !== undefined
          ? {
              column: whole.name,
              n: whole.boardCards.length + whole.cards.length,
            }
          : null;
    if (goal !== null && inReach(goal.column, goal.n)) planned = goal;
  }
  const shownLimit = (name: string): number =>
    planned?.column === name
      ? Math.max(limitOf(name), planned.n)
      : limitOf(name);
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
        ref={strip}
        data-column-strip=""
        // Pressed and dragged, never read: on the phone a hold just off a
        // card would otherwise select a column's title and open the system's
        // Copy menu (`phoneSelect.css`). An open card is read, and is not
        // in here.
        data-press-region=""
        // Snapping would pull the strip back while a held card scrolls it.
        className={cn(
          "flex min-h-0 flex-1 gap-3 overflow-x-auto pb-2",
          dragging === null && "snap-x snap-mandatory",
        )}
      >
        {columns.map(({ name, label, cards, boardCards, count }) => {
          const total = boardCards.length + cards.length;
          const drawn = Math.min(total, shownLimit(name));
          const drawnBoard = boardCards.slice(0, drawn);
          const drawnSteps = cards.slice(0, drawn - drawnBoard.length);
          // The mark that asks for more sits a lead before the drawn end.
          const markAt = drawn < total ? Math.max(0, drawn - WINDOW_LEAD) : -1;
          const nearEnd = (at: number) =>
            at === markAt && (
              <NearEnd
                key={`more-${drawn}`}
                drawn={drawn}
                onNear={(by) => drawMore(name, by)}
              />
            );
          // The first card not drawn: a drop below the drawn ones lands
          // above it, not at the column's very end.
          const next =
            drawn < boardCards.length ? boardCards[drawn] : undefined;
          return (
            <section
              key={name}
              // The id is what cards and specs join on; the label is what a
              // person reads.
              data-column={name}
              data-next-card-id={next?.id}
              data-next-pinned={next?.pinned === true ? "" : undefined}
              data-far-cards={far.get(name)?.join(" ")}
              data-drop-target={landing?.column === name ? "" : undefined}
              aria-label={label}
              // On a phone a column takes 78% of the strip, so the next one
              // peeks in at the edge and says the board goes on sideways.
              className={cn(
                "flex w-[78%] shrink-0 snap-start flex-col gap-2 rounded-lg border bg-card/40 p-2 @min-[28rem]:w-[44%] @min-[40rem]:w-84",
                landing?.column === name && "border-primary",
              )}
            >
              {/* Takes focus in place of a card too far down to draw: it
                  names the column and its count, so the person knows where
                  the card is. Never in the Tab order. */}
              <div
                data-column-heading=""
                tabIndex={-1}
                className="flex items-center justify-between rounded-sm px-1 focus-visible:outline-2 focus-visible:outline-ring"
              >
                <span data-column-label="" className="text-section">
                  {label}
                </span>
                <ColumnCount name={name} count={count} />
              </div>
              {/* The padding holds a bubble that sits out over a card's
                corner, which the scroller would otherwise cut off. */}
              <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-1">
                {drawnBoard.map((card, at) => (
                  <Fragment key={card.id}>
                    {nearEnd(at)}
                    {landing?.column === name && landing.before === card.id && (
                      <DropLine />
                    )}
                    <SteadyBoardCard
                      columns={cardColumns}
                      card={card}
                      unseen={seen !== undefined && unseenOn(card, seen)}
                      mark={marks?.get(card.id)}
                      kinds={kinds}
                      onOpenCard={openCard}
                      mover={mover}
                      dragged={dragging?.card.id === card.id}
                      subCards={subCards.get(card.id) ?? 0}
                      within={within?.get(card.id)}
                    />
                  </Fragment>
                ))}
                {landing?.column === name &&
                  (landing.before === null ||
                    (next !== undefined && landing.before === next.id)) && (
                    <DropLine />
                  )}
                {drawnSteps.map((card, at) => (
                  <Fragment key={card.id}>
                    {nearEnd(drawnBoard.length + at)}
                    <SteadyStepCard
                      card={card}
                      unseen={seen !== undefined && unseenOn(card, seen)}
                      mark={marks?.get(card.id)}
                      onOpenCard={openCard}
                    />
                  </Fragment>
                ))}
                {drawn < total && <ColumnRoom />}
              </div>
            </section>
          );
        })}
        {archived}
      </div>
      {dragging !== null && (
        <DragGhost
          dragging={dragging}
          panel={
            strip.current?.closest<HTMLElement>("[data-board-page]") ??
            strip.current
          }
        />
      )}
    </>
  );
}
