/**
 * A flow graph read and mapped for the flow view, with every state said in
 * words: nothing asked, reading, failed, no such card, nothing to show, or
 * the graph. `useFlowRead` is the loop for any answer; `useBoardFlow` serves
 * both board reads with it: the graph around one card and the whole board's
 * graph.
 *
 * It reads once per read function, and again each time `version` moves: the
 * caller passes the live-update signal it follows, so the view never stays
 * on a board that changed. A whole-board read is heavy, so one read runs at
 * a time: what changes while it runs waits, and when it ends one more read
 * takes in every change made meanwhile. While a read for a newer version
 * runs, the last graph stays shown; a read for another graph shows only once
 * that graph's answer comes. A later read that fails keeps the last graph
 * shown and says the failure beside it.
 *
 * The caller may narrow what is shown to the cards it names (the board's
 * search and filters), and names the words a column is said by. Neither
 * reads again: the last answer is mapped again. A read that answers the same
 * graph keeps the shown one, so nothing is mapped or laid out again.
 */

import { useEffect, useMemo, useRef, useState } from "react";
import {
  type FlowInput,
  type FlowRead,
  fromBoard,
  leftOutWords,
  narrowedWords,
  narrowRead,
} from "./fromBoard";

/**
 * The one client call the view needs, bound to what it reads:
 * `HyllaClient.kanbanCardGraph` for one card, `kanbanBoardGraph` for the
 * board. A card read answers null for an id that holds no card.
 */
export type FlowReadOf<R> = () => Promise<R | null>;

export type ReadFlowGraph = FlowReadOf<FlowRead>;

export type FlowState =
  | { readonly state: "none"; readonly words: string }
  | { readonly state: "loading"; readonly words: string }
  | { readonly state: "error"; readonly words: string }
  | { readonly state: "missing"; readonly words: string }
  | { readonly state: "empty"; readonly words: string }
  | {
      readonly state: "ready";
      readonly input: FlowInput;
      /** What the read and the caller's narrowing left out, one sentence a part. */
      readonly leftOut: readonly string[];
      /** Why the latest read failed while this graph stays shown; null when it is current. */
      readonly error: string | null;
      /** One line the caller says under the status about this graph, if any. */
      readonly note?: string;
      /** The kinds of the nodes shown, as the read names them, sorted and
       * once each; only a read whose nodes have kinds gives them. */
      readonly kinds?: readonly string[];
    };

/** What the caller shows of a read. */
export interface FlowShape {
  /** The cards to show, by id; null shows every card read. */
  readonly keep: ReadonlySet<string> | null;
  /** The words a column is said by. */
  readonly columnLabel: (column: string) => string;
}

/** Every card read, each column said by its id. */
export const WHOLE_READ: FlowShape = {
  keep: null,
  columnLabel: (column) => column,
};

/** What the view says while nothing is read, while it reads, and on a failure. */
export interface FlowReadWords {
  readonly none: string;
  readonly loading: string;
  readonly failed: string;
}

export const CARD_FLOW_WORDS: FlowReadWords = {
  none: "No card is named, so there is no flow to show.",
  loading: "Reading the card's ties…",
  failed: "Could not read the card's ties",
};

export const BOARD_FLOW_WORDS: FlowReadWords = {
  none: "The flow layout is not chosen.",
  loading: "Reading the board's cards and ties…",
  failed: "Could not read the board's cards and ties",
};

export const MISSING_WORDS = "No card has this id.";
export const EMPTY_WORDS = "There are no cards here to show.";

export function failedWords(words: FlowReadWords, error: unknown): string {
  const why = error instanceof Error ? error.message : String(error);
  return `${words.failed}: ${why}`;
}

/** A later read's failure, said beside the graph that stays shown. */
export function keptWords(failed: string): string {
  return `${failed} — the last graph read stays shown.`;
}

/** Maps one answer of the read, as the caller shows it, to the view's state. */
export function boardFlowState(
  read: FlowRead | null,
  shape: FlowShape = WHOLE_READ,
): FlowState {
  if (read === null) return { state: "missing", words: MISSING_WORDS };
  const narrowed = shape.keep === null ? null : narrowRead(read, shape.keep);
  const shown = narrowed?.read ?? read;
  const left =
    narrowed === null || narrowed.left === 0
      ? []
      : [narrowedWords(narrowed.left)];
  if (shown.cards.length === 0)
    return { state: "empty", words: [EMPTY_WORDS, ...left].join(" ") };
  return {
    state: "ready",
    input: fromBoard(shown, shape.columnLabel),
    leftOut: [...left, ...leftOutWords(read)],
    error: null,
  };
}

/** The last answer for one read function: its graph, and why a read failed. */
interface Answer<R> {
  readonly read: FlowReadOf<R>;
  /** The last good answer; undefined while no read of it has succeeded. */
  readonly graph: R | null | undefined;
  /** `graph` as JSON, so a later read compares with it serializing only itself. */
  readonly text: string | undefined;
  readonly error: string | null;
}

/** What the caller wants read now. */
interface Wanted<R> {
  readonly read: FlowReadOf<R> | null;
  readonly words: FlowReadWords;
  readonly version: unknown;
}

/**
 * What the caller's shape changes in the mapping of `graph`, as text: the
 * kept ids the graph holds, or "*" when it keeps every card, and the words
 * of each column those cards are in. Two shapes with the same text map the
 * graph to the same content, so a kept id the graph does not hold yet, or a
 * renamed column no shown card is in, maps and lays out nothing again. One
 * pass over the cards.
 */
function shapeText(graph: FlowRead | null, shape: FlowShape): string {
  if (graph === null) return "";
  const { keep, columnLabel } = shape;
  const held: string[] = [];
  const labels = new Map<string, string>();
  let all = true;
  for (const card of graph.cards) {
    if (keep !== null && !keep.has(card.id)) {
      all = false;
      continue;
    }
    held.push(card.id);
    if (card.column !== null && !labels.has(card.column))
      labels.set(card.column, columnLabel(card.column));
  }
  return JSON.stringify([all ? "*" : held, [...labels]]);
}

const sameWanted = <R>(a: Wanted<R>, b: Wanted<R>) =>
  a.read === b.read && a.words === b.words && Object.is(a.version, b.version);

/**
 * How the caller shows one kind of answer. `key` is the text of what the
 * caller's own choices change in the mapping of an answer: two mappings with
 * the same key map the same answer to the same state, so `state` runs again
 * only when the answer or its key moves. A mapping whose key never changes
 * is never applied again to an answer already mapped, even when the mapping
 * itself is new. `key` runs again each time the mapping is a new object, so
 * a caller memoizes the mapping it builds in a render.
 */
export interface FlowMapping<R> {
  readonly key: (graph: R | null) => string;
  readonly state: (graph: R | null) => FlowState;
}

/**
 * The one-read-at-a-time loop for any answer `R`. An answer must be plain
 * JSON: a read that answers the same JSON text as the last keeps the shown
 * answer, so whatever JSON does not carry (a Map, a typed array, undefined)
 * is not compared.
 *
 * @param read the read to make; null reads nothing. A new function is a new
 *   graph: the view says it is reading until its answer comes.
 * @param words the words of this read's states; a constant.
 * @param mapping how the caller shows an answer. While hidden, the mapping
 *   of the last shown render is kept.
 * @param version the caller's live-update signal: each new value reads again.
 * @param hidden true while the view is not on screen: it starts no read and
 *   maps nothing, and keeps what it showed. Shown again, it reads once if
 *   the version moved meanwhile.
 */
export function useFlowRead<R>(
  read: FlowReadOf<R> | null,
  words: FlowReadWords,
  mapping: FlowMapping<R>,
  version: unknown = 0,
  hidden = false,
): FlowState {
  const [answer, setAnswer] = useState<Answer<R> | null>(null);
  const wanted = useRef<Wanted<R> | null>(null);
  /** The last read started. */
  const asked = useRef<Wanted<R> | null>(null);
  const running = useRef(false);
  const alive = useRef(true);
  const hiddenNow = useRef(hidden);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  useEffect(() => {
    hiddenNow.current = hidden;
    const now: Wanted<R> = { read, words, version };
    const was = wanted.current;
    if (was === null || !sameWanted(was, now)) wanted.current = now;
    if (hidden || running.current) return;
    const ask = wanted.current;
    if (ask === null || ask.read === null) return;
    if (asked.current !== null && sameWanted(asked.current, ask)) return;
    const start = (ask: Wanted<R>, run: FlowReadOf<R>) => {
      running.current = true;
      asked.current = ask;
      const settle = (graph: R | null | undefined, error: string | null) => {
        running.current = false;
        if (!alive.current) return;
        const latest = wanted.current;
        if (latest?.read === run) {
          const text = graph === undefined ? undefined : JSON.stringify(graph);
          setAnswer((prev) => {
            const was = prev?.read === run ? prev : null;
            if (graph === undefined)
              return {
                read: run,
                graph: was?.graph,
                text: was?.text,
                error,
              };
            // The same graph keeps its identity: nothing is mapped or laid
            // out again.
            if (was !== null && was.text === text)
              return was.error === null ? was : { ...was, error: null };
            return { read: run, graph, text, error: null };
          });
        }
        if (
          latest !== null &&
          !sameWanted(latest, ask) &&
          latest.read !== null &&
          !hiddenNow.current
        )
          start(latest, latest.read);
      };
      run().then(
        (graph) => settle(graph, null),
        (error: unknown) => settle(undefined, failedWords(ask.words, error)),
      );
    };
    start(ask, ask.read);
  }, [read, words, version, hidden]);

  // While hidden, what is shown stays as it was when the view went away.
  const shownRef = useRef({ read, answer, mapping });
  if (!hidden) shownRef.current = { read, answer, mapping };
  const showing = shownRef.current.read;
  const held = shownRef.current.answer;
  const shownMapping = shownRef.current.mapping;
  const shown = held !== null && held.read === showing ? held : null;
  const graph = shown?.graph;
  const key = useMemo(
    () => (graph === undefined ? "" : shownMapping.key(graph)),
    [graph, shownMapping],
  );
  // Mapped again only when the graph or what the caller's choices change in
  // it moves: the layout starts for each new input.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `key` holds what the mapping changes in the result.
  const mapped = useMemo(
    () => (graph === undefined ? null : shownMapping.state(graph)),
    [graph, key],
  );

  if (showing === null) return { state: "none", words: words.none };
  if (shown === null) return { state: "loading", words: words.loading };
  if (mapped === null || (mapped.state !== "ready" && shown.error !== null))
    return { state: "error", words: shown.error ?? words.failed };
  if (mapped.state !== "ready" || shown.error === null) return mapped;
  return { ...mapped, error: keptWords(shown.error) };
}

/**
 * The board's reads, shown as the caller's shape says.
 *
 * @param read the read to make; null reads nothing.
 * @param words the words of this read's states; a constant.
 * @param version the caller's live-update signal: each new value reads again.
 * @param shape what of the read to show; a new set or label function that
 *   leaves the shown cards and their column words the same maps nothing
 *   again.
 * @param hidden true while the view is not on screen, as for `useFlowRead`.
 */
export function useBoardFlow(
  read: ReadFlowGraph | null,
  words: FlowReadWords,
  version: unknown = 0,
  shape: FlowShape = WHOLE_READ,
  hidden = false,
): FlowState {
  const { keep, columnLabel } = shape;
  // `useFlowRead` maps again only when its key moves, and the key is what
  // the shape changes in the answer.
  const mapping = useMemo<FlowMapping<FlowRead>>(
    () => ({
      key: (graph) =>
        graph === null ? "" : shapeText(graph, { keep, columnLabel }),
      state: (graph) => boardFlowState(graph, { keep, columnLabel }),
    }),
    [keep, columnLabel],
  );
  return useFlowRead(read, words, mapping, version, hidden);
}
