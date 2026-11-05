/**
 * Public entry for the typed Hylla FE client seam. Import from
 * `@/lib/hylla` — never reach into `client`/`transport`/`types` directly, so
 * the wire surface has ONE audited boundary.
 */

export {
  alreadySavedAs,
  attachmentTrustOf,
  type BoardArchiveChange,
  type BoardArchiveSettings,
  changedElsewhere,
  createHyllaClient,
  type HyllaClient,
} from "./client";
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
