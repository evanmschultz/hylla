/**
 * The search box's deeper answer, from the board search the MCP runs too: one
 * call over every card's text and its comments, questions and answers, and
 * by meaning while board embeddings are on. The cards whose own text holds
 * the words show at once without it (DL-560); this adds the rest after the
 * pause, so what is already on screen never waits.
 *
 * It asks again when the words, the mode or the board read change, so a card
 * or comment written since is found. Only the answer for the words now in the
 * box counts; an older one arriving late, answer or failure, is dropped. A
 * refusal or failure is said in the person's words, and adds nothing rather
 * than pretending to a match.
 *
 * What the host offers can change while the board is open: search by meaning
 * turned off in Settings. A search refused for that reason, or the window
 * coming back to the front, reads the offer again, and a mode no longer
 * offered is never asked for.
 */

import type { BoardSearchMode, HyllaClient, KanbanBoard } from "@/lib/hylla";
import {
  boardSearchRefusal,
  boardSearchWords,
  type PlainWords,
} from "@/lib/hylla/boardSearchWords";
import { useCallback, useEffect, useRef, useState } from "react";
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
  /** Why the last search failed, in the person's words. */
  error: PlainWords | null;
}

const KEYWORD_ONLY: BoardSearchMode[] = ["keyword"];

const NO_ANSWER: SearchAnswer = { rank: new Map(), reasons: new Map() };

/**
 * @param mode the mode the person chose; one the host no longer offers is
 *   searched as words, never asked for.
 */
export function useBoardSearch(
  client: HyllaClient,
  text: string,
  mode: BoardSearchMode,
  board: KanbanBoard | null,
): BoardSearchState {
  const [modes, setModes] = useState<BoardSearchMode[]>(KEYWORD_ONLY);
  const asking: BoardSearchMode = modes.includes(mode) ? mode : "keyword";
  // Untrimmed at the end: a space after the last word says it is whole
  // (DL-560). Marks alone hold no word to search for.
  const words = searchWords(text).length === 0 ? "" : text.trimStart();
  // What the last answer was for. "Searching" is read off it in the same
  // render the words change, so no frame shows an answer for other words.
  const key = words === "" ? "" : `${asking}\n${words}`;
  const [settled, setSettled] = useState<Settled | null>(null);
  const asked = useRef(0);

  // Every answer says what the host offers; only the newest asked counts, so
  // an old answer arriving late cannot bring back a mode since turned off.
  const offerAsked = useRef(0);
  const offerShown = useRef(0);
  const offered = useCallback((ticket: number, now: BoardSearchMode[]) => {
    if (ticket < offerShown.current) return;
    offerShown.current = ticket;
    setModes(now);
  }, []);

  // What this host offers. One card is enough to carry the answer.
  const readOffer = useCallback(() => {
    const ticket = ++offerAsked.current;
    client.boardSearch({ limit: 1 }).then(
      (answer) => offered(ticket, answer.modes),
      () => {
        // The search itself says why when it runs; what was offered stays
        // until a host that can answer says otherwise.
      },
    );
  }, [client, offered]);

  // Before anything is typed, so the mode can be chosen first; and again
  // whenever the window comes back to the front, where Settings may have
  // turned meaning on or off.
  useEffect(() => {
    readOffer();
    window.addEventListener("focus", readOffer);
    return () => window.removeEventListener("focus", readOffer);
  }, [readOffer]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: a board re-read searches again, so text written since is found.
  useEffect(() => {
    const ask = ++asked.current;
    if (key === "") {
      setSettled(null);
      return;
    }
    const timer = setTimeout(() => {
      const ticket = ++offerAsked.current;
      client
        .boardSearch({
          query: words,
          mode: asking,
          every_word: asking === "keyword",
        })
        .then(
          (found) => {
            offered(ticket, found.modes);
            if (ask !== asked.current) return;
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
            // Meaning was turned off since the offer was read: read it
            // again, so the board stops asking for it.
            if (boardSearchRefusal(err)?.kind === "embeddings_off") readOffer();
            if (ask !== asked.current) return;
            setSettled({
              key,
              answer: NO_ANSWER,
              error: boardSearchWords(err),
            });
          },
        );
    }, SEARCH_PAUSE_MS);
    return () => clearTimeout(timer);
  }, [client, key, words, asking, board, offered, readOffer]);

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
  error: PlainWords | null;
}
