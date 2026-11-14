/**
 * Wire types for the `[[` link picker — a TS mirror of
 * `hylla_fe_api::links`. `types.ts` re-exports them.
 */
import type { KanbanLinkedEntry } from "./types";

/** The one kind the `[[` picker shows — `hylla_fe_api::links::LinkMode`. */
export type LinkMode = "file" | "card" | "comment";

/** One page the `[[` picker asks for — `hylla_fe_api::links::LinkCandidatesRequest`. */
export interface LinkCandidatesRequest {
  mode: LinkMode;
  /** In comment mode, the card whose comments are offered. */
  in_card?: string;
  /** The card being written on; absent while a new card is written. */
  card_id?: string;
  /** The column a new card is being made in. */
  column?: string;
  /** Only cards in this column; absent for every column. */
  in_column?: string;
  /** Archived cards the person may see, too; absent is `false`. */
  archived?: boolean;
  query: string;
  cursor?: number;
  limit: number;
}

/** One thing the picker may link — `hylla_fe_api::links::LinkCandidate`. */
export type LinkCandidate =
  | { kind: "file"; path: string; relative: string }
  | {
      kind: "card";
      id: string;
      title: string;
      column: string;
      archived?: boolean;
    }
  | {
      kind: "comment";
      id: string;
      /** The card it is on. */
      card_id: string;
      entry: KanbanLinkedEntry;
      author: string;
      first_line: string;
    };

/**
 * One page of candidates in one mode — `hylla_fe_api::links::LinkCandidates`.
 * Every item is of the mode's kind.
 */
export interface LinkCandidates {
  mode: LinkMode;
  items: LinkCandidate[];
  start: number;
  /** How many match in all. */
  total: number;
  /** Where the next page starts; absent on the last. */
  next?: number;
  project?: string;
}
