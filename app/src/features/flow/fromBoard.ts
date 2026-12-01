/**
 * The board's card graph as the flow view's input: one pure pass over the
 * read, with no DOM, so a test and the page run the same mapping.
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
 * lookup per card and three per edge: O(cards + edges) time and memory. The
 * read itself is bounded by the core, so the input never grows with the whole
 * board.
 */

import type {
  KanbanCardEdgeKind,
  KanbanCardGraph,
  KanbanCardGraphLeftOut,
} from "@/lib/hylla";
import type { FlowEdgeContent, FlowNodeContent } from "./FlowSurface";
import { EdgeKind, type PackedLevelGraph } from "./layout/levelLayout";

/** One card's box, in layout units, as the bench draws one. */
export const BOARD_BOX_WIDTH = 220;
export const BOARD_BOX_HEIGHT = 56;

export interface BoardFlowInput {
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
  /** The focus card's id: the read's first card; null for an empty read. */
  readonly focus: string | null;
  /** Edges whose end is no card of the read, or repeat an edge already kept. */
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

export function fromBoard(read: KanbanCardGraph): BoardFlowInput {
  const index = new Map<string, number>();
  const nodes: FlowNodeContent[] = [];
  for (const card of read.cards) {
    if (index.has(card.id)) continue;
    index.set(card.id, nodes.length);
    const where = card.column ?? "No column";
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
  const seen = new Set<string>();
  let dropped = 0;
  for (const edge of read.edges) {
    const from = index.get(edge.from);
    const to = index.get(edge.to);
    const id = `${edge.kind}:${edge.from}->${edge.to}`;
    if (from === undefined || to === undefined || seen.has(id)) {
      dropped += 1;
      continue;
    }
    seen.add(id);
    const fromIsUpper = UPPER_IS_FROM[edge.kind];
    upper.push(fromIsUpper ? from : to);
    lower.push(fromIsUpper ? to : from);
    const wait = edge.kind === "wait";
    kind.push(wait ? EdgeKind.wait : EdgeKind.level);
    edges.push({ id, kind: wait ? "wait" : "level" });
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
    focus: n === 0 ? null : nodes[0].id,
    dropped,
  };
}

/**
 * What the view draws, in words: the boxes and edges, that the card has no
 * ties, and the edges it could not draw.
 */
export function shownWords(input: BoardFlowInput): string[] {
  const words = [
    `${count(input.nodes.length, "card", "cards")} · ${count(input.edges.length, "tie", "ties")}`,
  ];
  if (input.edges.length === 0) words.push("This card has no ties.");
  if (input.dropped > 0)
    words.push(
      `${count(input.dropped, "tie", "ties")} not drawn: an end is not a card here, or it repeats a tie.`,
    );
  return words;
}

/**
 * What the read left out, in words, one sentence a part; empty when the read
 * is complete. The cards that wait on the focus are never read, so that is
 * always said.
 */
export function leftOutWords(read: KanbanCardGraph): string[] {
  const out: KanbanCardGraphLeftOut = read.left_out;
  const words: string[] = [];
  if (out.cards > 0)
    words.push(
      `${count(out.cards, "more card", "more cards")} past the limit.`,
    );
  if (out.not_shown > 0)
    words.push(
      `${count(out.not_shown, "card or entry", "cards or entries")} near this card you are not shown.`,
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
  if (read.waits_on_focus === "not_read")
    words.push(
      "Cards that wait on this card show only when another tie brings them in.",
    );
  return words;
}
