/**
 * The search box's deeper answer, from the board search the MCP runs too: one
 * call over every card's text and its comments, questions and answers, and
 * by meaning while board embeddings are on. The cards whose own text holds
 * the words show at once without it (DL-560); this adds the rest after the
 * pause, so what is already on screen never waits.
 *
 * It asks again when the words or the mode change, or a board read lands past
 * a moved mark, so a card or comment written since is found. A card opened
 * while words are in the box reads only its thread, which moves no mark, so it
 * asks nothing. Only the answer for the words now in the box counts; an older
 * one arriving late, answer or failure, is dropped. A refusal or failure is
 * said in the person's words, and adds nothing rather than pretending to a
 * match.
 *
 * What the host offers can change while the board is open: search by meaning
 * turned off in Settings. A search refused for that reason, or the window
 * coming back to the front, reads the offer again, and a mode no longer
 * offered is never asked for.
 *
 * Meaning search just turned on is "getting ready" until its index is made.
 * That is a passing state, not a failure: it is said as one, the search is
 * asked again every little while, and the words go once an answer comes or
 * the search fails another way: a failed search is not asked again by itself,
 * since each search by meaning asks the model.
 * If the host could not make the index, that is said with its reason and is
 * not asked again by itself: nothing on the host is trying until the person
 * asks it to try again.
 */

import type { BoardSearchMode, HyllaClient } from "@/lib/hylla";
import {
  boardSearchFailure,
  boardSearchRefusal,
  boardSearchWords,
  GETTING_READY_WORDS,
  type PlainWords,
} from "@/lib/hylla/boardSearchWords";
import { useCallback, useEffect, useRef, useState } from "react";
import { type SearchAnswer, searchWords } from "./boardView";

/** How long typing must pause before the board is searched. */
export const SEARCH_PAUSE_MS = 200;

/** How often a search by meaning that is getting ready is asked again. */
export const GETTING_READY_RETRY_MS = 3_000;

export interface BoardSearchState {
  /** The answer for the words in the box; `null` until it comes. */
  answer: SearchAnswer | null;
  /** The modes this host offers; keyword alone until it says otherwise. */
  modes: BoardSearchMode[];
  /** A search for the words in the box is on its way. */
  searching: boolean;
  /** Why the last search failed, in the person's words. */
  error: PlainWords | null;
  /**
   * Search by meaning is getting ready, in the person's words, while words
   * are in the box and searched by meaning; `null` once it is ready.
   */
  gettingReady: string | null;
  /**
   * Search by meaning could not get ready, in the person's words with the
   * reason, while words are in the box and searched by meaning; nothing
   * tries again until {@link BoardSearchState.retryMeaning}.
   */
  meaningFailed: PlainWords | null;
  /** Items prepared now and items meaning search could not reach. */
  embeddingNotice: PlainWords | null;
  /** Asks the host to try again to get search by meaning ready. */
  retryMeaning: () => void;
}

const KEYWORD_ONLY: BoardSearchMode[] = ["keyword"];

const NO_ANSWER: SearchAnswer = { rank: new Map(), reasons: new Map() };

/**
 * @param mode the mode the person chose; one the host no longer offers is
 *   searched as words, never asked for.
 * @param reads the board reader's count of reads that landed. It moves only
 *   when the board's mark moved or a read was forced, so a card opened, its
 *   thread arriving, or a failed poll never searches again.
 */
export function useBoardSearch(
  client: HyllaClient,
  text: string,
  mode: BoardSearchMode,
  reads: number,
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
  // Kept across words and modes: meaning stays getting ready until a search
  // by meaning is answered.
  const [readying, setReadying] = useState<string | null>(null);
  // Kept the same way: failed until a search by meaning is answered, or the
  // person asks to try again.
  const [failed, setFailed] = useState<PlainWords | null>(null);
  // The host refused the person's Try again. Said until they try again or
  // a search by meaning is answered: a search that only says the index is
  // still not made is no answer to it.
  const [retryRefused, setRetryRefused] = useState<PlainWords | null>(null);
  const [tries, setTries] = useState(0);

  // Every answer says what the host offers; only the newest asked counts, so
  // an old answer arriving late cannot bring back a mode since turned off.
  const offerAsked = useRef(0);
  const offerShown = useRef(0);
  const offered = useCallback((ticket: number, now: BoardSearchMode[]) => {
    if (ticket < offerShown.current) return;
    offerShown.current = ticket;
    setModes(now);
  }, []);

  // What this host offers, read from its settings alone: asked on every
  // focus, so it must never read the board.
  const readOffer = useCallback(() => {
    const ticket = ++offerAsked.current;
    client.boardSearchOffer().then(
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

  // biome-ignore lint/correctness/useExhaustiveDependencies: a read past a moved mark searches again, so text written since is found; so does each try while meaning gets ready.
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
            // Any answer by meaning, however late, says it is ready.
            if (asking !== "keyword") {
              setReadying(null);
              setFailed(null);
              setRetryRefused(null);
            }
            if (ask !== asked.current) return;
            setSettled({
              key,
              answer: {
                rank: new Map(found.cards.map((c, place) => [c.id, place])),
                reasons: new Map(found.cards.map((c) => [c.id, c.reasons])),
              },
              error: null,
              embeddingNotice:
                found.filtered &&
                (found.filtered.not_yet_embedded === null ||
                  (found.filtered.not_yet_embedded ?? 0) > 0 ||
                  found.filtered.not_embedded.length > 0)
                  ? {
                      said:
                        found.filtered.not_yet_embedded === null
                          ? "Meaning search readiness is unavailable."
                          : `${found.filtered.not_yet_embedded ?? found.filtered.not_embedded.length} ${(found.filtered.not_yet_embedded ?? found.filtered.not_embedded.length) === 1 ? "item" : "items"} not yet searchable by meaning.`,
                      detail: [
                        found.filtered.embedding_status ??
                          "Saved items remain available by keyword. Meaning search preparation is pending.",
                        ...(found.filtered.embedded_now > 0
                          ? [
                              `${found.filtered.embedded_now} items prepared during this search.`,
                            ]
                          : []),
                        ...(found.filtered.not_embedded.length > 0
                          ? [
                              "Items without a current meaning-search vector:",
                              ...found.filtered.not_embedded,
                            ]
                          : []),
                      ].join("\n"),
                    }
                  : null,
            });
          },
          (err: unknown) => {
            // Meaning was turned off since the offer was read: read it
            // again, so the board stops asking for it.
            const kind = boardSearchRefusal(err)?.kind;
            if (kind === "embeddings_off") readOffer();
            if (ask !== asked.current) return;
            const said = boardSearchFailure(err);
            // Getting ready is no failure: said apart, and asked again. Not
            // getting ready is said apart too, with a way to try again. Any
            // other refusal answers whether it is ready: it is not getting
            // ready now, so that goes, and with it the asking again.
            const ready = kind === "getting_ready";
            const notReady = kind === "index_failed";
            if (ready) {
              setReadying(said.said);
              setFailed(null);
            } else {
              setReadying(null);
            }
            if (notReady) setFailed(said);
            setSettled({
              key,
              answer: NO_ANSWER,
              embeddingNotice: null,
              error: ready || notReady ? null : said,
            });
          },
        );
    }, SEARCH_PAUSE_MS);
    return () => clearTimeout(timer);
  }, [client, key, words, asking, reads, offered, readOffer, tries]);

  const current = key !== "" && settled?.key === key ? settled : null;
  const meaningAsked = asking !== "keyword" && key !== "";
  const notReady = retryRefused ?? failed;
  const meaningFailed = notReady !== null && meaningAsked ? notReady : null;
  // Never beside a failure: what failed is what is true until an answer.
  const gettingReady =
    readying !== null && meaningAsked && meaningFailed === null
      ? readying
      : null;

  // Said as getting ready at once, so the person sees the try start; the
  // search is asked again, and the host's answer says how the try went. A
  // refused try is no try: getting ready goes, and the refusal is said.
  const retryMeaning = useCallback(() => {
    setFailed(null);
    setRetryRefused(null);
    setReadying(GETTING_READY_WORDS);
    client.boardSearchRetry().then(
      () => setTries((t) => t + 1),
      (err: unknown) => {
        setReadying(null);
        setRetryRefused(boardSearchWords(err));
      },
    );
  }, [client]);

  // Asked again a while after each answer that says it is still getting
  // ready, so the words go by themselves once it is. A failed search clears
  // getting ready, so it is never asked again by itself: each search by
  // meaning asks the model, and one that failed is asked again only when the
  // person types or tries again.
  useEffect(() => {
    if (gettingReady === null || current === null) return;
    const timer = setTimeout(
      () => setTries((t) => t + 1),
      GETTING_READY_RETRY_MS,
    );
    return () => clearTimeout(timer);
  }, [gettingReady, current]);

  return {
    answer: current?.answer ?? null,
    modes,
    searching: key !== "" && current === null,
    error: current?.error ?? null,
    gettingReady,
    meaningFailed,
    embeddingNotice: current?.embeddingNotice ?? null,
    retryMeaning,
  };
}

/** One answered search: what it was for and what it said. */
interface Settled {
  key: string;
  embeddingNotice: PlainWords | null;
  answer: SearchAnswer;
  error: PlainWords | null;
}
