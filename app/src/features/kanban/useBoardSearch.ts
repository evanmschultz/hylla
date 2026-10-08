/**
 * The search box's deeper answer, from the board search the MCP runs too: one
 * call over every card's text and its comments, questions and answers, and
 * by meaning while board embeddings are on. The cards whose own text holds
 * the words show at once without it (DL-560); this adds the rest after the
 * pause, so what is already on screen never waits.
 *
 * It asks again when the words, the mode or the board read change, so a card
 * or comment written since is found. Only the answer for the words now in the
 * box counts; an older one arriving late is dropped. A refusal or failure is
 * said as the host said it, and adds nothing rather than pretending to a
 * match.
 */

import type { BoardSearchMode, HyllaClient, KanbanBoard } from "@/lib/hylla";
import { useEffect, useRef, useState } from "react";
import { type SearchAnswer, searchWords } from "./boardView";

/** How long typing must pause before the board is searched. */
export const SEARCH_PAUSE_MS = 200;

export interface BoardSearchState {
  /** The answer for the words in the box; `null` until it comes. */
  answer: SearchAnswer | null;
  /** The modes this host offers; keyword alone until it says otherwise. */
  modes: BoardSearchMode[];
  /** A search for the words in the box is on its way. */
  searching: boolean;
  /** Why the last search failed, as the host said it. */
  error: string | null;
}

const KEYWORD_ONLY: BoardSearchMode[] = ["keyword"];

const NO_ANSWER: SearchAnswer = { rank: new Map(), reasons: new Map() };

function said(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function useBoardSearch(
  client: HyllaClient,
  text: string,
  mode: BoardSearchMode,
  board: KanbanBoard | null,
): BoardSearchState {
  // Untrimmed at the end: a space after the last word says it is whole
  // (DL-560). Marks alone hold no word to search for.
  const words = searchWords(text).length === 0 ? "" : text.trimStart();
  // What the last answer was for. "Searching" is read off it in the same
  // render the words change, so no frame shows an answer for other words.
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
          (found) => {
            if (ask !== asked.current) return;
            setModes(found.modes);
            setSettled({
              key,
              answer: {
                rank: new Map(found.cards.map((c, place) => [c.id, place])),
                reasons: new Map(found.cards.map((c) => [c.id, c.reasons])),
              },
              error: null,
            });
          },
          (err: unknown) => {
            if (ask !== asked.current) return;
            setSettled({ key, answer: NO_ANSWER, error: said(err) });
          },
        );
    }, SEARCH_PAUSE_MS);
    return () => clearTimeout(timer);
  }, [client, key, words, mode, board]);

  const current = key !== "" && settled?.key === key ? settled : null;
  return {
    answer: current?.answer ?? null,
    modes,
    searching: key !== "" && current === null,
    error: current?.error ?? null,
  };
}

/** One answered search: what it was for and what it said. */
interface Settled {
  key: string;
  answer: SearchAnswer;
  error: string | null;
}
