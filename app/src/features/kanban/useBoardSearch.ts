/**
 * The search box's answer, from the board search the MCP runs too: one call
 * over every card's text and its comments, questions and answers. The board
 * is never matched on this side, so the app and the agents find the same
 * cards for the same words.
 *
 * It asks again when the words, the mode or the board read change, so a card
 * or comment written since is found. Only the newest answer is kept; an older
 * one arriving late is dropped. A refusal or failure is said as the host said
 * it, and narrows the board to nothing rather than pretending to a match.
 */

import type { BoardSearchMode, HyllaClient, KanbanBoard } from "@/lib/hylla";
import { useEffect, useRef, useState } from "react";

/** How long typing must pause before the board is searched. */
export const SEARCH_PAUSE_MS = 200;

export interface BoardSearchState {
  /** The ids found for the words; `null` while the box is empty. */
  found: ReadonlySet<string> | null;
  /** Each found id's place in the answer, best match first. */
  rank: ReadonlyMap<string, number> | null;
  /** The modes this host offers; keyword alone until it says otherwise. */
  modes: BoardSearchMode[];
  /** A search for the words in the box is on its way. */
  searching: boolean;
  /** Why the last search failed, as the host said it. */
  error: string | null;
}

const KEYWORD_ONLY: BoardSearchMode[] = ["keyword"];

function said(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function useBoardSearch(
  client: HyllaClient,
  text: string,
  mode: BoardSearchMode,
  board: KanbanBoard | null,
): BoardSearchState {
  const words = text.trim();
  // What the last answer was for. "Searching" is read off it in the same
  // render the words change, so no frame shows a count the search has not
  // given yet.
  const key = words === "" ? "" : `${mode}\n${words}`;
  const [modes, setModes] = useState<BoardSearchMode[]>(KEYWORD_ONLY);
  const [settled, setSettled] = useState<Settled | null>(null);
  const asked = useRef(0);

  // What this host offers, before anything is typed, so the mode can be
  // chosen first. One card is enough to carry the answer.
  useEffect(() => {
    let live = true;
    client.boardSearch({ limit: 1 }).then(
      (answer) => {
        if (live) setModes(answer.modes);
      },
      () => {
        // The search itself says why when it runs; offering keyword alone
        // here is what a host that cannot answer can honour.
      },
    );
    return () => {
      live = false;
    };
  }, [client]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: a board re-read searches again, so text written since is found.
  useEffect(() => {
    const ask = ++asked.current;
    if (key === "") {
      setSettled(null);
      return;
    }
    const timer = setTimeout(() => {
      client
        .boardSearch({
          query: words,
          mode,
          every_word: mode === "keyword",
        })
        .then(
          (answer) => {
            if (ask !== asked.current) return;
            setModes(answer.modes);
            const ids = answer.cards.map((c) => c.id);
            setSettled({
              key,
              found: new Set(ids),
              rank: new Map(ids.map((id, place) => [id, place])),
              error: null,
            });
          },
          (err: unknown) => {
            if (ask !== asked.current) return;
            setSettled({
              key,
              found: new Set(),
              rank: new Map(),
              error: said(err),
            });
          },
        );
    }, SEARCH_PAUSE_MS);
    return () => clearTimeout(timer);
  }, [client, key, words, mode, board]);

  if (key === "")
    return { found: null, rank: null, modes, searching: false, error: null };
  const current = settled?.key === key;
  return {
    // Until the new words are answered, the last answer still narrows the
    // board, so typing never flashes every card back.
    found: settled?.found ?? null,
    rank: settled?.rank ?? null,
    modes,
    searching: !current,
    error: current ? (settled?.error ?? null) : null,
  };
}

/** One answered search: what it was for and what it said. */
interface Settled {
  key: string;
  found: ReadonlySet<string>;
  rank: ReadonlyMap<string, number>;
  error: string | null;
}
