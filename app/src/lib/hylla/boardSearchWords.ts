/**
 * A refused board search, or a refused change to how the board is searched,
 * in the person's words. The desktop sends its typed refusal: its own words,
 * which agents and the MCP read, and its kind and field beside them, which
 * this reads. Words for a kind this does not know are the desktop's own.
 */

import { HyllaClientError } from "./transport";

/** Where search by meaning is turned on and off. */
export const MEANING_SETTING_PLACE = "Settings › General › Board";

/** What the person is told while search by meaning gets ready. */
export const GETTING_READY_WORDS =
  "Search by meaning is getting ready. Search by words until it is.";

/** Mirror of `hylla_fe_api::board_search::BoardSearchRefusalKind`. */
export type BoardSearchRefusalKind =
  | "embeddings_off"
  | "setting"
  | "models_not_wired"
  | "getting_ready"
  | "index_failed"
  | "model"
  | "other";

/** A refusal as the desktop typed it. */
export interface BoardSearchRefusal {
  kind: BoardSearchRefusalKind;
  /** The setting field at fault, for a `setting` refusal. */
  field: string | null;
  /** Why search by meaning could not get ready, for `index_failed`. */
  reason: string | null;
  /** The desktop's own words. */
  words: string;
}

const KINDS: readonly string[] = [
  "embeddings_off",
  "setting",
  "models_not_wired",
  "getting_ready",
  "index_failed",
  "model",
  "other",
];

/** The typed refusal `err` carries, or `null` when it carries none. */
export function boardSearchRefusal(err: unknown): BoardSearchRefusal | null {
  if (!(err instanceof HyllaClientError) || err.body === undefined) return null;
  const { refusal, field, reason } = err.body;
  if (typeof refusal !== "string" || !KINDS.includes(refusal)) return null;
  return {
    kind: refusal as BoardSearchRefusalKind,
    field: typeof field === "string" ? field : null,
    reason: typeof reason === "string" ? reason : null,
    words: err.body.error,
  };
}

/** What the person is told, and the desktop's words when they add to it. */
export interface PlainWords {
  said: string;
  detail: string | null;
}

/**
 * The plain words for each setting field a refusal can name. Each says what
 * to do, which holds whether the value was missing or wrong.
 */
const FIELD_WORDS: Readonly<Record<string, string>> = {
  embedding_model: "Choose a meaning model first.",
  similarity_threshold: "Set Closeness needed to a number from -1 to 1.",
  keyword_weight:
    "The word and meaning weights must each be from 0 to 1, and not both 0.",
  vector_weight:
    "The word and meaning weights must each be from 0 to 1, and not both 0.",
};

function hostWords(err: unknown): string {
  const said = err instanceof Error ? err.message : String(err);
  return said.charAt(0).toUpperCase() + said.slice(1);
}

/** `err`, from a board search or its setting, in the person's words. */
export function boardSearchWords(err: unknown): PlainWords {
  const refusal = boardSearchRefusal(err);
  switch (refusal?.kind) {
    case "embeddings_off":
      return {
        said: `Search by meaning is off. Turn it on in ${MEANING_SETTING_PLACE}, or search by words.`,
        detail: null,
      };
    case "setting": {
      const said =
        refusal.field === null ? undefined : FIELD_WORDS[refusal.field];
      return said === undefined
        ? { said: hostWords(refusal.words), detail: null }
        : { said, detail: null };
    }
    case "models_not_wired":
      return {
        said: "Hylla started without its model settings. Restart Hylla, then try again.",
        detail: null,
      };
    case "getting_ready":
      return { said: GETTING_READY_WORDS, detail: null };
    case "index_failed":
      return {
        said: "Search by meaning could not get ready. Try again, or search by words.",
        detail: hostWords(refusal.reason ?? refusal.words),
      };
    case "model":
      return {
        said: "That meaning model can't be used. Check it under Settings › Models.",
        detail: hostWords(refusal.words),
      };
    default:
      return { said: hostWords(err), detail: null };
  }
}
