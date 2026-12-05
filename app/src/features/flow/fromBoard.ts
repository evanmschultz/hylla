/**
 * A card graph, or the whole board's graph, as the flow view's input: one
 * pure pass over the read, with no DOM, so a test, the dev page and the board
 * page run the same mapping. Both reads map by the same rules; only the words
 * differ, as a whole-board read has no focus card.
 *
 * The goal is up. The layout puts level 0 first in its direction and every
 * other box after all its level parents, so each edge is given with the end
 * that is nearer the goal as its upper end:
 * - a parent edge runs from the sub-card to the parent: the parent is upper;
 * - a link runs from the card that links to the card it names: the linking
 *   card is upper, as a card is above what it leans on;
 * - a wait runs from the waiting card to the card it waits on: the waiting
 *   card is upper, and the edge is a wait edge, which moves no box, so a
 *   blocked-by never changes a level or a column.
 *
 * The cost is one pass over the cards and one over the edges, with one map
 * lookup per card and three per edge: O(cards + edges) time and memory. Each
 * read is bounded by the core: a card graph by its own bounds, a board graph
 * at 5,000 cards and 20,000 ties.
 */

import type {
  KanbanBoardGraph,
  KanbanCardEdgeKind,
  KanbanCardGraph,
  KanbanCardGraphLeftOut,
} from "@/lib/hylla";
import type { FlowEdgeContent, FlowNodeContent } from "./FlowSurface";
import { EdgeKind, type PackedLevelGraph } from "./layout/levelLayout";

/** One card's box, in layout units, as the bench draws one. */
export const BOARD_BOX_WIDTH = 220;
export const BOARD_BOX_HEIGHT = 56;

/** A read the flow view maps: the graph around one card, or the whole board. */
export type FlowRead = KanbanCardGraph | KanbanBoardGraph;

/** Whether a read is the graph around one card; the whole board's has no focus. */
const isCardRead = (read: FlowRead): read is KanbanCardGraph =>
  "waits_on_focus" in read;

/**
 * The nouns a flow's words use for a node and an edge, each in its one and
 * its many form, and why an edge is not drawn. `edge` follows "a" in the
 * sentence of a whole graph with no edges.
 */
export interface FlowNouns {
  readonly node: string;
  readonly nodes: string;
  readonly edge: string;
  readonly edges: string;
  /** Why an edge the read named is not drawn, as the words end. */
  readonly notDrawnWhy: string;
}

export const BOARD_NOUNS: FlowNouns = {
  node: "card",
  nodes: "cards",
  edge: "tie",
  edges: "ties",
  notDrawnWhy: "an end is not a card here.",
};

export interface FlowInput {
  /**
   * The graph to lay out. Its `width` and `height` are the arrays below, so
   * it goes to the worker with `keep`: the worker gets a copy and the page
   * keeps every array.
   */
  readonly graph: PackedLevelGraph;
  /** Box sizes by node index, as the surface draws them. */
  readonly width: Float64Array;
  readonly height: Float64Array;
  readonly nodes: readonly FlowNodeContent[];
  readonly edges: readonly FlowEdgeContent[];
  /**
   * The focus card's id: a card read's first card; null for an empty read
   * and for the whole board, which has no focus.
   */
  readonly focus: string | null;
  /** The read is the whole board's. */
  readonly whole: boolean;
  /**
   * Edges the read named that are not drawn. The board drops only an edge
   * whose end is no card of the read: a repeat adds its links to the kept
   * edge's count. The code flow also drops a repeat of a kept edge.
   */
  readonly dropped: number;
}

/** `n` and its noun, singular for one. */
const count = (n: number, one: string, many: string) =>
  n === 1 ? `1 ${one}` : `${n} ${many}`;

/** Which end of an edge is upper, nearer the goal, by its kind. */
const UPPER_IS_FROM: Record<KanbanCardEdgeKind, boolean> = {
  parent: false,
  link: true,
  wait: true,
};

/**
 * @param columnLabel the words a column is said by, as the columns show it;
 *   absent, a box says the column's id.
 */
export function fromBoard(
  read: FlowRead,
  columnLabel: (column: string) => string = (column) => column,
): FlowInput {
  const whole = !isCardRead(read);
  const index = new Map<string, number>();
  const nodes: FlowNodeContent[] = [];
  for (const card of read.cards) {
    if (index.has(card.id)) continue;
    index.set(card.id, nodes.length);
    const where = card.column === null ? "No column" : columnLabel(card.column);
    nodes.push({
      id: card.id,
      title: card.title ?? card.key,
      detail: card.archived ? `${where} · archived` : where,
    });
  }
  const n = nodes.length;
  const upper: number[] = [];
  const lower: number[] = [];
  const kind: number[] = [];
  const edges: FlowEdgeContent[] = [];
  // Each kept edge's place in `edges`, by id: links into different entries
  // of the focus are one line, and their counts add up on it.
  const kept = new Map<string, number>();
  let dropped = 0;
  for (const edge of read.edges) {
    const from = index.get(edge.from);
    const to = index.get(edge.to);
    if (from === undefined || to === undefined) {
      dropped += 1;
      continue;
    }
    const id = `${edge.kind}:${edge.from}->${edge.to}`;
    const links = edge.count ?? 1;
    const at = kept.get(id);
    if (at !== undefined) {
      const was = edges[at];
      edges[at] = { ...was, count: (was.count ?? 1) + links };
      continue;
    }
    kept.set(id, edges.length);
    const fromIsUpper = UPPER_IS_FROM[edge.kind];
    upper.push(fromIsUpper ? from : to);
    lower.push(fromIsUpper ? to : from);
    const wait = edge.kind === "wait";
    kind.push(wait ? EdgeKind.wait : EdgeKind.level);
    edges.push(
      links > 1
        ? { id, kind: wait ? "wait" : "level", count: links }
        : { id, kind: wait ? "wait" : "level" },
    );
  }
  const width = new Float64Array(n).fill(BOARD_BOX_WIDTH);
  const height = new Float64Array(n).fill(BOARD_BOX_HEIGHT);
  return {
    graph: {
      width,
      height,
      upper: Int32Array.from(upper),
      lower: Int32Array.from(lower),
      kind: Uint8Array.from(kind),
    },
    width,
    height,
    nodes,
    edges,
    focus: whole || n === 0 ? null : nodes[0].id,
    whole,
    dropped,
  };
}

/**
 * The read with only the cards `keep` names, and the edges between them;
 * `left` counts the read's cards it leaves out. One pass over the cards and
 * one over the edges. The read's own
 * `left_out` and kind stay as they were: they say what the core left out,
 * not what the board's choices did.
 */
export function narrowRead(
  read: FlowRead,
  keep: ReadonlySet<string>,
): { readonly read: FlowRead; readonly left: number } {
  const all = new Set(read.cards.map((card) => card.id));
  const cards = read.cards.filter((card) => keep.has(card.id));
  const kept = new Set(cards.map((card) => card.id));
  // An edge goes out with a card it ties; an end that is no card of the read
  // stays, so the view still says that tie could not be drawn.
  const out = (id: string) => all.has(id) && !kept.has(id);
  const edges = read.edges.filter((edge) => !out(edge.from) && !out(edge.to));
  return { read: { ...read, cards, edges }, left: all.size - kept.size };
}

/** How many cards the board's search and filters leave out. */
export function narrowedWords(left: number): string {
  return `${count(left, "card", "cards")} the board's search and filters leave out.`;
}

/**
 * What the view draws, in words: the boxes and edges, that nothing has a tie,
 * and the edges it could not draw.
 */
export function shownWords(
  input: FlowInput,
  nouns: FlowNouns = BOARD_NOUNS,
): string[] {
  const { node, nodes, edge, edges } = nouns;
  /** A noun with its article: "an edge", "a tie". */
  const a = (noun: string) =>
    /^[aeiou]/i.test(noun) ? `an ${noun}` : `a ${noun}`;
  const words = [
    `${count(input.nodes.length, node, nodes)} · ${count(input.edges.length, edge, edges)}`,
  ];
  if (input.edges.length === 0)
    words.push(
      input.whole
        ? `No ${node} has ${a(edge)}.`
        : `This ${node} has no ${edges}.`,
    );
  if (input.dropped > 0)
    words.push(
      `${count(input.dropped, edge, edges)} not drawn: ${nouns.notDrawnWhy}`,
    );
  return words;
}

/**
 * How many boxes a pin hides, in words: the pinned chain is all that is drawn.
 * With none hidden it still says so, so a pin is heard to take hold.
 */
export function pinnedWords(
  hidden: number,
  nouns: FlowNouns = BOARD_NOUNS,
): string {
  if (hidden === 0) return `Every ${nouns.node} is in the pinned chain.`;
  return hidden === 1
    ? `1 ${nouns.node} is outside the pinned chain and hidden.`
    : `${hidden} ${nouns.nodes} are outside the pinned chain and hidden.`;
}

/**
 * What the read left out, in words, one sentence a part; empty when the read
 * is complete. In a card read the cards that wait on the focus are never
 * read, so that is always said.
 */
export function leftOutWords(read: FlowRead): string[] {
  const out: KanbanCardGraphLeftOut = read.left_out;
  const whole = !isCardRead(read);
  const words: string[] = [];
  if (out.archived > 0)
    words.push(
      `${count(out.archived, "archived card", "archived cards")} not shown.`,
    );
  if (out.cards > 0)
    words.push(
      `${count(out.cards, "more card", "more cards")} past the limit.`,
    );
  if (out.not_shown > 0)
    words.push(
      `${count(out.not_shown, "card or entry", "cards or entries")} ${whole ? "" : "near this card "}you are not shown.`,
    );
  if (out.ties > 0)
    words.push(
      out.ties === 1
        ? "1 tie to a card not shown is not drawn."
        : `${out.ties} ties to cards not shown are not drawn.`,
    );
  if (out.ties_unread) words.push("More ties exist than were read.");
  if (out.links_elsewhere > 0)
    words.push(
      `${count(out.links_elsewhere, "link", "links")} to something that is not a card.`,
    );
  if (out.waits_elsewhere > 0)
    words.push(
      `${count(out.waits_elsewhere, "wait", "waits")} on a card outside this graph.`,
    );
  if (out.waits_out_of_sight > 0)
    words.push(
      `${count(out.waits_out_of_sight, "wait", "waits")} you may not be told of.`,
    );
  if (out.duties_unreadable > 0)
    words.push(
      `${count(out.duties_unreadable, "duty", "duties")} could not be read.`,
    );
  if (isCardRead(read) && read.waits_on_focus === "not_read")
    words.push(
      "Cards that wait on this card show only when another tie brings them in.",
    );
  return words;
}
