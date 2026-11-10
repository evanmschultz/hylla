/**
 * Pure kanban projections. The board itself is read from the work graph
 * (`KanbanBoard`, DL-336) and its columns are the DECLARATION in declared order
 * (DL-312): this module names no column, so a column a user declares renders
 * with no FE change.
 *
 * Run lifecycle summaries still derive from the durable event log, because the
 * run node in the work graph carries no status.
 */

import {
  type KanbanAttachment,
  type KanbanBoard,
  type KanbanCard,
  type KanbanColumn,
  type KanbanFreeCard,
  type KanbanLinkedEntry,
  type KanbanQuestion,
  SEEDED_WORKFLOW_EVENT_NAMES,
  type WorkflowEvent,
  type WorkflowEventName,
} from "@/lib/hylla/types";
import type { LinkedWhat } from "@/lib/questionLink";

/** The cards one column holds: the selected run's steps, and every board card. */
interface ColumnCards {
  cards: KanbanCard[];
  boardCards: KanbanFreeCard[];
}

/** One declared column with its cards. */
export interface LaidOutColumn extends ColumnCards {
  /** The column's id, as cards and the declaration hold it. */
  name: string;
  /** The words shown for it ({@link columnLabel}). */
  label: string;
}

/**
 * The words a column is shown by: its declared label. A column declared with
 * none is shown by its own id, with the separators an id is written with read
 * as spaces. No id is given words here, so a column a user declares never needs
 * an FE change.
 */
export function columnLabel(
  columns: readonly KanbanColumn[],
  id: string,
): string {
  const declared = columns.find((c) => c.name === id)?.label?.trim();
  if (declared) return declared;
  const words = id.replace(/[_-]+/g, " ").trim();
  if (words === "") return id;
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** Cards naming a column the declaration lacks, grouped by that column. */
export interface UndeclaredColumn extends ColumnCards {
  column: string;
}

/** A column the person hid, and how many cards wait in it. */
export interface HiddenColumn {
  name: string;
  label: string;
  count: number;
}

/**
 * {@link layoutBoard}'s result: the shown columns in declared order, the
 * hidden ones, and the refusals.
 */
export interface BoardLayout {
  columns: LaidOutColumn[];
  hidden: HiddenColumn[];
  undeclared: UndeclaredColumn[];
}

/** A board card is tied to no run, so it carries a title where a step carries a key. */
export function isBoardCard(
  card: KanbanCard | KanbanFreeCard,
): card is KanbanFreeCard {
  return !("run_id" in card);
}

/**
 * Groups ONE run's cards, plus every board card, under the declared columns in
 * declared order. `runId` null shows board cards only. A card whose column is
 * undeclared lands in `undeclared` — never dropped, never given a column of its
 * own — so the viewer can refuse it loudly by name. A column the person hid
 * is left out of `columns` and listed in `hidden`, with its card count: it is
 * declared, so its cards are never refused.
 */
export function layoutBoard(
  board: KanbanBoard,
  runId: string | null,
): BoardLayout {
  const declared = [...board.columns].sort((a, b) => a.position - b.position);
  const byColumn = new Map<string, ColumnCards>();
  for (const col of board.columns)
    byColumn.set(col.name, { cards: [], boardCards: [] });
  const undeclared = new Map<string, ColumnCards>();
  const slot = (column: string): ColumnCards => {
    const declared = byColumn.get(column);
    if (declared !== undefined) return declared;
    const refused = undeclared.get(column) ?? { cards: [], boardCards: [] };
    undeclared.set(column, refused);
    return refused;
  };
  for (const card of board.free_cards) slot(card.column).boardCards.push(card);
  for (const card of board.cards) {
    if (card.run_id === runId) slot(card.column).cards.push(card);
  }
  const held = (name: string) =>
    byColumn.get(name) ?? { cards: [], boardCards: [] };
  return {
    columns: declared
      .filter((col) => col.hidden !== true)
      .map((col) => ({
        name: col.name,
        label: columnLabel(board.columns, col.name),
        ...held(col.name),
      })),
    hidden: declared
      .filter((col) => col.hidden === true)
      .map((col) => ({
        name: col.name,
        label: columnLabel(board.columns, col.name),
        count: held(col.name).cards.length + held(col.name).boardCards.length,
      })),
    undeclared: [...undeclared].map(([column, held]) => ({
      column,
      ...held,
    })),
  };
}

/** How the board nests sub-cards in their parents ({@link nestBoard}). */
export interface Nesting {
  /** Cards drawn inside a parent's tile, so not as tiles of their own. */
  nested: ReadonlySet<string>;
  /**
   * Each card's sub-cards drawn inside its tile, in board order. Empty in
   * the separate view.
   */
  inside: ReadonlyMap<string, readonly KanbanFreeCard[]>;
  /** Each card's sub-cards anywhere on the board, for its count by column. */
  children: ReadonlyMap<string, readonly KanbanFreeCard[]>;
  /** Each sub-card's parent, where the board holds it (Archived included). */
  parents: ReadonlyMap<string, KanbanFreeCard>;
}

/**
 * Which cards sit inside their parent (DL-665 item 1). `drawn` holds the
 * cards the view may draw at all (they pass its filters, in a column not
 * hidden); `columns` the columns it draws. A sub-card goes inside its
 * parent's tile while the parent is itself drawn, as a tile or inside one;
 * one whose parent is archived, hidden or filtered out stands in its own
 * column, with a chip naming its parent. With `separate` (DL-665 item 2)
 * every card stands on its own. A stored loop, which no write makes, still
 * draws every card once. `board` is the whole board, which names parents and
 * counts sub-cards; `order` the cards the view shows, in its order.
 */
export function nestBoard(
  board: KanbanBoard,
  order: readonly KanbanFreeCard[],
  drawn: ReadonlySet<string>,
  columns: ReadonlySet<string>,
  separate: boolean,
): Nesting {
  const all = [...board.free_cards, ...(board.archived_cards ?? [])];
  const byId = new Map(all.map((c) => [c.id, c]));
  const children = new Map<string, KanbanFreeCard[]>();
  const parents = new Map<string, KanbanFreeCard>();
  for (const card of all) {
    if (card.parent === undefined) continue;
    const parent = byId.get(card.parent);
    if (parent === undefined) continue;
    parents.set(card.id, parent);
    if (card.archived === true) continue;
    const list = children.get(parent.id) ?? [];
    list.push(card);
    children.set(parent.id, list);
  }
  const nested = new Set<string>();
  const inside = new Map<string, KanbanFreeCard[]>();
  if (separate) return { nested, inside, children, parents };
  // Where each card lands: inside its parent, as a tile, or nowhere. A card
  // met again while its own place is still being found is in a loop, and
  // lands nowhere for the one asking, so the loop opens at that card.
  const placed = new Map<string, "inside" | "tile" | "none">();
  const finding = new Set<string>();
  const place = (id: string): "inside" | "tile" | "none" => {
    const known = placed.get(id);
    if (known !== undefined) return known;
    if (finding.has(id)) return "none";
    const card = byId.get(id);
    if (card === undefined || !drawn.has(id)) return "none";
    finding.add(id);
    const up = card.parent;
    const where =
      up !== undefined && drawn.has(up) && place(up) !== "none"
        ? "inside"
        : columns.has(card.column)
          ? "tile"
          : "none";
    finding.delete(id);
    placed.set(id, where);
    return where;
  };
  for (const card of order) {
    if (place(card.id) !== "inside" || card.parent === undefined) continue;
    nested.add(card.id);
    const list = inside.get(card.parent) ?? [];
    list.push(card);
    inside.set(card.parent, list);
  }
  return { nested, inside, children, parents };
}

/**
 * A parent's sub-cards counted by column, in the columns' declared order,
 * each with the words the column shows by. A column the board does not
 * declare comes last, by its id.
 */
export function childCounts(
  columns: readonly KanbanColumn[],
  children: readonly KanbanFreeCard[],
): { column: string; label: string; count: number }[] {
  const order = [...columns].sort((a, b) => a.position - b.position);
  const counts = new Map<string, number>();
  for (const c of children)
    counts.set(c.column, (counts.get(c.column) ?? 0) + 1);
  const declared = order.filter((c) => counts.has(c.name)).map((c) => c.name);
  const rest = [...counts.keys()].filter((c) => !declared.includes(c)).sort();
  return [...declared, ...rest].map((column) => ({
    column,
    label: columnLabel(columns, column),
    count: counts.get(column) ?? 0,
  }));
}

/** Every file on a card: its own, and those on anything in its thread. */
export function cardAttachments(
  card: KanbanCard | KanbanFreeCard,
): KanbanAttachment[] {
  const holders = [
    card,
    ...card.comments,
    ...card.outcomes,
    ...card.questions.flatMap((q) => [q, ...q.answers]),
  ];
  return holders.flatMap((h) => h.attachments ?? []);
}

/** A card as a reader names it: its title, or a run step's key. */
function cardName(card: KanbanCard | KanbanFreeCard): string {
  return isBoardCard(card) ? card.title : card.step_key;
}

/** What a thread item is called, by where it sits on its card. */
function itemOn(
  card: KanbanCard | KanbanFreeCard,
  id: string,
): { what: string; author: string } | null {
  const of = (what: string, e: { author: string } | undefined) =>
    e === undefined ? null : { what, author: e.author };
  return (
    of(
      "Comment",
      card.comments.find((e) => e.id === id),
    ) ??
    of(
      "Question",
      card.questions.find((q) => q.id === id),
    ) ??
    of(
      "Reply",
      card.questions.flatMap((q) => q.answers).find((a) => a.id === id),
    ) ??
    of(
      "Outcome",
      card.outcomes.find((e) => e.id === id),
    )
  );
}

/**
 * The words a card or comment link is shown by in a link row: what the
 * target is, from the board as read, so it names the target even where the
 * linking text does not. `null` when the board holds no such target.
 */
export function linkTargetName(
  target: { kind: "card" | "comment"; id: string },
  here: KanbanCard | KanbanFreeCard,
  board: readonly (KanbanCard | KanbanFreeCard)[],
): string | null {
  const cards = [here, ...board.filter((c) => c.id !== here.id)];
  if (target.kind === "card") {
    const card = cards.find((c) => c.id === target.id);
    return card === undefined ? null : cardName(card);
  }
  for (const card of cards) {
    const item = itemOn(card, target.id);
    if (item === null) continue;
    const said = `${item.what} by ${item.author}`;
    return card.id === here.id ? said : `${said} on ${cardName(card)}`;
  }
  return null;
}

const ENTRY_WHAT: Readonly<Record<KanbanLinkedEntry, LinkedWhat>> = {
  comment: "comment",
  question: "question",
  answer: "reply",
  outcome: "outcome",
};

/**
 * What a card or comment link names, in a word, from the link alone: the
 * board may not show it. A thread item whose kind the desktop could not say
 * is called a comment, the word for any of them.
 */
export function linkTargetWhat(
  target:
    | { kind: "card" }
    | { kind: "missing" }
    | { kind: "comment"; entry?: KanbanLinkedEntry },
): LinkedWhat {
  if (target.kind === "card" || target.kind === "missing") return "card";
  return target.entry === undefined ? "comment" : ENTRY_WHAT[target.entry];
}

/** How many files {@link cardAttachments} finds. */
export function attachmentCount(card: KanbanCard | KanbanFreeCard): number {
  return cardAttachments(card).length;
}

/** A question as the reader meets it: one line first, the rest on request. */
export interface QuestionText {
  headline: string;
  /** `null` when the headline already says everything. */
  detail: string | null;
}

/**
 * The one line a question leads with. A question written without a title
 * leads with its first line, so a long body never lands on the reader first.
 */
export function questionText(q: KanbanQuestion): QuestionText {
  const body = q.body.trim();
  if (q.title !== null && q.title.trim() !== "") {
    return { headline: q.title, detail: body === "" ? null : body };
  }
  const cut = body.indexOf("\n");
  if (cut === -1) return { headline: body, detail: null };
  const rest = body.slice(cut + 1).trim();
  return { headline: body.slice(0, cut).trim(), detail: rest || null };
}

/**
 * A run's lifecycle status. `unknown` is the honest answer when the log carries
 * a name this build does not ship: the registry is OPEN (DL-312), so the fold
 * cannot tell whether a user-declared name closed the run, and guessing
 * `running` would show a finished run as in-flight with nothing to see it.
 */
export type RunStatus =
  | "running"
  | "completed"
  | "failed"
  | "cancelled"
  | "unknown";

/** The terminal statuses — the three run-level events the engine closes on. */
type TerminalStatus = Exclude<RunStatus, "running" | "unknown">;

/**
 * A single run's derived lifecycle summary. `status` is running until the run's
 * ONE terminal event arrives, so the derived status is total.
 */
export interface RunSummary {
  /** The run id (`WorkflowEvent.run_id`). */
  runId: string;
  /** The owning workflow id (first non-null seen for the run), or `null`. */
  workflow: string | null;
  /** Lifecycle status — {@link RunStatus}. */
  status: RunStatus;
  /** Latest `ts_ms` observed across the run's events (recency marker). */
  lastTsMs: number;
  /** `ts_ms` of the run's FIRST event (id-ordered log ⇒ run start). Surfaced in
   * the run selector so duplicate-workflow-named runs are disambiguable by
   * start time for keyboard + screen-reader users (a11y). */
  startedTsMs: number;
}

/**
 * The terminal {@link RunStatus} a run-level event implies, or `null` if the
 * event is non-terminal / not run-status-bearing.
 */
function terminalStatus(name: WorkflowEventName): TerminalStatus | null {
  switch (name) {
    case "workflow_completed":
      return "completed";
    case "run_failed":
      return "failed";
    case "run_cancelled":
      return "cancelled";
    default:
      return null;
  }
}

const SEEDED: ReadonlySet<string> = new Set(SEEDED_WORKFLOW_EVENT_NAMES);

/**
 * `true` for a name Hylla did NOT seed — a user's own declaration. Its effect on
 * a run's lifecycle is undeclared to this build, so the fold reports `unknown`
 * rather than inferring one.
 */
function isUnseeded(name: WorkflowEventName): boolean {
  return !SEEDED.has(name);
}

/**
 * Derives one {@link RunSummary} per distinct run from a (possibly interleaved,
 * multi-run) event log. Events with a `null` run_id are ignored (no run to
 * attribute). Output order = first-appearance order of each run_id.
 *
 * A run with no terminal event stays `running`, UNLESS its log carries a name
 * this build does not ship — then `unknown`. A terminal event outranks an
 * unseeded one whatever the order, because the engine emits exactly one.
 */
export function deriveRuns(events: Iterable<WorkflowEvent>): RunSummary[] {
  const byRun = new Map<string, RunSummary>();
  const closed = new Set<string>();
  for (const event of events) {
    if (event.run_id === null) {
      continue;
    }
    let summary = byRun.get(event.run_id);
    if (summary === undefined) {
      summary = {
        runId: event.run_id,
        workflow: event.workflow,
        status: "running",
        lastTsMs: event.ts_ms,
        startedTsMs: event.ts_ms,
      };
      byRun.set(event.run_id, summary);
    }
    if (summary.workflow === null && event.workflow !== null) {
      summary.workflow = event.workflow;
    }
    if (event.ts_ms > summary.lastTsMs) {
      summary.lastTsMs = event.ts_ms;
    }
    const terminal = terminalStatus(event.name);
    if (terminal !== null) {
      summary.status = terminal;
      closed.add(event.run_id);
    } else if (!closed.has(event.run_id) && isUnseeded(event.name)) {
      summary.status = "unknown";
    }
  }
  return [...byRun.values()];
}
