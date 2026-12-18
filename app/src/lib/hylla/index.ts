/**
 * Public entry for the typed Hylla FE client seam. Import from
 * `@/lib/hylla` — never reach into `client`/`transport`/`types` directly, so
 * the wire surface has ONE audited boundary.
 */

export {
  alreadySavedAs,
  attachmentTrustOf,
  changedElsewhere,
  createHyllaClient,
  GRAPH_VIEW_LIMIT_MS,
  type HyllaClient,
} from "./client";
export type * from "./codeFlow";
export type {
  CompactView,
  GraphSource,
  GraphViewEdgeType,
} from "./compactGraph";
export { historyApart, isBoardChange } from "./history";
export {
  DEFAULT_FE_API_URL,
  HyllaClientError,
  type HyllaClientErrorKind,
  isTauriRuntime,
  resolveFeApiUrl,
  type Transport,
  type WireErrorBody,
} from "./transport";
export type * from "./types";
