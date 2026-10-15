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
  | "failed"
  | "other";

/** Mirror of `hylla_work::IndexFailCause`. */
export type IndexFailCause =
  | "read_only"
  | "disk_full"
  | "cannot_open"
  | "damaged"
  | "disk"
  | "model"
  | "other";

/** A refusal as the desktop typed it. */
export interface BoardSearchRefusal {
  kind: BoardSearchRefusalKind;
  /** The setting field at fault, for a `setting` refusal. */
  field: string | null;
  /** Why search by meaning could not get ready, for `index_failed`. */
  reason: string | null;
  /** What kind of failure that was, for `index_failed` and `failed`. */
  cause: IndexFailCause | null;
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
  "failed",
  "other",
];

/**
 * Why search by meaning could not get ready, in plain words, for each kind
 * of failure the desktop names. Each says what is wrong, never how the
 * storage put it.
 */
export const INDEX_FAIL_WORDS: Readonly<Record<IndexFailCause, string>> = {
  read_only: "Hylla is not allowed to change the board's file.",
  disk_full: "The disk is full.",
  cannot_open: "Hylla could not open the board's file.",
  damaged: "The board's file is damaged.",
  disk: "Reading or writing the disk failed.",
  model: "The meaning model could not be used.",
  other: "Something went wrong while getting it ready.",
};

/**
 * Why a search failed, in plain words, for each kind of failure the desktop
 * names. The provider's or the storage's own words stay under "More".
 */
export const SEARCH_FAIL_WORDS: Readonly<Record<IndexFailCause, string>> = {
  ...INDEX_FAIL_WORDS,
  model: "The meaning model did not answer, or could not be used.",
  other: "Something went wrong while searching.",
};

/** What the person is told when a search failed on the host. */
export const SEARCH_FAILED_WORDS =
  "The search could not finish. Cards that hold your words still show.";

function isCause(value: unknown): value is IndexFailCause {
  return (
    typeof value === "string" && Object.keys(INDEX_FAIL_WORDS).includes(value)
  );
}

/** The typed refusal `err` carries, or `null` when it carries none. */
export function boardSearchRefusal(err: unknown): BoardSearchRefusal | null {
  if (!(err instanceof HyllaClientError) || err.body === undefined) return null;
  const { refusal, field, reason, cause } = err.body;
  if (typeof refusal !== "string" || !KINDS.includes(refusal)) return null;
  return {
    kind: refusal as BoardSearchRefusalKind,
    field: typeof field === "string" ? field : null,
    reason: typeof reason === "string" ? reason : null,
    cause: isCause(cause) ? cause : null,
    words: err.body.error,
  };
}

/** What the person is told, and the desktop's words when they add to it. */
export interface PlainWords {
  said: string;
  /** Why, in plain words, when the desktop said what kind of fault it was. */
  why?: string | null;
  /** The desktop's own words, shown only when asked for. */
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
        why: INDEX_FAIL_WORDS[refusal.cause ?? "other"],
        detail: hostWords(refusal.reason ?? refusal.words),
      };
    case "model":
      return {
        said: "That meaning model can't be used. Check it under Settings › Models.",
        detail: hostWords(refusal.words),
      };
    case "failed":
      return {
        said: SEARCH_FAILED_WORDS,
        why: SEARCH_FAIL_WORDS[refusal.cause ?? "other"],
        detail: hostWords(refusal.words),
      };
    default:
      return { said: hostWords(err), detail: null };
  }
}

/**
 * A failed board search in the person's words: as {@link boardSearchWords},
 * but a failure the desktop gave no kind for is said plainly too, with its
 * own words kept for whoever asks for them.
 */
export function boardSearchFailure(err: unknown): PlainWords {
  const kind = boardSearchRefusal(err)?.kind;
  return kind !== undefined && kind !== "other"
    ? boardSearchWords(err)
    : { said: SEARCH_FAILED_WORDS, detail: hostWords(err) };
}
