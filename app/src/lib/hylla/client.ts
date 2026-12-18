/**
 * The Hylla FE client: ONE typed surface over the {@link Transport} dual leg.
 * Every method presents the identical signature whether it lands on Tauri
 * `invoke` (desktop shell) or HTTP (devserver) — the ONLY per-method difference
 * is how the request is shaped for each wire (Tauri named-arg objects vs the
 * devserver's GET-query-flattened / POST-body routes), kept as a two-line
 * branch inside each method rather than a duplicated class (guarantees the two
 * legs can never drift in signature). Names/shapes mirror `hylla_fe_api::FeApi`
 * + the `hylla_*` Tauri commands in `app/src-tauri/src/hylla.rs`.
 */

import { boardUsesPhoneLink } from "@/mobile/ipc/routes";
import type {
  DeleteAnswer,
  Generation,
  Purged,
  RecoveryLoaded,
  StoreRecord,
  WriteAnswer,
} from "../deviceDrafts";
import { type WatchedCardRead, watchedCardRead } from "./cardRead";
import type { CodeFlow, CodeFlowQuery } from "./codeFlow";
import {
  CompactGraphReader,
  type GraphReadTiming,
  type GraphSource,
  graphMark,
} from "./compactGraph";
import { archivedApart, boardApart, changesApart } from "./history";
import {
  DEFAULT_FE_API_URL,
  HTTP_BODY_TIMEOUT_MS,
  HTTP_TIMEOUT_MS,
  HyllaClientError,
  httpBytes,
  httpPostBytes,
  httpRequest,
  isTauriRuntime,
  resolveFeApiUrl,
  type Transport,
  tauriInvoke,
  tauriInvokeRaw,
  watchedTauriCall,
  watchedTauriInvoke,
} from "./transport";
import type {
  ArtifactRef,
  ArtifactSummary,
  AttachmentPlace,
  AttachmentTrust,
  BoardColumnRequest,
  BoardDeliverySettings,
  BoardSearchAnswer,
  BoardSearchRequest,
  BoardSearchSettings,
  BoardSyncDecl,
  BoardTagRequest,
  CardAnswerOutcome,
  CardChangeOutcome,
  CardDecision,
  CardDeleteOutcome,
  CardMoveOutcome,
  CardWriteOutcome,
  ConceptAnalogyPolicy,
  ConfidenceTier,
  DraftClearOutcome,
  DraftSaveOutcome,
  DraftTarget,
  Edge,
  EdgeFamily,
  EnrichmentCoverage,
  EnrichmentStatus,
  FileTrustRow,
  GraphHead,
  GraphStats,
  GraphStep,
  GraphStepQuery,
  GraphView,
  GraphViewEdge,
  GraphViewQuery,
  HarnessAuthMode,
  HarnessOutputMode,
  HarnessProfile,
  Node as HyllaNode,
  IngestChoices,
  IngestRequest,
  IngestSummary,
  IngestTypeDefaultRequest,
  KanbanArchivedPage,
  KanbanAttachment,
  KanbanBoard,
  KanbanBoardChanges,
  KanbanBoardGraph,
  KanbanBoardMark,
  KanbanBoardSinceRequest,
  KanbanCardGraph,
  KanbanCardRead,
  KanbanCardVersion,
  KanbanColumn,
  KanbanDraft,
  KanbanLinkRead,
  KanbanLinkStatus,
  LinkCandidates,
  LinkCandidatesRequest,
  LinkProbe,
  LinkRequest,
  MarkupCopySend,
  ModelSettingWire,
  NodeDetail,
  NodeId,
  NodeSource,
  OpenProject,
  PromptTemplate,
  ProviderSettingWire,
  SavedAttachment,
  Scope,
  SearchAnswer,
  SearchQuery,
  ShippedDifference,
  StorableTrustDecision,
  TrustDecision,
  TrustDecisionEnvelope,
  TrustedPath,
  TrustKind,
  TrustListing,
  TrustListWire,
  TrustRequest,
  TrustRowWire,
  WorkbenchLayout,
  WorkflowEventName,
  WorkflowEventPage,
  WorkflowStartOutcome,
  WorkflowStartRequest,
} from "./types";

/**
 * Flattens an `Option<Scope>` into the devserver's `{ artifact_id?, branch? }`
 * GET-query pair (`bin/devserver.rs` `ScopeParams`). Both `null` and `"Corpus"`
 * map to the empty pair — the HTTP GET contract cannot express `Corpus`
 * distinct from "no filter" (both-absent = whole-store/corpus there); the Tauri
 * leg keeps the real `Scope` instead, so no fidelity is lost on desktop.
 */
function scopeToQuery(scope: Scope | null): {
  artifact_id?: string;
  branch?: string;
} {
  if (scope === null || scope === "Corpus") return {};
  return {
    artifact_id: scope.Artifact.artifact_id,
    branch: scope.Artifact.branch,
  };
}

/**
 * Narrows a raw trust-decision wire token to {@link TrustDecision}, fail-loud on
 * anything else. WHY validate at the seam: both trust routes return
 * `{ decision: string }` — a widened/typo'd/new backend token would otherwise
 * be `as`-cast into a bogus union member and silently mis-drive the trust gate.
 * An unexpected token is a typed `decode` {@link HyllaClientError}, never coerced.
 */
function parseTrustDecision(raw: unknown): TrustDecision {
  if (raw === "trusted" || raw === "denied" || raw === "unknown") return raw;
  throw new HyllaClientError(
    "decode",
    `unexpected trust decision token ${JSON.stringify(raw)} (want "trusted"/"denied"/"unknown")`,
  );
}

/**
 * Narrows a trust-list row's decision to {@link StorableTrustDecision}: a stored
 * row is NEVER `"unknown"` (the lookup-only sentinel), so that token in a list
 * response is a corrupt-row `decode` error, not a silently-tolerated value.
 */
function parseStorableDecision(raw: unknown): StorableTrustDecision {
  const decision = parseTrustDecision(raw);
  if (decision === "unknown") {
    throw new HyllaClientError(
      "decode",
      `trust list row carries non-storable "unknown" decision`,
    );
  }
  return decision;
}

/**
 * A list read that arrives as anything but an array is a typed `decode` error.
 * `httpRequest` maps an empty body to `null`, and an IPC bridge can answer
 * `null` for a command it does not know, so without this the caller's first
 * `.find` is a bare TypeError naming nothing.
 */
function expectList<T>(what: string, raw: unknown): T[] {
  if (Array.isArray(raw)) return raw as T[];
  throw new HyllaClientError(
    "decode",
    `${what} came back as ${JSON.stringify(raw) ?? String(raw)}, not a list`,
  );
}

/**
 * A board search answer must carry its cards and modes as lists. An IPC
 * bridge can answer `null` for a command it does not know, which would
 * otherwise surface as a TypeError naming nothing.
 */
function parseBoardSearchAnswer(raw: unknown): BoardSearchAnswer {
  const answer = raw as Partial<BoardSearchAnswer> | null;
  expectList("the board search's cards", answer?.cards);
  expectList("the board search's modes", answer?.modes);
  return raw as BoardSearchAnswer;
}

/**
 * `board.sync` must carry both of its counts as whole numbers above 0. An
 * answer without them (an IPC bridge answering `null` for a command it does
 * not know) is a typed `decode` error the board views report, never a
 * TypeError thrown inside a timer.
 */
function parseBoardSyncDecl(raw: unknown): BoardSyncDecl {
  const decl = raw as Partial<BoardSyncDecl> | null;
  const count = (n: unknown) => Number.isSafeInteger(n) && (n as number) > 0;
  if (
    !count(decl?.mark_poll_ms) ||
    !count(decl?.archived_page_bytes) ||
    !count(decl?.comment_timeout_ms) ||
    (decl?.comment_timeout_ms as number) > 2_147_483_647
  ) {
    throw new HyllaClientError(
      "decode",
      `board.sync came back as ${JSON.stringify(raw) ?? String(raw)}, not positive {mark_poll_ms, archived_page_bytes, comment_timeout_ms} with comment_timeout_ms in the timer range`,
    );
  }
  return raw as BoardSyncDecl;
}

/**
 * One part of a new attachment, in bytes. A frame on the phone's link holds
 * 4 MiB (`rpc-vectors.json`), which this leaves room under for the part's
 * header and framing; the desktop's own window sends the same parts, so the
 * two never take different paths.
 */
export const SAVE_PART_BYTES = 2 * 1024 * 1024;

/** The header naming which file a part belongs to; mirror of the desktop's. */
export const SAVE_PART_HEADER = "x-hylla-part";

/**
 * How long one part may take. A part crosses the phone's link and is written
 * to disk when it completes the file, which can outlast a read's deadline.
 */
const SAVE_PART_TIMEOUT_MS = 60_000;

/** What one part of a new attachment did, as both backends send it. */
export type UploadStepWire =
  | { state: "receiving"; received: number }
  | { state: "saved"; saved: SavedAttachment };

/**
 * What one part's answer means once `sent` bytes of `name` have gone: the
 * saved file, or `undefined` while the desktop holds exactly what was sent.
 * Holding anything else is a typed `decode` error, so a lost or doubled
 * part never passes for a saved file.
 */
export function partLanded(
  step: UploadStepWire,
  sent: number,
  name: string,
): SavedAttachment | undefined {
  if (step.state === "saved") return step.saved;
  if (step.received !== sent) {
    throw new HyllaClientError(
      "decode",
      `the desktop holds ${step.received} bytes of ${name}, not the ${sent} sent`,
    );
  }
  return undefined;
}

/** An id for one file being sent: letters, digits and dashes, as the desktop takes. */
function uploadId(): string {
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * `value` as JSON in ASCII alone: a header cannot carry other characters,
 * and a file or folder name often holds them. JSON's own `\u` escapes keep
 * the text exactly what the desktop parses back.
 */
export function asciiJson(value: unknown): string {
  return JSON.stringify(value).replace(
    /[\u007f-￿]/g,
    (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
  );
}

/**
 * Whether `e` says the row a write named as read is no longer the stored
 * one, so nothing was written. Branches on the backend's field, never its
 * words.
 */
export function changedElsewhere(e: unknown): boolean {
  return e instanceof HyllaClientError && e.body?.changed_elsewhere === true;
}

/**
 * The node a write's key already holds, when `e` refuses the write for that
 * reason; otherwise `null`. A refusal that names no node is not this one: a
 * caller cannot treat what it cannot point at as saved. Branches on the
 * backend's fields, never its words.
 */
export function alreadySavedAs(e: unknown): string | null {
  if (!(e instanceof HyllaClientError)) return null;
  if (e.body?.already_saved !== true) return null;
  const nodeId = e.body.node_id;
  return typeof nodeId === "string" ? nodeId : null;
}

/**
 * Runs `call`, and puts a refusal in the backend's own short words: the
 * HTTP leg otherwise reads its status and the whole body as the message.
 */
async function refusedInWords<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (e) {
    if (e instanceof HyllaClientError && e.body !== undefined) {
      throw new HyllaClientError(e.kind, e.body.error, {
        status: e.status,
        cause: e,
        body: e.body,
      });
    }
    throw e;
  }
}

/** The attachment size limit as both backends send it. */
interface AttachmentLimitsWire {
  max_bytes: number;
}

/** A positive whole byte count, fail-loud on anything else. */
function parseMaxBytes(wire: AttachmentLimitsWire): number {
  const n = wire?.max_bytes;
  if (typeof n === "number" && Number.isSafeInteger(n) && n > 0) return n;
  throw new HyllaClientError(
    "decode",
    `attachment limit came back as ${JSON.stringify(wire)}, not a positive whole number of bytes`,
  );
}

/** How long a session stays in the recipient picker, as both backends send it. */
interface BoardSessionsWire {
  shown_days: number;
}

/** A whole number of days, one or more, fail-loud on anything else. */
function parseShownDays(wire: BoardSessionsWire): number {
  const n = wire?.shown_days;
  if (typeof n === "number" && Number.isSafeInteger(n) && n > 0) return n;
  throw new HyllaClientError(
    "decode",
    `session window came back as ${JSON.stringify(wire)}, not a whole number of days, one or more`,
  );
}

/**
 * `raw` as an {@link AttachmentTrust}, or `undefined` when it is not one. Read
 * off a refusal as well as off an answer, so a refusal with no such object is
 * simply another kind of refusal.
 */
export function attachmentTrustOf(raw: unknown): AttachmentTrust | undefined {
  if (typeof raw !== "object" || raw === null) return undefined;
  const t = raw as Record<string, unknown>;
  const text = (k: string) => typeof t[k] === "string";
  const state = t.state;
  if (
    (state === "trusted" ||
      state === "denied" ||
      state === "changed" ||
      state === "unknown") &&
    [
      "attachment_id",
      "file_name",
      "path",
      "media_type",
      "sha256",
      "attached_by",
      "attached_to",
    ].every(text) &&
    typeof t.size === "number" &&
    (t.card_title === undefined || typeof t.card_title === "string") &&
    (t.commit === undefined || typeof t.commit === "string")
  ) {
    return raw as AttachmentTrust;
  }
  return undefined;
}

/** Whether `raw` is one of the states {@link KanbanLinkStatus} can say. */
function isLinkChanged(raw: unknown): boolean {
  if (typeof raw !== "object" || raw === null) return false;
  const c = raw as Record<string, unknown>;
  switch (c.state) {
    case "unchanged":
    case "edited":
    case "gone":
    case "not_tracked":
      return true;
    case "unknown":
      return c.reason === "branch_gone" || c.reason === "repo_unreadable";
    default:
      return false;
  }
}

/** `raw` as a {@link KanbanLinkStatus}, or `undefined` when it is not one. */
export function linkStatusOf(raw: unknown): KanbanLinkStatus | undefined {
  if (typeof raw !== "object" || raw === null) return undefined;
  const files = (raw as { files?: unknown }).files;
  if (!Array.isArray(files)) return undefined;
  const ok = files.every((f: unknown) => {
    if (typeof f !== "object" || f === null) return false;
    const r = f as Record<string, unknown>;
    return (
      typeof r.attachment_id === "string" &&
      typeof r.trust_required === "boolean" &&
      (r.changed === undefined || isLinkChanged(r.changed))
    );
  });
  return ok ? (raw as KanbanLinkStatus) : undefined;
}

const REVISION_REASONS = new Set([
  "not_in_repo",
  "repo_missing",
  "not_a_git_repo",
  "shallow",
  "lfs_pointer",
  "unreadable",
]);

/** Whether `raw` carries the attachment fields a link's read names its file by. */
function isAttachmentShape(raw: unknown): boolean {
  if (typeof raw !== "object" || raw === null) return false;
  const a = raw as Record<string, unknown>;
  return (
    typeof a.attachment_id === "string" &&
    typeof a.file_name === "string" &&
    typeof a.size === "number" &&
    typeof a.media_type === "string"
  );
}

/** `raw` as a {@link KanbanLinkRead}, or `undefined` when it is not one. */
export function linkReadOf(raw: unknown): KanbanLinkRead | undefined {
  if (typeof raw !== "object" || raw === null) return undefined;
  const r = raw as Record<string, unknown>;
  const optionalText = (k: string) =>
    r[k] === undefined || typeof r[k] === "string";
  switch (r.outcome) {
    case "pinned":
      return isAttachmentShape(r.attachment) &&
        isLinkChanged(r.changed) &&
        typeof r.lines === "number" &&
        optionalText("commit") &&
        optionalText("branch")
        ? (raw as KanbanLinkRead)
        : undefined;
    case "revision_unavailable":
      return isAttachmentShape(r.attachment) &&
        typeof r.commit === "string" &&
        typeof r.reason === "string" &&
        REVISION_REASONS.has(r.reason) &&
        typeof r.detail === "string"
        ? (raw as KanbanLinkRead)
        : undefined;
    case "content_changed":
      return isAttachmentShape(r.attachment)
        ? (raw as KanbanLinkRead)
        : undefined;
    case "content_gone":
      return isAttachmentShape(r.attachment) && typeof r.reason === "string"
        ? (raw as KanbanLinkRead)
        : undefined;
    case "trust_required":
      return attachmentTrustOf(r.trust) === undefined
        ? undefined
        : (raw as KanbanLinkRead);
    default:
      return undefined;
  }
}

/** Narrows a raw trust-kind wire token to {@link TrustKind}, fail-loud on else. */
function parseTrustKind(raw: unknown): TrustKind {
  if (raw === "dir" || raw === "repo") return raw;
  throw new HyllaClientError(
    "decode",
    `unexpected trust kind token ${JSON.stringify(raw)} (want "dir"/"repo")`,
  );
}

/**
 * Normalizes a devserver `TrustRow` (Unix-seconds `decided_at`) into the canonical
 * {@link TrustedPath}, validating both classification tokens fail-loud.
 */
function rowFromDevserver(r: TrustRowWire): TrustedPath {
  return {
    path: r.path,
    kind: parseTrustKind(r.kind),
    decision: parseStorableDecision(r.decision),
    decided_at: r.decided_at,
  };
}

/** Narrows a raw `edge_family` wire token fail-loud (never `as`-cast). */
function parseEdgeFamily(raw: unknown): EdgeFamily {
  if (raw === "contains" || raw === "depends_on" || raw === "defines_value_of")
    return raw;
  throw new HyllaClientError(
    "decode",
    `unexpected edge_family ${JSON.stringify(raw)} (want "contains"/"depends_on"/"defines_value_of")`,
  );
}

/** Narrows a raw `confidence_tier` wire token fail-loud (never `as`-cast). */
function parseConfidenceTier(raw: unknown): ConfidenceTier {
  if (raw === "EXTRACTED" || raw === "INFERRED" || raw === "AMBIGUOUS")
    return raw;
  throw new HyllaClientError(
    "decode",
    `unexpected confidence_tier ${JSON.stringify(raw)} (want "EXTRACTED"/"INFERRED"/"AMBIGUOUS")`,
  );
}

/** Narrows a raw enrichment `status` wire token fail-loud (never `as`-cast). */
function parseEnrichmentStatus(raw: unknown): EnrichmentStatus {
  if (raw === "enriched" || raw === "enrichment_ineligible") return raw;
  throw new HyllaClientError(
    "decode",
    `unexpected enrichment status ${JSON.stringify(raw)} (want "enriched"/"enrichment_ineligible")`,
  );
}

/**
 * Narrows a raw externally-tagged {@link Scope} fail-loud. WHY the same
 * instrument as the token narrowers reaches it: external tagging puts the
 * VARIANT NAME in the object KEY, so a widened Rust variant arrives as an
 * unknown one-key object — invisible to a `"Artifact" in raw` presence test,
 * caught by validating the TAG itself. A new unit variant is a bare string that
 * is not `"Corpus"`, which is the ordinary token case.
 */
function parseScope(raw: unknown): Scope {
  if (raw === "Corpus") return raw;
  if (typeof raw === "object" && raw !== null && !Array.isArray(raw)) {
    const tags = Object.keys(raw);
    const ref = (raw as { Artifact?: unknown }).Artifact;
    if (
      tags.length === 1 &&
      tags[0] === "Artifact" &&
      typeof ref === "object" &&
      ref !== null &&
      typeof (ref as ArtifactRef).artifact_id === "string" &&
      typeof (ref as ArtifactRef).branch === "string"
    ) {
      return { Artifact: ref as ArtifactRef };
    }
  }
  throw new HyllaClientError(
    "decode",
    `unexpected scope ${JSON.stringify(raw)} (want "Corpus" or {"Artifact":{artifact_id,branch}})`,
  );
}

/** Re-validates a slim `graph_view` edge, narrowing its family fail-loud. */
function parseGraphViewEdge(raw: GraphViewEdge): GraphViewEdge {
  return { ...raw, edge_family: parseEdgeFamily(raw.edge_family) };
}

/** Re-validates a full edge, narrowing family, tier and scope fail-loud. */
function parseEdge(raw: Edge): Edge {
  return {
    ...raw,
    edge_family: parseEdgeFamily(raw.edge_family),
    confidence_tier: parseConfidenceTier(raw.confidence_tier),
    scope: parseScope(raw.scope),
  };
}

/** Re-validates a full node, narrowing its scope and enrichment status. */
function parseNode(raw: HyllaNode): HyllaNode {
  return {
    ...raw,
    core: { ...raw.core, scope: parseScope(raw.core.scope) },
    enrichment:
      raw.enrichment === null
        ? null
        : {
            ...raw.enrichment,
            status: parseEnrichmentStatus(raw.enrichment.status),
          },
  };
}

/** Narrows a raw harness `output_mode` token fail-loud (never `as`-cast). */
function parseOutputMode(raw: unknown): HarnessOutputMode {
  if (raw === "json" || raw === "jsonl" || raw === "text") return raw;
  throw new HyllaClientError(
    "decode",
    `unexpected harness output_mode ${JSON.stringify(raw)} (want "json"/"jsonl"/"text")`,
  );
}

/** Narrows a raw harness `api_auth_mode` token fail-loud (never `as`-cast). */
function parseAuthMode(raw: unknown): HarnessAuthMode {
  if (raw === "subscription" || raw === "api_key" || raw === "none") return raw;
  throw new HyllaClientError(
    "decode",
    `unexpected harness api_auth_mode ${JSON.stringify(raw)} (want "subscription"/"api_key"/"none")`,
  );
}

/**
 * Re-validates a wire harness row into a {@link HarnessProfile}, narrowing both
 * enum tokens fail-loud. WHY at the seam: a widened/typo'd backend token would
 * otherwise be trusted straight into a bogus union member and mis-drive the
 * profile form — an unexpected token is a typed `decode` error, never coerced.
 */
function parseHarnessProfile(raw: HarnessProfile): HarnessProfile {
  // A row missing its names would be re-saved without them, and the write
  // refuses that; catching it here names the read that caused it.
  const names: unknown = raw.env_names;
  if (!Array.isArray(names) || names.some((n) => typeof n !== "string"))
    throw new HyllaClientError(
      "decode",
      `harness ${JSON.stringify(raw.name)} carries no env_names string list`,
    );
  return {
    ...raw,
    output_mode: parseOutputMode(raw.output_mode),
    api_auth_mode: parseAuthMode(raw.api_auth_mode),
  };
}

/**
 * Narrows a raw workflow-event `name` fail-loud (never `as`-cast).
 *
 * WHY a SHAPE check and not a membership check: the registry is OPEN,
 * so an unseeded name is legitimate and the seam cannot enumerate the
 * vocabulary — refusing one would refuse the user's own declaration. What it
 * CAN refuse is a name that is not a name: `null`, a number, or `""` would flow
 * into the run fold as a silent no-op and leave a run reading in-flight.
 */
function parseEventName(raw: unknown): WorkflowEventName {
  if (typeof raw === "string" && raw !== "") return raw;
  throw new HyllaClientError(
    "decode",
    `unexpected workflow event name ${JSON.stringify(raw)} (want a non-empty declared name)`,
  );
}

/** Re-validates every row's `name` on a drained event page. */
function parseWorkflowEventPage(raw: WorkflowEventPage): WorkflowEventPage {
  return {
    ...raw,
    items: raw.items.map((item) => ({
      ...item,
      name: parseEventName(item.name),
    })),
  };
}

/** A file decision list, fail-loud on any row that is not one. */
function parseFileTrustRows(rows: unknown): FileTrustRow[] {
  if (
    !Array.isArray(rows) ||
    !rows.every(
      (r) =>
        typeof r?.path === "string" &&
        (r.decision === "trusted" || r.decision === "denied") &&
        typeof r.decided_at === "number",
    )
  ) {
    throw new HyllaClientError(
      "decode",
      `file decisions came back as ${JSON.stringify(rows)}`,
    );
  }
  return rows as FileTrustRow[];
}

/** Whether a revoke removed a row, fail-loud on anything but true/false. */
function parseRemoved(what: string, removed: unknown): boolean {
  if (typeof removed !== "boolean") {
    throw new HyllaClientError(
      "decode",
      `${what} came back as ${JSON.stringify(removed)}, not true/false`,
    );
  }
  return removed;
}

/**
 * The checks the client runs on every answer a backend sends. A real backend
 * never sends the shapes they refuse, so their refusals are proven by
 * calling them on those shapes directly; what each backend does send is
 * proven against the real devserver and the real app.
 */
export const wireChecks = {
  trustDecision: parseTrustDecision,
  storableDecision: parseStorableDecision,
  list: expectList,
  graphViewEdge: parseGraphViewEdge,
  edge: parseEdge,
  node: parseNode,
  harnessProfile: parseHarnessProfile,
  workflowEventPage: parseWorkflowEventPage,
  fileTrustRows: parseFileTrustRows,
  removed: parseRemoved,
};

/**
 * The bytes of attachment `attachmentId`, `size` long, read in parts from
 * `offset` on by `read` until all are held. The phone's link carries one
 * frame per answer, so the desktop answers it in parts; the desktop's own
 * webview gets the whole file in one. An answer that ends short of `size`,
 * or runs past it, is a typed `decode` error.
 */
export async function readInParts(
  attachmentId: string,
  size: number,
  read: (offset: number) => Promise<ArrayBuffer>,
): Promise<ArrayBuffer> {
  const parts: Uint8Array[] = [];
  let held = 0;
  do {
    const part = new Uint8Array(await read(held));
    if (part.byteLength === 0) break;
    parts.push(part);
    held += part.byteLength;
  } while (held < size);
  if (held !== size) {
    throw new HyllaClientError(
      "decode",
      `attachment ${attachmentId} came back as ${held} bytes, not the ${size} recorded`,
    );
  }
  const whole = new Uint8Array(held);
  let at = 0;
  for (const part of parts) {
    whole.set(part, at);
    at += part.byteLength;
  }
  return whole.buffer;
}

/**
 * The FE-facing Hylla capability surface — the exact method set the graph UI,
 * search box, node inspector, ingest flow, trust modal, and settings screens
 * consume. Both `createHyllaClient` implementations satisfy this identically.
 */
export interface HyllaClient {
  /** Every artifact storage tracks, for the artifact picker. */
  listArtifacts(): Promise<ArtifactSummary[]>;
  /** Filtered, decl-level-by-default view of one scope's graph (+ optional concept groups). */
  graphView(query: GraphViewQuery): Promise<GraphView>;
  /**
   * {@link HyllaClient.graphView} with `settled`: it resolves, and never
   * rejects, when the read has ended or the transport has given it up (HTTP
   * at its own deadlines, the desktop's IPC at {@link GRAPH_VIEW_GIVE_UP_MS}).
   * On the desktop's IPC the answer's deadline stops the wait, never the
   * call, so a caller that must not start a second read waits for `settled`
   * and uses its late view.
   */
  graphViewWatched(query: GraphViewQuery): WatchedGraphView;
  /** What calls one node and what it calls, in the columns the core gives. */
  flowView(query: CodeFlowQuery): Promise<CodeFlow>;
  /** One typed, paged hop up or down from a set of nodes, read by the core. */
  graphStep(query: GraphStepQuery): Promise<GraphStep>;
  /** Search-first query (imports facet + qualified-id ranking). */
  search(query: SearchQuery): Promise<SearchAnswer>;
  /** One node's full detail (itself + every incoming/outgoing edge). */
  nodeDetail(scope: Scope, id: NodeId): Promise<NodeDetail>;
  /** Where one node's source is on this machine: its file and lines, or why none. */
  nodeSource(scope: Scope, id: NodeId): Promise<NodeSource>;
  /** Whole-scope (or whole-store when `null`) aggregate counts. */
  graphStats(scope: Scope | null): Promise<GraphStats>;
  /** Cheap O(1) live-growth poll marker (F1) — poll this, refetch view when it moves. */
  graphHead(scope: Scope | null): Promise<GraphHead>;
  /**
   * Runs a code-only ingest SYNCHRONOUSLY; resolves only once the batch has
   * landed. `waitMs` is the declared `ingest.wait` ({@link IngestChoices}),
   * required because an ingest outlasts a read's deadline.
   */
  ingestStart(request: IngestRequest, waitMs: number): Promise<IngestSummary>;
  /** Every artifact type and prompt set an ingest may declare. */
  ingestChoices(): Promise<IngestChoices>;
  /** Saves (or clears) the user's prompt set for one type. */
  ingestTypeDefaultSet(request: IngestTypeDefaultRequest): Promise<void>;
  /** Bottom-up summary coverage for one artifact's scope. */
  enrichmentCoverage(artifact: ArtifactRef): Promise<EnrichmentCoverage>;
  /**
   * Trust lookup for `path` (deepest-ancestor-wins) — `"unknown"` = no covering
   * row (refuse / ask). See {@link TrustKind} for the D2/T4a wire-shape caveat.
   */
  trustCheck(path: string): Promise<TrustDecision>;
  /**
   * Records a `"trusted"`/`"denied"` decision for `path` (upsert on canonical
   * path). `decision` is {@link StorableTrustDecision} — the `"unknown"` lookup
   * sentinel is rejected at COMPILE time, never sent to the write route.
   */
  trustSet(
    path: string,
    kind: TrustKind,
    decision: StorableTrustDecision,
  ): Promise<void>;
  /**
   * Lists trusted/denied paths, normalized to {@link TrustListing}. `limit`
   * bounds the result — honored natively on the Tauri leg; applied as a
   * client-side slice on the fully-drained devserver leg with `truncated` set
   * loud when it cuts rows (never a silent cap).
   */
  trustList(limit?: number): Promise<TrustListing>;
  /**
   * Removes the decision stored for exactly `path` — the owner's undo. `true`
   * when one existed; the path is back to no decision.
   */
  trustRevoke(path: string): Promise<boolean>;
  /** Paths a GDD leg refused that still wait on the owner's decision. */
  trustRequests(): Promise<TrustRequest[]>;
  /** Drops the request for `path` once answered; `true` when one was pending. */
  trustRequestClear(path: string): Promise<boolean>;
  /** Every harness profile, name-ordered + fully drained (both enum tokens re-validated). */
  harnessList(): Promise<HarnessProfile[]>;
  /**
   * Upserts a harness profile (upsert on `name`). Fail-loud backend guards:
   * zero `timeout_ms` / unknown enum token → typed error; `api_key_env_var`
   * carries only an env-var NAME, never a secret value. `argv`
   * ships as a JSON array on both legs — never joined to a string.
   */
  harnessUpsert(profile: HarnessProfile): Promise<void>;
  /** Deletes the profile called `name` (idempotent from the FE's view). */
  harnessDelete(name: string): Promise<void>;
  /** Every seeded row that differs from what this release ships, both sides. */
  shippedDifferences(): Promise<ShippedDifference[]>;
  /** Puts the shipped default back into row `id` (`<set>/<key>`). */
  shippedReset(id: string): Promise<void>;
  /**
   * EVERY group's prompt templates, `(prompt_group, node_type, action)`-ordered
   * + fully drained.
   *
   * Deliberately UN-SCOPED. Both backend legs accept a group filter and both are
   * tested there (`crates/hylla-fe-api/tests/it/prompt_group_http.rs`,
   * `app/src-tauri/src/settings_cmds.rs`), but the registry editor is the only
   * FE consumer and it enumerates the whole registry — a filter parameter here
   * would be a branch no caller takes and no test reaches.
   */
  promptList(): Promise<PromptTemplate[]>;
  /**
   * Upserts the template for `(prompt_group, node_type, action)` — the FULL
   * three-axis key. `template` round-trips byte-exact; there is NO
   * generic fallback on read, so an unregistered key stays a
   * fail-loud miss and one profile never borrows another profile's body.
   *
   * `promptGroup` leads because it is the axis a two-axis caller silently
   * dropped onto `default`, clobbering a row it was not looking at.
   */
  promptUpsert(
    promptGroup: string,
    nodeType: string,
    action: string,
    template: string,
  ): Promise<void>;
  /** Deletes `(prompt_group, node_type, action)` (idempotent from the FE's view). */
  promptDelete(
    promptGroup: string,
    nodeType: string,
    action: string,
  ): Promise<void>;
  /** Every stored per-algo model setting, `algo_id`-keyed + fully drained. */
  modelSettingsList(): Promise<ModelSettingWire[]>;
  /**
   * Upserts a per-algo model setting (upsert on `algo_id`). The backend
   * `validate(algo_id)` runs BEFORE the write — an out-of-domain effort/fallback
   * token, `<= 0` cap, or non-canonical `algo_id` fails loud (typed 4xx / IPC
   * Err) with NOTHING persisted; the detail rides through in the raised
   * {@link HyllaClientError}'s message, never swallowed.
   */
  modelSettingsUpsert(setting: ModelSettingWire): Promise<void>;
  /**
   * Atomically creates a per-algo model setting. Unlike
   * {@link modelSettingsUpsert}, an existing `algo_id` fails loud (HTTP 409 /
   * IPC Err) and preserves the original row byte-for-byte.
   */
  modelSettingsCreate(setting: ModelSettingWire): Promise<void>;
  /** Deletes the setting for `algoId` (idempotent from the FE's view). */
  modelSettingsDelete(algoId: string): Promise<void>;
  /**
   * The per-model concept-link thresholds and budget, or `null` when none is
   * declared (Hylla ships none).
   */
  conceptAnalogyPolicyGet(): Promise<ConceptAnalogyPolicy | null>;
  /**
   * Stores the whole thresholds row in place of `expected`, the row as this
   * caller read it (`null` for none). The backend refuses a score outside 0
   * to 1, a blank model id or a zero budget, and a row changed since
   * `expected` was read, and writes nothing; the refusal rides through in
   * the raised {@link HyllaClientError}'s message, and the second is told
   * apart by {@link changedElsewhere}. Answers the row as stored.
   */
  conceptAnalogyPolicySet(
    policy: ConceptAnalogyPolicy,
    expected: ConceptAnalogyPolicy | null,
  ): Promise<ConceptAnalogyPolicy>;
  /** Every declared provider endpoint, `provider_id`-keyed + fully drained. */
  providerSettingsList(): Promise<ProviderSettingWire[]>;
  /**
   * Declares a provider endpoint (upsert on `provider_id`). The backend
   * `validate(provider_id)` runs BEFORE the write, so a pasted key VALUE, a bad
   * endpoint, an unsupported auth mode or a non-positive bound fails loud with
   * NOTHING persisted; the detail rides through the raised
   * {@link HyllaClientError}'s message.
   */
  providerSettingsUpsert(setting: ProviderSettingWire): Promise<void>;
  /** Deletes the endpoint for `providerId` (idempotent from the FE's view). */
  providerSettingsDelete(providerId: string): Promise<void>;
  /**
   * Every box kept in this device's recovery store, and the asking page's
   * epoch (`hylla-recovery`). Rejects when the store cannot be read at all.
   */
  recoveryLoad(): Promise<RecoveryLoaded>;
  /** Keeps one box whole; answered once its words are on disk. */
  recoveryWrite(record: StoreRecord): Promise<WriteAnswer>;
  /** Removes a box's record if it still holds the words that were sent. */
  recoveryDelete(key: string, sent: Generation): Promise<DeleteAnswer>;
  /**
   * Removes every record that cannot be read, as the phone signs out. Only
   * the phone's app has this command; anywhere else it rejects.
   */
  recoveryRemoveUnreadable(): Promise<Purged>;
  /** The saved desktop layout; `null` when none is saved. A corrupt row rejects. */
  uiLayoutGet(): Promise<WorkbenchLayout | null>;
  /** Saves the layout whole; an invalid one rejects with nothing written. */
  uiLayoutSet(layout: WorkbenchLayout): Promise<void>;
  /** Forgets the saved layout; `true` when there was one. */
  uiLayoutReset(): Promise<boolean>;
  /**
   * Replays durable workflow events with `id > after` (or from the start when
   * `after` is omitted / `"0"`), optionally scoped to one `runId`, `id`-ordered
   * (== emission order). `limit` bounds the page and surfaces
   * {@link WorkflowEventPage.truncated} loud (no silent cap) — poll
   * with the last item's `id` as the next `after`. Precedent = `graphHead` (F1).
   */
  workflowEvents(opts?: {
    after?: string;
    runId?: string;
    limit?: number;
  }): Promise<WorkflowEventPage>;
  /**
   * The kanban board read from the work graph, columns from the declaration in
   * declared order.
   */
  kanbanBoard(): Promise<KanbanBoard>;
  /**
   * What a board reader polls instead of the board: it moves whenever
   * {@link kanbanBoard} would read differently, and costs two small reads.
   */
  kanbanBoardMark(): Promise<KanbanBoardMark>;
  /**
   * One card as the board shows it; both halves empty when it is not on the
   * board. The id of anything that is not a card is refused.
   */
  kanbanCard(cardId: string): Promise<KanbanCardRead>;
  /** {@link kanbanCard}, with when the call behind it ends either way. */
  kanbanCardWatched?(cardId: string): WatchedCardRead;
  /**
   * One card and the cards around it, as the person sees them now: the
   * core's card graph, carried as it is. `null` when no card the person sees
   * holds the id. The id of anything that is not a card is refused, as
   * {@link kanbanCard} refuses it.
   */
  kanbanCardGraph(cardId: string): Promise<KanbanCardGraph | null>;
  /**
   * Every card of the board the person sees now and the edges between them:
   * the core's board graph, carried as it is. Archived cards are taken in
   * only when `includeArchived` asks.
   */
  kanbanBoardGraph(includeArchived: boolean): Promise<KanbanBoardGraph>;
  /**
   * What changed on the board after the reader's `since`: the light list
   * (threads' texts left for {@link kanbanCard}), then only changes. An
   * answer with `since` 0 is the whole board, and replaces what was held.
   */
  kanbanBoardSince(
    request: KanbanBoardSinceRequest,
  ): Promise<KanbanBoardChanges>;
  /** One page of the Archived lane, read only when the lane is opened. */
  kanbanArchived(cursor: string | null): Promise<KanbanArchivedPage>;
  /** How a board view keeps up, as the desktop's `board.sync` declares it. */
  boardSyncSettings(): Promise<BoardSyncDecl>;
  /**
   * The declared columns in declared order, read from settings alone and
   * never from the board; `order` is always empty.
   */
  boardColumns(): Promise<KanbanColumn[]>;
  /**
   * The one board search the MCP runs too: words matched by keyword, or by
   * meaning while board embeddings are on, over every card's text and its
   * comments, questions and answers. `modes` says what this host offers now;
   * a mode it does not offer is refused naming the `board.search` setting.
   */
  boardSearch(request: BoardSearchRequest): Promise<BoardSearchAnswer>;
  /**
   * The person's "Try again" after search by meaning failed to get ready.
   * Resolves at once; the next search says how the try went.
   */
  boardSearchRetry(): Promise<void>;
  /** The declared `board.search` setting; `null` when none is declared. */
  boardSearchSettingsGet(): Promise<BoardSearchSettings | null>;
  boardDeliverySettingsGet(): Promise<BoardDeliverySettings | null>;
  boardDeliverySettingsSet(
    settings: BoardDeliverySettings,
  ): Promise<BoardDeliverySettings>;
  /**
   * Declares the `board.search` setting, resolving to the row read back.
   * Turning embeddings on checks the named model first; a refusal names the
   * field or the model, and nothing is written.
   */
  boardSearchSettingsSet(
    settings: BoardSearchSettings,
  ): Promise<BoardSearchSettings>;
  /**
   * One board attachment's bytes, by its id alone, size-checked against the
   * declared limit and verified against the hash recorded when it was
   * attached. `size` is the size recorded when it was attached, which the
   * verified bytes always match. Held in memory; nothing is written. A file
   * gone, changed or too large raises a {@link HyllaClientError} saying which.
   */
  attachmentRead(attachmentId: string, size: number): Promise<ArrayBuffer>;
  /**
   * What Hylla knows about one linked file, its path included, and whether
   * the person trusts it, by attachment id alone. The file is not touched.
   * Read before the file opens where every file opens.
   */
  attachmentTrust(attachmentId: string): Promise<AttachmentTrust>;
  /**
   * Records the person's answer to "trust this file?" for one linked file,
   * named by its attachment id. Resolves to the file's facts with its new
   * state. Call it only from a button a person pressed.
   */
  attachmentTrustSet(
    attachmentId: string,
    decision: "trusted" | "denied",
  ): Promise<AttachmentTrust>;
  /**
   * Whether each file linked on card `cardId` differs today from what its
   * link pinned, computed on the desktop at this ask. One ask covers the
   * whole card; a file not yet trusted is not read.
   */
  linkStatus(cardId: string): Promise<KanbanLinkStatus>;
  /**
   * What the file linked through attachment `attachmentId` reads as by its
   * pin: the commit or bytes it was pinned to, never today's file. Asks the
   * owner's trust first, and reads nothing until it is given. The bytes of a
   * pinned file then come through {@link attachmentRead}.
   */
  linkRead(attachmentId: string): Promise<KanbanLinkRead>;
  /**
   * One page of what the `[[` picker may offer, saying how many match in
   * all, so a page that holds fewer is never taken for all of them.
   */
  linkCandidates(request: LinkCandidatesRequest): Promise<LinkCandidates>;
  /**
   * What linking the desktop file `path` would pin, read by the line chooser
   * before lines are picked; nothing is written. A file Hylla would refuse
   * to link raises a {@link HyllaClientError} in the person's words.
   */
  linkProbe(path: string): Promise<LinkProbe>;
  /** Every file decision the person has made, by path. */
  fileTrustList(): Promise<FileTrustRow[]>;
  /**
   * Removes the decision for exactly `path`; `true` when one existed. The
   * file is back to not asked about.
   */
  fileTrustRevoke(path: string): Promise<boolean>;
  /**
   * The largest file, in bytes, a board card may attach or read back, or
   * `null` when none is declared (every attach then refuses).
   */
  attachmentLimitsGet(): Promise<number | null>;
  /** Declares that limit; a zero is refused. Resolves to the stored value. */
  attachmentLimitsSet(maxBytes: number): Promise<number>;
  /**
   * How many days a session stays in the recipient picker after it last
   * connected, or `null` when none is declared (the picker then refuses to
   * list sessions).
   */
  boardSessionsGet(): Promise<number | null>;
  /** Declares that window; no days is refused. Resolves to the stored value. */
  boardSessionsSet(shownDays: number): Promise<number>;
  /**
   * The developer's answer `text` to question `questionId` on card `cardId`,
   * resolving once the run it resumed stops. A refusal raises a
   * {@link HyllaClientError} carrying the server's message (HTTP: its status —
   * 400 blank, 404 unknown card/question, 409 gate no longer waiting, 501 host
   * runs no workflows).
   */
  kanbanCardAnswer(
    cardId: string,
    questionId: string,
    text: string,
    /** Who the answer goes to, by name, as the person picked them. */
    to: string[],
    /** Desktop paths of saved files to attach to the answer. */
    attachments?: string[],
    /** What the text's `./ref/<key>` links point at. */
    links?: LinkRequest[],
  ): Promise<CardAnswerOutcome>;
  /**
   * The person's Approve or Deny on the settings request `questionId` on card
   * `cardId`, through the same command as a reply. `text` is their words,
   * which may be blank; on a denial it goes back to the agent. An approval
   * applies every change at once, or none (HTTP 409) when a setting changed
   * since it was asked.
   */
  kanbanCardDecide(
    cardId: string,
    questionId: string,
    decision: CardDecision,
    text: string,
    to: string[],
  ): Promise<CardAnswerOutcome>;
  /**
   * Where a new attachment made while working in `dir` is saved; `folder` is
   * `null` until the person chooses one for a project outside any repository.
   */
  attachmentPlace(dir: string): Promise<AttachmentPlace>;
  /**
   * Records `folder` as where `project` saves new attachments; `null` returns
   * it to the default. Resolves to the new place.
   */
  attachmentPlaceChoose(
    project: string,
    folder: string | null,
  ): Promise<AttachmentPlace>;
  /**
   * The project the desktop has open: where a new file is saved on every
   * surface, the phone's included. `null` until one is opened or chosen.
   */
  openProject(): Promise<string | null>;
  /**
   * Opens the project `dir` is in, on the desktop and the paired phone at
   * once, and resolves to it. A folder in no project Hylla saves files in,
   * such as the home folder or one Hylla cannot write in, is refused with
   * `choose_project` in the refusal's body, and the open project stays as it
   * was. So is a folder outside any git repository unless `chosen`: the
   * person picked it in the project picker, not a terminal moving there.
   */
  openProjectSet(dir: string, chosen?: boolean): Promise<string | null>;
  /**
   * Saves `file` as a new attachment made while working in `dir`, sent in
   * parts so it fits the phone's link; resolves once the desktop holds all
   * of it. A refusal raises a {@link HyllaClientError} whose `body` carries
   * `choose_folder_for` when a folder must be chosen first.
   *
   * `send` is the key of the comment the file is saved for, when it is saved
   * only to be linked by that comment, as a marked copy is: the same file
   * sent again for it is the file already saved, never a numbered second,
   * and a file the comment never links is removed on the desktop.
   */
  attachmentSave(
    dir: string,
    file: Blob,
    name: string,
    send?: string,
  ): Promise<SavedAttachment>;
  /**
   * Saves a copy of `source`, a file dropped from the desktop's own folders,
   * as a new attachment. Only the desktop window takes such a drop. `send`
   * is as {@link attachmentSave}'s.
   */
  attachmentCopyIn(
    dir: string,
    source: string,
    send?: string,
  ): Promise<SavedAttachment>;
  /**
   * Saves a copy of attachment `attachmentId` beside it, as
   * `<name>-markup`, for another app to mark up. The file
   * is read as an open reads it: trusted, and as attached. `send` is the key
   * the copy's comment is written under; a copy it never links is removed.
   */
  markupCopy(attachmentId: string, send: string): Promise<SavedAttachment>;
  /** The marked copy at `path` as it is now; its hash moves once saved. */
  markupCopyNow(path: string): Promise<SavedAttachment>;
  /** Opens the marked copy at `path` in Preview. The desktop app only. */
  markupOpenElsewhere(path: string): Promise<void>;
  /**
   * Attaches saved files to card `cardId`, or to the node `targetId` on it.
   * Every file is checked before anything is written.
   */
  cardAttach(
    cardId: string,
    targetId: string | null,
    paths: string[],
  ): Promise<KanbanAttachment[]>;
  /**
   * Makes a board card as the person, with saved files attached to it.
   * `key` names this card: the same key sent again is refused as already
   * saved, never a second card. Every file and field is checked before
   * anything is written; a refusal raises a {@link HyllaClientError} whose
   * message is the person's words and whose `body.detail` says more.
   */
  kanbanCardCreate(card: {
    key: string;
    title: string;
    body: string;
    column: string;
    /**
     * Who the card goes to, by name, as the person picked them. Absent when
     * the person picked no one: the core then sends to the declared default
     * recipients and says which it left out.
     */
    to?: string[];
    attachments: string[];
    /** What the body's `./ref/<key>` links point at. */
    links?: LinkRequest[];
  }): Promise<CardWriteOutcome>;
  /**
   * Writes a comment on card `cardId` as the person, to the names in `to`,
   * with saved files attached to the comment. `to` is `undefined` when the
   * person picked no one: the core then sends to the declared default
   * recipients and says which it left out. `key` names the comment, as in
   * {@link kanbanCardCreate}. Refused as that is. `markups` are marked copies,
   * each attached to the comment linked to the file it was made from, in the
   * same write as the comment.
   */
  kanbanCardComment(
    cardId: string,
    key: string,
    text: string,
    to: string[] | undefined,
    attachments: string[],
    markups?: MarkupCopySend[],
    /** What the text's `./ref/<key>` links point at. */
    links?: LinkRequest[],
  ): Promise<CardWriteOutcome>;
  /**
   * Deletes board card `cardId` with its whole thread. `cardVersion` is the
   * card version and `thread` every thread node id the person was shown; a
   * card or thread that has changed since is refused. A refusal raises a
   * {@link HyllaClientError} carrying the server's message (HTTP: its status —
   * 400 a run's card, 404 unknown card, 409 something still points at it or it
   * changed since it was read).
   */
  kanbanCardDelete(
    cardId: string,
    cardVersion: string,
    thread: string[],
  ): Promise<CardDeleteOutcome>;
  /**
   * Moves board card `cardId` to the declared column `column`, at `position`
   * in its "Your order" when given (0 is the top; its own column reorders
   * it). `cardVersion` is the card version the person was shown; a card
   * changed since is refused. A refusal raises a {@link HyllaClientError}
   * carrying the server's message (HTTP: its status — 400 a run's card or an
   * undeclared column, 404 unknown card, 409 it changed since it was read).
   */
  kanbanCardMove(
    cardId: string,
    cardVersion: string,
    column: string,
    position?: number,
  ): Promise<CardMoveOutcome>;
  /**
   * Takes board card `cardId` off the board into the Archived lane; nothing
   * on it is deleted. Refused as {@link kanbanCardMove} is.
   */
  kanbanCardArchive(
    cardId: string,
    cardVersion: string,
  ): Promise<CardChangeOutcome>;
  /** Restores an archived card to its column. Refused as {@link kanbanCardMove} is. */
  kanbanCardRestore(
    cardId: string,
    cardVersion: string,
  ): Promise<CardChangeOutcome>;
  /** Pins a card to the top of its column, or unpins it. */
  kanbanCardPin(
    cardId: string,
    cardVersion: string,
    pinned: boolean,
  ): Promise<CardChangeOutcome>;
  /**
   * Changes a card's title, its text, or both; the earlier text stays in its
   * history (HTTP 400 a title or text the board refuses). `to`, given on
   * its own, changes who the card goes to: a line in the
   * thread says who changed what (HTTP 400 a name no one has). `editors`,
   * on its own, changes who besides its author may edit it: only its author
   * names them, and the person's own cards name none (HTTP 400 otherwise).
   */
  kanbanCardEdit(
    cardId: string,
    cardVersion: string,
    edit:
      | { title?: string; body?: string }
      | { to: string[] }
      | { editors: string[] },
  ): Promise<CardChangeOutcome>;
  /**
   * The person's draft of a comment on a card or an answer to a question, as
   * every device reads it; `null` when there is none.
   */
  kanbanDraftGet(target: DraftTarget): Promise<KanbanDraft | null>;
  /**
   * Saves the person's draft over `base`, the version this device read
   * (`null` for none). A save another device overtook is answered `stale`
   * with the draft as it is now, and nothing is written.
   */
  kanbanDraftSave(
    target: DraftTarget,
    draft: { text: string; to: string[]; links: LinkRequest[] },
    base: string | null,
  ): Promise<DraftSaveOutcome>;
  /**
   * Removes the person's draft, as sent or thrown away, when it is still
   * `base`; newer text another device saved is kept and answered `stale`.
   */
  kanbanDraftClear(
    target: DraftTarget,
    base: string,
  ): Promise<DraftClearOutcome>;
  /**
   * Sets a card's kind or colour, each one the board declares; an empty
   * string clears it (HTTP 400 one the board does not declare, naming those
   * it does).
   */
  kanbanCardStyle(
    cardId: string,
    cardVersion: string,
    style: { kind?: string; colour?: string },
  ): Promise<CardChangeOutcome>;
  /**
   * Puts a card under another card, or with `null` takes it out from under
   * its parent; only the parent link changes (HTTP 400 a card under itself,
   * a loop, or a parent not on the board; 409 a card changed since).
   */
  kanbanCardReparent(
    cardId: string,
    cardVersion: string,
    parentId: string | null,
  ): Promise<CardChangeOutcome>;
  /** Shows sub-cards as their own cards, or inside their parent. */
  boardSubCardsSet(separate: boolean): Promise<{ separate: boolean }>;
  /** Every stored version of a card, oldest first. */
  kanbanCardHistory(cardId: string): Promise<KanbanCardVersion[]>;
  /**
   * One change to the board's columns, answering every column after it
   * (HTTP 400 a column the board does not declare, 409 removing one that
   * still holds cards, naming them).
   */
  boardColumnChange(request: BoardColumnRequest): Promise<KanbanColumn[]>;
  /** Shows or hides the Archived lane. */
  boardArchivedLaneSet(shown: boolean): Promise<{ shown: boolean }>;
  /**
   * Takes a session off the board's list, answering its name (HTTP 404 a
   * name no session has).
   */
  boardSessionRemove(name: string): Promise<{ name: string }>;
  /**
   * One change to the board's colours, card kinds or entry labels (HTTP 409
   * a colour still in use).
   */
  boardTagChange(request: BoardTagRequest): Promise<void>;
  /**
   * Starts the declared workflow `request.workflow_id`, resolving once that run stops or stops to
   * wait. A refusal raises a {@link HyllaClientError} carrying the server's message (HTTP: its
   * status — 400 a blank field, 403 the capability does not authorize it, 404 nothing declared
   * under the id, 501 host runs no workflows).
   *
   * `request.capability` is a live credential: never store it, never log it, never put it in a URL.
   */
  workflowRun(request: WorkflowStartRequest): Promise<WorkflowStartOutcome>;
}

/**
 * How long a graph read runs before the page says it is slow: the HTTP leg's
 * own two deadlines (the headers, then the body) added up, so an HTTP read has
 * ended by then. A read on the desktop's IPC may still run after it.
 */
export const GRAPH_VIEW_LIMIT_MS = HTTP_TIMEOUT_MS + HTTP_BODY_TIMEOUT_MS;

/**
 * When `settled` gives up a graph read on the desktop's IPC that has not
 * ended. It exists only so a lost IPC reply cannot hold the page for ever.
 */
export const GRAPH_VIEW_GIVE_UP_MS = 300_000;

/** A graph read's answer, and the end of the read itself. */
export interface WatchedGraphView<T extends GraphSource = GraphSource> {
  /** The view, or the error; it rejects at the answer's deadline too. */
  answer: Promise<T>;
  readonly timing?: GraphReadTiming;
  /**
   * Resolves, never rejects, when the read itself ends or is given up: with
   * its view or with its error. It holds the same parsed view `answer` gives, so a
   * caller whose wait for `answer` ran out uses the late view from here.
   */
  settled: Promise<GraphViewOutcome<T>>;
}

/** How a graph read ended. */
export type GraphViewOutcome<T extends GraphSource = GraphSource> =
  | { ok: true; view: T }
  | { ok: false; error: unknown };

/** Every edge of a view read, in the form the rest of the app holds. */
function parseGraphView(view: GraphView): GraphView {
  return { ...view, edges: view.edges.map(parseGraphViewEdge) };
}

/**
 * How a raw graph read ended, parsed once. A refusal is in the backend's
 * words, as the graph page shows it; a view that does not parse is a failure
 * too, so the promise never rejects.
 */
function outcomeOf<T extends GraphSource>(
  raw: Promise<T>,
): Promise<GraphViewOutcome<T>> {
  return refusedInWords(() => raw).then(
    (view): GraphViewOutcome<T> => ({ ok: true, view }),
    (error: unknown): GraphViewOutcome<T> => ({ ok: false, error }),
  );
}

/** The view of an outcome, or its error thrown. */
function viewOf<T extends GraphSource>(outcome: GraphViewOutcome<T>): T {
  if (outcome.ok) return outcome.view;
  throw outcome.error;
}

/** `read`, or a failure once {@link GRAPH_VIEW_GIVE_UP_MS} has passed. */
function withinGiveUp<T>(read: Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const limit = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(
      () =>
        reject(
          new HyllaClientError(
            "tauri",
            `the graph read was given up after ${GRAPH_VIEW_GIVE_UP_MS / 1000} s: no answer came`,
            { timeoutMs: GRAPH_VIEW_GIVE_UP_MS },
          ),
        ),
      GRAPH_VIEW_GIVE_UP_MS,
    );
  });
  return Promise.race([read, limit]).finally(() => clearTimeout(timer));
}

/**
 * The single {@link HyllaClient} implementation, parameterized by {@link Transport}.
 * Each method dispatches on `transport.kind`; the HTTP arm targets the
 * `bin/devserver.rs` routes, the Tauri arm the `hylla_*` commands.
 */
class HyllaTransportClient implements HyllaClient {
  constructor(private readonly transport: Transport) {}

  async listArtifacts(): Promise<ArtifactSummary[]> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_list_artifacts")
      : httpRequest(t.baseUrl, "/artifacts");
  }

  private readonly compact = new CompactGraphReader();

  graphView(query: GraphViewQuery): Promise<GraphView> {
    return this.jsonGraphView(query).answer;
  }

  graphViewWatched(query: GraphViewQuery): WatchedGraphView {
    if (
      this.transport.kind !== "tauri" ||
      query.scope === "Corpus" ||
      boardUsesPhoneLink()
    ) {
      return this.jsonGraphView(query);
    }
    const controller = new AbortController();
    const timing = { asked: graphMark("asked"), cached: false };
    const call = watchedTauriCall("hylla_graph_open", () =>
      this.compact.read(
        query,
        controller.signal,
        GRAPH_VIEW_GIVE_UP_MS,
        timing,
      ),
    );
    const read = this.watchGraph(call);
    void read.settled.then(() => controller.abort());
    return { ...read, timing };
  }

  private jsonGraphView(query: GraphViewQuery): WatchedGraphView<GraphView> {
    const t = this.transport;
    if (t.kind !== "tauri") {
      // The request is aborted at its own deadlines, so its end is the read's
      // end here, and the answer is built from it. The abort does not reach
      // the server: it may still run the read after it.
      const settled = outcomeOf(
        httpRequest<GraphView>(t.baseUrl, "/graph_view", { body: query }).then(
          parseGraphView,
        ),
      );
      return { answer: settled.then(viewOf), settled };
    }
    return this.watchGraph(
      watchedTauriInvoke<GraphView>("hylla_graph_view", { query }),
      parseGraphView,
    );
  }

  private watchGraph<T extends GraphSource>(
    call: ReturnType<typeof watchedTauriCall<T>>,
    parse: (view: T) => T = (view) => view,
  ): WatchedGraphView<T> {
    const settled = outcomeOf(
      withinGiveUp(
        call.settled.then((out) =>
          out.ok ? parse(out.value) : Promise.reject(out.error),
        ),
      ),
    );
    // The answer in time is the same parsed view `settled` holds: one parse.
    const answer = call.answer.then(
      () => settled.then(viewOf),
      (cause: unknown) => refusedInWords(() => Promise.reject(cause)),
    );
    return { answer, settled };
  }

  async flowView(query: CodeFlowQuery): Promise<CodeFlow> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_flow_view", { query })
      : httpRequest(t.baseUrl, "/flow_view", { body: query });
  }

  async graphStep(query: GraphStepQuery): Promise<GraphStep> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_graph_step", { query })
      : httpRequest(t.baseUrl, "/graph_step", { body: query });
  }

  async search(query: SearchQuery): Promise<SearchAnswer> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_search", { query })
      : httpRequest(t.baseUrl, "/search", { body: query });
  }

  async nodeDetail(scope: Scope, id: NodeId): Promise<NodeDetail> {
    const t = this.transport;
    const detail =
      t.kind === "tauri"
        ? await tauriInvoke<NodeDetail>("hylla_node_detail", { scope, id })
        : await httpRequest<NodeDetail>(t.baseUrl, "/node", {
            query: { ...scopeToQuery(scope), id },
          });
    return {
      node: parseNode(detail.node),
      incoming: detail.incoming.map(parseEdge),
      outgoing: detail.outgoing.map(parseEdge),
    };
  }

  async nodeSource(scope: Scope, id: NodeId): Promise<NodeSource> {
    const t = this.transport;
    const query = { scope, id };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_node_source", { query })
      : httpRequest(t.baseUrl, "/node_source", { body: query });
  }

  async graphStats(scope: Scope | null): Promise<GraphStats> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_graph_stats", { scope })
      : httpRequest(t.baseUrl, "/graph_stats", { query: scopeToQuery(scope) });
  }

  async graphHead(scope: Scope | null): Promise<GraphHead> {
    const t = this.transport;
    return t.kind === "tauri"
      ? scope && scope !== "Corpus" && !boardUsesPhoneLink()
        ? tauriInvoke("hylla_graph_published", { artifact: scope.Artifact })
        : tauriInvoke("hylla_graph_head", { scope })
      : httpRequest(t.baseUrl, "/graph_head", { query: scopeToQuery(scope) });
  }

  async ingestStart(
    request: IngestRequest,
    waitMs: number,
  ): Promise<IngestSummary> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_ingest_start", { request }, waitMs)
      : httpRequest(t.baseUrl, "/ingest", { body: request, timeoutMs: waitMs });
  }

  async ingestChoices(): Promise<IngestChoices> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_ingest_choices", {})
      : httpRequest(t.baseUrl, "/ingest_choices");
  }

  async ingestTypeDefaultSet(request: IngestTypeDefaultRequest): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      await tauriInvoke("hylla_ingest_type_default_set", { request });
      return;
    }
    await httpRequest(t.baseUrl, "/ingest_type_default", { body: request });
  }

  async enrichmentCoverage(artifact: ArtifactRef): Promise<EnrichmentCoverage> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_enrichment_coverage", { artifact })
      : httpRequest(t.baseUrl, "/enrichment_coverage", {
          query: { artifact_id: artifact.artifact_id, branch: artifact.branch },
        });
  }

  async trustCheck(path: string): Promise<TrustDecision> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // Tauri `hylla_trust_check` returns the BARE decision token (no envelope).
      return parseTrustDecision(
        await tauriInvoke<string>("hylla_trust_check", { path }),
      );
    }
    // devserver: `POST /trust_check { path } -> { decision }`; extract + validate.
    const res = await httpRequest<TrustDecisionEnvelope>(
      t.baseUrl,
      "/trust_check",
      {
        body: { path },
      },
    );
    return parseTrustDecision(res.decision);
  }

  async trustSet(
    path: string,
    kind: TrustKind,
    decision: StorableTrustDecision,
  ): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      await tauriInvoke("hylla_trust_set", { path, kind, decision });
      return;
    }
    // devserver: `POST /trust_set { path, kind, decision }`; echoes the stored
    // `{ decision }` — discarded (a non-2xx already threw an http error).
    await httpRequest<TrustDecisionEnvelope>(t.baseUrl, "/trust_set", {
      body: { path, kind, decision },
    });
  }

  async trustList(limit?: number): Promise<TrustListing> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // Tauri leg: `{ items, truncated }` envelope, RFC3339 `decided_at` →
      // convert to Unix seconds so ONE canonical `TrustedPath` shape ships.
      const wire = await tauriInvoke<TrustListWire>("hylla_trust_list", {
        limit: limit ?? null,
      });
      return {
        items: wire.items.map((e) => ({
          path: e.path,
          kind: parseTrustKind(e.kind),
          decision: parseStorableDecision(e.decision),
          decided_at: Math.floor(Date.parse(e.decided_at) / 1000),
        })),
        truncated: wire.truncated,
      };
    }
    // devserver: `GET /trust_list` fully drains a bare `TrustRow[]` (no limit
    // param). Apply `limit` client-side and report the cut loud (no silent cap).
    const rows = await httpRequest<TrustRowWire[]>(t.baseUrl, "/trust_list");
    const items = rows.map(rowFromDevserver);
    if (limit !== undefined && items.length > limit) {
      return { items: items.slice(0, limit), truncated: true };
    }
    return { items, truncated: false };
  }

  async trustRevoke(path: string): Promise<boolean> {
    const t = this.transport;
    return parseRemoved(
      "trust revoke",
      t.kind === "tauri"
        ? await tauriInvoke<unknown>("hylla_trust_revoke", { path })
        : await httpRequest<unknown>(t.baseUrl, "/trust_revoke", {
            body: { path },
          }),
    );
  }

  async trustRequests(): Promise<TrustRequest[]> {
    const t = this.transport;
    const rows =
      t.kind === "tauri"
        ? await tauriInvoke<{ path: string; kind: string }[]>(
            "hylla_trust_requests",
          )
        : await httpRequest<{ path: string; kind: string }[]>(
            t.baseUrl,
            "/trust_requests",
          );
    if (!Array.isArray(rows)) {
      throw new HyllaClientError(
        "decode",
        `trust requests came back as ${JSON.stringify(rows)}, not a list`,
      );
    }
    return rows.map((r) => ({ path: r.path, kind: parseTrustKind(r.kind) }));
  }

  async trustRequestClear(path: string): Promise<boolean> {
    const t = this.transport;
    if (t.kind === "tauri") {
      return tauriInvoke<boolean>("hylla_trust_request_clear", { path });
    }
    return httpRequest<boolean>(t.baseUrl, "/trust_requests", {
      method: "DELETE",
      query: { path },
    });
  }

  async harnessList(): Promise<HarnessProfile[]> {
    const t = this.transport;
    const rows =
      t.kind === "tauri"
        ? await tauriInvoke<HarnessProfile[]>("hylla_harness_list")
        : await httpRequest<HarnessProfile[]>(t.baseUrl, "/harness");
    return rows.map(parseHarnessProfile);
  }

  async harnessUpsert(profile: HarnessProfile): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // Tauri `hylla_harness_upsert` takes the wire tuple under a `profile` arg.
      await tauriInvoke("hylla_harness_upsert", { profile });
      return;
    }
    // devserver: `POST /harness` with the wire tuple as the body (204 on success).
    await httpRequest<null>(t.baseUrl, "/harness", { body: profile });
  }

  async harnessDelete(name: string): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // Tauri returns `true`/`false` (removed vs already-absent) — discarded: an
      // absent row is a no-op success from the FE's idempotent-delete view. Arg
      // key MUST be `name` (settings_cmds.rs `hylla_harness_delete`).
      await tauriInvoke<boolean>("hylla_harness_delete", { name });
      return;
    }
    // devserver: `DELETE /harness?name=<n>` (204 removed / 404 absent → http
    // err). Query key MUST be `name` (devserver.rs `NameParam`).
    await httpRequest<null>(t.baseUrl, "/harness", {
      method: "DELETE",
      query: { name },
    });
  }

  async shippedDifferences(): Promise<ShippedDifference[]> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke<ShippedDifference[]>("hylla_shipped_differences")
      : httpRequest<ShippedDifference[]>(t.baseUrl, "/shipped_differences");
  }

  async shippedReset(id: string): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      await tauriInvoke("hylla_shipped_reset", { id });
      return;
    }
    await httpRequest<null>(t.baseUrl, "/shipped_reset", { body: { id } });
  }

  async promptList(): Promise<PromptTemplate[]> {
    const t = this.transport;
    // Wire shape is fixed scalar fields; no enum to re-narrow, so the drained
    // rows pass straight through — the byte-exact `template` is the load-bearing bit.
    // An omitted group spans EVERY group; both legs read that the same way.
    return t.kind === "tauri"
      ? tauriInvoke<PromptTemplate[]>("hylla_prompt_list")
      : httpRequest<PromptTemplate[]>(t.baseUrl, "/prompt");
  }

  async promptUpsert(
    promptGroup: string,
    nodeType: string,
    action: string,
    template: string,
  ): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      await tauriInvoke("hylla_prompt_upsert", {
        promptGroup,
        nodeType,
        action,
        template,
      });
      return;
    }
    // devserver: `POST /prompt` with the full three-axis key (204 on success).
    await httpRequest<null>(t.baseUrl, "/prompt", {
      body: {
        prompt_group: promptGroup,
        node_type: nodeType,
        action,
        template,
      },
    });
  }

  async promptDelete(
    promptGroup: string,
    nodeType: string,
    action: string,
  ): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // Returns removed/already-absent bool — discarded (idempotent-delete view).
      await tauriInvoke<boolean>("hylla_prompt_delete", {
        promptGroup,
        nodeType,
        action,
      });
      return;
    }
    // devserver: `DELETE /prompt?prompt_group=&node_type=&action=`.
    await httpRequest<null>(t.baseUrl, "/prompt", {
      method: "DELETE",
      query: { prompt_group: promptGroup, node_type: nodeType, action },
    });
  }

  async modelSettingsList(): Promise<ModelSettingWire[]> {
    const t = this.transport;
    // Wire shape is fixed; the byte-exact `setting` payload passes straight
    // through — the backend already validated it on write, so no re-narrow on read.
    return expectList(
      "model settings",
      t.kind === "tauri"
        ? await tauriInvoke<unknown>("hylla_model_settings_list")
        : await httpRequest<unknown>(t.baseUrl, "/model_settings"),
    );
  }

  async modelSettingsUpsert(setting: ModelSettingWire): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // Tauri `hylla_model_settings_upsert` takes the wire under a `setting` arg.
      await tauriInvoke("hylla_model_settings_upsert", { setting });
      return;
    }
    // devserver: `POST /model_settings` with the wire as the body (204 on success;
    // an invalid payload is a fail-loud 400 → typed http error, never swallowed).
    await httpRequest<null>(t.baseUrl, "/model_settings", { body: setting });
  }

  async modelSettingsCreate(setting: ModelSettingWire): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // camelCase `createOnly` is snake_cased to the Rust command's
      // `create_only`; true selects SettingsDb::setting_create atomically.
      await tauriInvoke("hylla_model_settings_upsert", {
        setting,
        createOnly: true,
      });
      return;
    }
    // The HTTP route retains POST/body parity with upsert; only the explicit
    // query intent changes. Duplicate keys return typed 409 without mutation.
    await httpRequest<null>(t.baseUrl, "/model_settings", {
      query: { create_only: "true" },
      body: setting,
    });
  }

  async modelSettingsDelete(algoId: string): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // Returns removed/already-absent bool — discarded (idempotent-delete view).
      // camelCase `algoId` is snake_cased to `algo_id` by the invoke bridge.
      await tauriInvoke<boolean>("hylla_model_settings_delete", { algoId });
      return;
    }
    // devserver: `DELETE /model_settings?algo_id=<id>` (204 removed / 404 absent → http err).
    await httpRequest<null>(t.baseUrl, "/model_settings", {
      method: "DELETE",
      query: { algo_id: algoId },
    });
  }

  async conceptAnalogyPolicyGet(): Promise<ConceptAnalogyPolicy | null> {
    const t = this.transport;
    return t.kind === "tauri"
      ? await tauriInvoke<ConceptAnalogyPolicy | null>(
          "hylla_concept_analogy_policy_get",
        )
      : await httpRequest<ConceptAnalogyPolicy | null>(
          t.baseUrl,
          "/concept_analogy_policy",
        );
  }

  async conceptAnalogyPolicySet(
    policy: ConceptAnalogyPolicy,
    expected: ConceptAnalogyPolicy | null,
  ): Promise<ConceptAnalogyPolicy> {
    const t = this.transport;
    return t.kind === "tauri"
      ? await tauriInvoke<ConceptAnalogyPolicy>(
          "hylla_concept_analogy_policy_set",
          { policy, expected },
        )
      : await refusedInWords(() =>
          httpRequest<ConceptAnalogyPolicy>(
            t.baseUrl,
            "/concept_analogy_policy_set",
            { body: { policy, expected } },
          ),
        );
  }

  async providerSettingsList(): Promise<ProviderSettingWire[]> {
    const t = this.transport;
    return expectList(
      "provider settings",
      t.kind === "tauri"
        ? await tauriInvoke<unknown>("hylla_provider_settings_list")
        : await httpRequest<unknown>(t.baseUrl, "/provider_settings"),
    );
  }

  async providerSettingsUpsert(setting: ProviderSettingWire): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      await tauriInvoke("hylla_provider_settings_upsert", { setting });
      return;
    }
    // devserver: `POST /provider_settings` (204 on success; a refused
    // declaration — a pasted key VALUE among them — is a loud 400).
    await httpRequest<null>(t.baseUrl, "/provider_settings", { body: setting });
  }

  async providerSettingsDelete(providerId: string): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // Returns removed/already-absent bool — discarded (idempotent-delete view).
      await tauriInvoke<boolean>("hylla_provider_settings_delete", {
        providerId,
      });
      return;
    }
    await httpRequest<null>(t.baseUrl, "/provider_settings", {
      method: "DELETE",
      query: { provider_id: providerId },
    });
  }

  async recoveryLoad(): Promise<RecoveryLoaded> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke<RecoveryLoaded>("hylla_recovery_load")
      : httpRequest<RecoveryLoaded>(t.baseUrl, "/recovery");
  }

  async recoveryWrite(record: StoreRecord): Promise<WriteAnswer> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke<WriteAnswer>("hylla_recovery_write", { record })
      : httpRequest<WriteAnswer>(t.baseUrl, "/recovery_write", {
          body: { record },
        });
  }

  async recoveryDelete(key: string, sent: Generation): Promise<DeleteAnswer> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke<DeleteAnswer>("hylla_recovery_delete", { key, sent })
      : httpRequest<DeleteAnswer>(t.baseUrl, "/recovery_delete", {
          body: { key, sent },
        });
  }

  async recoveryRemoveUnreadable(): Promise<Purged> {
    if (this.transport.kind !== "tauri") {
      // The devserver keeps the desktop's store, which no sign-out reaches.
      throw new Error(
        "this app cannot remove the saved drafts that could not be read",
      );
    }
    return tauriInvoke<Purged>("hylla_recovery_remove_unreadable");
  }

  async uiLayoutGet(): Promise<WorkbenchLayout | null> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke<WorkbenchLayout | null>("hylla_ui_layout_get")
      : httpRequest<WorkbenchLayout | null>(t.baseUrl, "/ui_layout");
  }

  async uiLayoutSet(layout: WorkbenchLayout): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      await tauriInvoke("hylla_ui_layout_set", { layout });
      return;
    }
    await httpRequest<null>(t.baseUrl, "/ui_layout", { body: layout });
  }

  async uiLayoutReset(): Promise<boolean> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke<boolean>("hylla_ui_layout_reset")
      : httpRequest<boolean>(t.baseUrl, "/ui_layout", { method: "DELETE" });
  }

  async workflowEvents(opts?: {
    after?: string;
    runId?: string;
    limit?: number;
  }): Promise<WorkflowEventPage> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // Tauri `hylla_workflow_events(after, run_id, limit)` — camelCase args are
      // snake_cased to the Rust params by the invoke bridge (`runId` → `run_id`);
      // absent opts pass `undefined` (→ `null` = the "no filter" Option arms).
      return parseWorkflowEventPage(
        await tauriInvoke<WorkflowEventPage>("hylla_workflow_events", {
          after: opts?.after,
          runId: opts?.runId,
          limit: opts?.limit,
        }),
      );
    }
    // devserver: `GET /workflow_events?after&run_id&limit` (flat query; snake_case
    // `run_id` on the wire, `limit` stringified). Undefined params are dropped by
    // `httpRequest`, never sent as "" (HttpQuery idiom, transport.ts:109).
    return parseWorkflowEventPage(
      await httpRequest<WorkflowEventPage>(t.baseUrl, "/workflow_events", {
        query: {
          after: opts?.after,
          run_id: opts?.runId,
          limit: opts?.limit === undefined ? undefined : String(opts.limit),
        },
      }),
    );
  }

  // Every card read comes through `history.ts`: a desktop older than this app
  // still sends its board-change lines among the comments.
  async kanbanBoard(): Promise<KanbanBoard> {
    const t = this.transport;
    return boardApart(
      await (t.kind === "tauri"
        ? tauriInvoke<KanbanBoard>("hylla_kanban_board")
        : httpRequest<KanbanBoard>(t.baseUrl, "/kanban_board")),
    );
  }

  async kanbanBoardMark(): Promise<KanbanBoardMark> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_kanban_board_mark")
      : httpRequest(t.baseUrl, "/kanban_board_mark");
  }

  kanbanCard(cardId: string): Promise<KanbanCardRead> {
    return watchedCardRead(this.transport, cardId).read;
  }

  kanbanCardWatched(cardId: string): WatchedCardRead {
    return watchedCardRead(this.transport, cardId);
  }

  async kanbanCardGraph(cardId: string): Promise<KanbanCardGraph | null> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_kanban_card_graph", { cardId })
      : httpRequest(t.baseUrl, "/kanban_card_graph", { query: { id: cardId } });
  }

  async kanbanBoardGraph(includeArchived: boolean): Promise<KanbanBoardGraph> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_kanban_board_graph", { includeArchived })
      : httpRequest(t.baseUrl, "/kanban_board_graph", {
          query: { include_archived: String(includeArchived) },
        });
  }

  async kanbanBoardSince(
    request: KanbanBoardSinceRequest,
  ): Promise<KanbanBoardChanges> {
    const t = this.transport;
    return changesApart(
      await (t.kind === "tauri"
        ? tauriInvoke<KanbanBoardChanges>("hylla_kanban_board_since", {
            request,
          })
        : httpRequest<KanbanBoardChanges>(t.baseUrl, "/kanban_board_since", {
            body: request,
          })),
    );
  }

  async kanbanArchived(cursor: string | null): Promise<KanbanArchivedPage> {
    const t = this.transport;
    const request = { cursor };
    return archivedApart(
      await (t.kind === "tauri"
        ? tauriInvoke<KanbanArchivedPage>("hylla_kanban_archived", { request })
        : httpRequest<KanbanArchivedPage>(t.baseUrl, "/kanban_archived", {
            body: request,
          })),
    );
  }

  async boardSyncSettings(): Promise<BoardSyncDecl> {
    const t = this.transport;
    return parseBoardSyncDecl(
      await (t.kind === "tauri"
        ? tauriInvoke<unknown>("hylla_board_sync_settings")
        : httpRequest<unknown>(t.baseUrl, "/board_sync_settings")),
    );
  }

  // Settings asks this when a section needs only the column names, so that
  // opening it never costs a whole-board read.
  async boardColumns(): Promise<KanbanColumn[]> {
    const t = this.transport;
    return expectList<KanbanColumn>(
      "the board's declared columns",
      await (t.kind === "tauri"
        ? tauriInvoke<unknown>("hylla_board_columns")
        : httpRequest<unknown>(t.baseUrl, "/board_columns")),
    );
  }

  // A refusal carries the desktop's words as the message and its typed kind
  // on `body`, on either leg (`boardSearchWords`).
  async boardSearch(request: BoardSearchRequest): Promise<BoardSearchAnswer> {
    const t = this.transport;
    return parseBoardSearchAnswer(
      await refusedInWords(() =>
        t.kind === "tauri"
          ? tauriInvoke("hylla_board_search", { request })
          : httpRequest(t.baseUrl, "/board_search", { body: request }),
      ),
    );
  }

  async boardSearchRetry(): Promise<void> {
    const t = this.transport;
    await (t.kind === "tauri"
      ? tauriInvoke<void>("hylla_board_search_retry")
      : httpRequest<unknown>(t.baseUrl, "/board_search_retry", {
          method: "POST",
        }));
  }

  async boardDeliverySettingsGet(): Promise<BoardDeliverySettings | null> {
    const t = this.transport;
    return refusedInWords(async () =>
      t.kind === "tauri"
        ? tauriInvoke<BoardDeliverySettings | null>(
            "hylla_board_delivery_settings_get",
          )
        : (
            await httpRequest<{ settings: BoardDeliverySettings | null }>(
              t.baseUrl,
              "/board_delivery_settings",
            )
          ).settings,
    );
  }

  async boardDeliverySettingsSet(
    settings: BoardDeliverySettings,
  ): Promise<BoardDeliverySettings> {
    const t = this.transport;
    return refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<BoardDeliverySettings>(
            "hylla_board_delivery_settings_set",
            { settings },
          )
        : httpRequest<BoardDeliverySettings>(
            t.baseUrl,
            "/board_delivery_settings",
            { body: settings },
          ),
    );
  }

  async boardSearchSettingsGet(): Promise<BoardSearchSettings | null> {
    const t = this.transport;
    return refusedInWords(async () =>
      t.kind === "tauri"
        ? await tauriInvoke<BoardSearchSettings | null>(
            "hylla_board_search_settings_get",
          )
        : (
            await httpRequest<{ settings: BoardSearchSettings | null }>(
              t.baseUrl,
              "/board_search_settings",
            )
          ).settings,
    );
  }

  async boardSearchSettingsSet(
    settings: BoardSearchSettings,
  ): Promise<BoardSearchSettings> {
    const t = this.transport;
    return refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<BoardSearchSettings>("hylla_board_search_settings_set", {
            settings,
          })
        : httpRequest<BoardSearchSettings>(
            t.baseUrl,
            "/board_search_settings",
            { body: settings },
          ),
    );
  }

  async attachmentRead(
    attachmentId: string,
    size: number,
  ): Promise<ArrayBuffer> {
    const t = this.transport;
    if (t.kind !== "tauri") {
      return httpBytes(t.baseUrl, "/attachment", { id: attachmentId });
    }
    return readInParts(attachmentId, size, (offset) =>
      tauriInvoke<ArrayBuffer>("hylla_attachment_read", {
        attachmentId,
        offset,
      }),
    );
  }

  async attachmentTrust(attachmentId: string): Promise<AttachmentTrust> {
    const t = this.transport;
    const trust =
      t.kind === "tauri"
        ? await tauriInvoke<unknown>("hylla_attachment_trust", { attachmentId })
        : await httpRequest<unknown>(t.baseUrl, "/attachment_trust", {
            query: { id: attachmentId },
          });
    const parsed = attachmentTrustOf(trust);
    if (parsed === undefined) {
      throw new HyllaClientError(
        "decode",
        `the file's facts came back as ${JSON.stringify(trust)}`,
      );
    }
    return parsed;
  }

  async attachmentTrustSet(
    attachmentId: string,
    decision: "trusted" | "denied",
  ): Promise<AttachmentTrust> {
    const t = this.transport;
    const trust =
      t.kind === "tauri"
        ? await tauriInvoke<unknown>("hylla_attachment_trust_set", {
            attachmentId,
            decision,
          })
        : await httpRequest<unknown>(t.baseUrl, "/attachment_trust", {
            body: { id: attachmentId, decision },
          });
    const parsed = attachmentTrustOf(trust);
    if (parsed === undefined) {
      throw new HyllaClientError(
        "decode",
        `the trust answer came back as ${JSON.stringify(trust)}`,
      );
    }
    return parsed;
  }

  async linkStatus(cardId: string): Promise<KanbanLinkStatus> {
    const t = this.transport;
    const raw =
      t.kind === "tauri"
        ? await tauriInvoke<unknown>("hylla_link_status", { cardId })
        : await httpRequest<unknown>(t.baseUrl, "/link_status", {
            query: { card_id: cardId },
          });
    const parsed = linkStatusOf(raw);
    if (parsed === undefined) {
      throw new HyllaClientError(
        "decode",
        `the linked files' state came back as ${JSON.stringify(raw)}`,
      );
    }
    return parsed;
  }

  async linkRead(attachmentId: string): Promise<KanbanLinkRead> {
    const t = this.transport;
    const raw =
      t.kind === "tauri"
        ? await tauriInvoke<unknown>("hylla_link_read", { attachmentId })
        : await httpRequest<unknown>(t.baseUrl, "/link_read", {
            query: { id: attachmentId },
          });
    const parsed = linkReadOf(raw);
    if (parsed === undefined) {
      throw new HyllaClientError(
        "decode",
        `the linked file's read came back as ${JSON.stringify(raw)}`,
      );
    }
    return parsed;
  }

  async linkCandidates(
    request: LinkCandidatesRequest,
  ): Promise<LinkCandidates> {
    const t = this.transport;
    const page =
      t.kind === "tauri"
        ? await tauriInvoke<LinkCandidates>("hylla_link_candidates", {
            request,
          })
        : await httpRequest<LinkCandidates>(t.baseUrl, "/link_candidates", {
            body: request,
          });
    expectList("the picker's candidates", page?.items);
    if (typeof page.total !== "number") {
      throw new HyllaClientError(
        "decode",
        `the picker's page came back with no total: ${JSON.stringify(page)}`,
      );
    }
    return page;
  }

  async linkProbe(path: string): Promise<LinkProbe> {
    const t = this.transport;
    // The desktop app's own command: it checks the file is in a folder open
    // in Hylla, which the devserver has no record of.
    if (t.kind !== "tauri") {
      throw new HyllaClientError(
        "decode",
        "Choosing lines needs the desktop app.",
      );
    }
    return refusedInWords(() =>
      tauriInvoke<LinkProbe>("hylla_link_probe", { request: { path } }),
    );
  }

  async fileTrustList(): Promise<FileTrustRow[]> {
    const t = this.transport;
    return parseFileTrustRows(
      t.kind === "tauri"
        ? await tauriInvoke<unknown>("hylla_file_trust_list")
        : await httpRequest<unknown>(t.baseUrl, "/file_trust_list"),
    );
  }

  async fileTrustRevoke(path: string): Promise<boolean> {
    const t = this.transport;
    return parseRemoved(
      "file trust revoke",
      t.kind === "tauri"
        ? await tauriInvoke<unknown>("hylla_file_trust_revoke", { path })
        : await httpRequest<unknown>(t.baseUrl, "/file_trust_revoke", {
            body: { path },
          }),
    );
  }

  async attachmentLimitsGet(): Promise<number | null> {
    const t = this.transport;
    const wire =
      t.kind === "tauri"
        ? await tauriInvoke<AttachmentLimitsWire | null>(
            "hylla_attachment_limits_get",
          )
        : (
            await httpRequest<{ limits: AttachmentLimitsWire | null }>(
              t.baseUrl,
              "/attachment_limits",
            )
          ).limits;
    return wire === null ? null : parseMaxBytes(wire);
  }

  async attachmentLimitsSet(maxBytes: number): Promise<number> {
    const t = this.transport;
    const limits = { max_bytes: maxBytes };
    const wire =
      t.kind === "tauri"
        ? await tauriInvoke<AttachmentLimitsWire>(
            "hylla_attachment_limits_set",
            { limits },
          )
        : await httpRequest<AttachmentLimitsWire>(
            t.baseUrl,
            "/attachment_limits_set",
            { body: limits },
          );
    return parseMaxBytes(wire);
  }

  async boardSessionsGet(): Promise<number | null> {
    const t = this.transport;
    const wire =
      t.kind === "tauri"
        ? await tauriInvoke<BoardSessionsWire | null>(
            "hylla_board_sessions_get",
          )
        : (
            await httpRequest<{ sessions: BoardSessionsWire | null }>(
              t.baseUrl,
              "/board_sessions",
            )
          ).sessions;
    return wire === null ? null : parseShownDays(wire);
  }

  async boardSessionsSet(shownDays: number): Promise<number> {
    const t = this.transport;
    const sessions = { shown_days: shownDays };
    const wire =
      t.kind === "tauri"
        ? await tauriInvoke<BoardSessionsWire>("hylla_board_sessions_set", {
            sessions,
          })
        : await httpRequest<BoardSessionsWire>(
            t.baseUrl,
            "/board_sessions_set",
            { body: sessions },
          );
    return parseShownDays(wire);
  }

  async kanbanCardAnswer(
    cardId: string,
    questionId: string,
    text: string,
    to: string[],
    attachments: string[] = [],
    links: LinkRequest[] = [],
  ): Promise<CardAnswerOutcome> {
    const t = this.transport;
    const request = {
      card_id: cardId,
      question_id: questionId,
      text,
      to,
      // Absent rather than empty, as the backend writes it.
      ...(attachments.length > 0 ? { attachments } : {}),
      ...(links.length > 0 ? { links } : {}),
    };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_answer", { request })
      : httpRequest(t.baseUrl, "/card_answer", { body: request });
  }

  async kanbanCardDecide(
    cardId: string,
    questionId: string,
    decision: CardDecision,
    text: string,
    to: string[],
  ): Promise<CardAnswerOutcome> {
    const t = this.transport;
    const request = {
      card_id: cardId,
      question_id: questionId,
      text,
      to,
      decision,
    };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_answer", { request })
      : httpRequest(t.baseUrl, "/card_answer", { body: request });
  }

  async attachmentPlace(dir: string): Promise<AttachmentPlace> {
    const t = this.transport;
    return refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<AttachmentPlace>("hylla_attachment_place", { dir })
        : httpRequest<AttachmentPlace>(t.baseUrl, "/attachment_place", {
            query: { dir },
          }),
    );
  }

  async attachmentPlaceChoose(
    project: string,
    folder: string | null,
  ): Promise<AttachmentPlace> {
    const t = this.transport;
    return refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<AttachmentPlace>("hylla_attachment_place_choose", {
            project,
            folder,
          })
        : httpRequest<AttachmentPlace>(t.baseUrl, "/attachment_place_choose", {
            body: { project, folder },
          }),
    );
  }

  async openProject(): Promise<string | null> {
    const t = this.transport;
    const open = await refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<OpenProject>("hylla_open_project")
        : httpRequest<OpenProject>(t.baseUrl, "/open_project"),
    );
    return open.project ?? null;
  }

  async openProjectSet(dir: string, chosen = false): Promise<string | null> {
    const t = this.transport;
    const open = await refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<OpenProject>("hylla_open_project_set", { dir, chosen })
        : httpRequest<OpenProject>(t.baseUrl, "/open_project", {
            body: { dir, chosen },
          }),
    );
    return open.project ?? null;
  }

  async attachmentSave(
    dir: string,
    file: Blob,
    name: string,
    send?: string,
  ): Promise<SavedAttachment> {
    const t = this.transport;
    const upload = uploadId();
    const total = file.size;
    let offset = 0;
    // An empty file is one empty part.
    do {
      const part = new Uint8Array(
        await file.slice(offset, offset + SAVE_PART_BYTES).arrayBuffer(),
      );
      const header = asciiJson({
        upload,
        dir,
        name,
        offset,
        total,
        ...(send !== undefined ? { send } : {}),
      });
      const step = await refusedInWords(() =>
        t.kind === "tauri"
          ? tauriInvokeRaw<UploadStepWire>(
              "hylla_attachment_save",
              part,
              { [SAVE_PART_HEADER]: header },
              SAVE_PART_TIMEOUT_MS,
            )
          : httpPostBytes<UploadStepWire>(
              t.baseUrl,
              "/attachment_save",
              { part: header },
              part,
              SAVE_PART_TIMEOUT_MS,
            ),
      );
      offset += part.byteLength;
      const saved = partLanded(step, offset, name);
      if (saved !== undefined) return saved;
    } while (offset < total);
    throw new HyllaClientError(
      "decode",
      `the desktop never said ${name} was saved after all ${total} bytes`,
    );
  }

  async attachmentCopyIn(
    dir: string,
    source: string,
    send?: string,
  ): Promise<SavedAttachment> {
    const t = this.transport;
    if (t.kind !== "tauri") {
      throw new HyllaClientError(
        "http",
        "Only the desktop app takes a file dropped from its own folders.",
      );
    }
    return refusedInWords(() =>
      tauriInvoke<SavedAttachment>("hylla_attachment_copy_in", {
        dir,
        source,
        ...(send !== undefined ? { send } : {}),
      }),
    );
  }

  async markupCopy(
    attachmentId: string,
    send: string,
  ): Promise<SavedAttachment> {
    const t = this.transport;
    return refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<SavedAttachment>("hylla_markup_copy", {
            attachmentId,
            send,
          })
        : httpRequest<SavedAttachment>(t.baseUrl, "/markup_copy", {
            body: { attachment_id: attachmentId, send },
          }),
    );
  }

  async markupCopyNow(path: string): Promise<SavedAttachment> {
    const t = this.transport;
    return refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<SavedAttachment>("hylla_markup_copy_now", { path })
        : httpRequest<SavedAttachment>(t.baseUrl, "/markup_copy_now", {
            query: { path },
          }),
    );
  }

  async markupOpenElsewhere(path: string): Promise<void> {
    const t = this.transport;
    if (t.kind !== "tauri") {
      throw new HyllaClientError(
        "http",
        "Only the desktop app opens a copy in Preview.",
      );
    }
    await refusedInWords(() =>
      tauriInvoke<null>("hylla_markup_open_elsewhere", { path }),
    );
  }

  async cardAttach(
    cardId: string,
    targetId: string | null,
    paths: string[],
  ): Promise<KanbanAttachment[]> {
    const t = this.transport;
    const request = {
      card_id: cardId,
      ...(targetId === null ? {} : { target_id: targetId }),
      paths,
    };
    const attached = await refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<unknown>("hylla_card_attach", { request })
        : httpRequest<unknown>(t.baseUrl, "/card_attach", { body: request }),
    );
    return expectList<KanbanAttachment>("the attached files", attached);
  }

  async kanbanCardCreate(card: {
    key: string;
    title: string;
    body: string;
    column: string;
    to?: string[];
    attachments: string[];
    links?: LinkRequest[];
  }): Promise<CardWriteOutcome> {
    const t = this.transport;
    const { attachments, links = [], to, ...fields } = card;
    // Absent rather than empty, as the backend writes it. `to` absent is no
    // one picked; an empty `to` is a pick of no one, and stays.
    const request = {
      ...fields,
      ...(to !== undefined ? { to } : {}),
      ...(attachments.length > 0 ? { attachments } : {}),
      ...(links.length > 0 ? { links } : {}),
    };
    return refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<CardWriteOutcome>("hylla_card_create", { request })
        : httpRequest<CardWriteOutcome>(t.baseUrl, "/card_create", {
            body: request,
          }),
    );
  }

  async kanbanCardComment(
    cardId: string,
    key: string,
    text: string,
    to: string[] | undefined,
    attachments: string[],
    markups: MarkupCopySend[] = [],
    links: LinkRequest[] = [],
  ): Promise<CardWriteOutcome> {
    let timeoutMs: number;
    try {
      timeoutMs = (await this.boardSyncSettings()).comment_timeout_ms;
    } catch (error) {
      if (error instanceof HyllaClientError) {
        throw new HyllaClientError(error.kind, error.message, {
          status: error.status,
          cause: error,
          body: error.body,
          beforeSend: true,
        });
      }
      throw error;
    }
    const t = this.transport;
    // Each list absent rather than empty, as the backend writes it. `to`
    // absent is no one picked; an empty `to` is a pick of no one, and stays.
    const request = {
      card_id: cardId,
      key,
      text,
      ...(to !== undefined ? { to } : {}),
      ...(attachments.length > 0 ? { attachments } : {}),
      ...(markups.length > 0 ? { markups } : {}),
      ...(links.length > 0 ? { links } : {}),
    };
    return refusedInWords(() =>
      t.kind === "tauri"
        ? tauriInvoke<CardWriteOutcome>(
            "hylla_card_comment",
            { request },
            timeoutMs,
          )
        : httpRequest<CardWriteOutcome>(t.baseUrl, "/card_comment", {
            body: request,
            timeoutMs,
          }),
    );
  }

  async kanbanCardDelete(
    cardId: string,
    cardVersion: string,
    thread: string[],
  ): Promise<CardDeleteOutcome> {
    const t = this.transport;
    const request = { card_id: cardId, card_version: cardVersion, thread };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_delete", { request })
      : httpRequest(t.baseUrl, "/card_delete", { body: request });
  }

  /**
   * Moves a card to `column`; with `position` (0 is the top of the column's
   * "Your order") it lands there, its own column included. Absent, a card
   * entering a column arrives on top and one already there stays.
   */
  async kanbanCardMove(
    cardId: string,
    cardVersion: string,
    column: string,
    position?: number,
  ): Promise<CardMoveOutcome> {
    const t = this.transport;
    const request = {
      card_id: cardId,
      card_version: cardVersion,
      column,
      ...(position === undefined ? {} : { position }),
    };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_move", { request })
      : httpRequest(t.baseUrl, "/card_move", { body: request });
  }

  async kanbanCardArchive(
    cardId: string,
    cardVersion: string,
  ): Promise<CardChangeOutcome> {
    const t = this.transport;
    const request = { card_id: cardId, card_version: cardVersion };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_archive", { request })
      : httpRequest(t.baseUrl, "/card_archive", { body: request });
  }

  /** Brings an archived card back to its column. */
  async kanbanCardRestore(
    cardId: string,
    cardVersion: string,
  ): Promise<CardChangeOutcome> {
    const t = this.transport;
    const request = { card_id: cardId, card_version: cardVersion };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_restore", { request })
      : httpRequest(t.baseUrl, "/card_restore", { body: request });
  }

  /** Pins a card to the top of its column, or unpins it. */
  async kanbanCardPin(
    cardId: string,
    cardVersion: string,
    pinned: boolean,
  ): Promise<CardChangeOutcome> {
    const t = this.transport;
    const request = { card_id: cardId, card_version: cardVersion, pinned };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_pin", { request })
      : httpRequest(t.baseUrl, "/card_pin", { body: request });
  }

  /**
   * Changes a card's title, its text, or both; the earlier text is kept. Or,
   * on its own, who the card goes to, or who besides its author may edit it.
   */
  async kanbanCardEdit(
    cardId: string,
    cardVersion: string,
    edit:
      | { title?: string; body?: string }
      | { to: string[] }
      | { editors: string[] },
  ): Promise<CardChangeOutcome> {
    const t = this.transport;
    const request = { card_id: cardId, card_version: cardVersion, ...edit };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_edit", { request })
      : httpRequest(t.baseUrl, "/card_edit", { body: request });
  }

  /** The person's draft of a comment or an answer, or `null` for none. */
  async kanbanDraftGet(target: DraftTarget): Promise<KanbanDraft | null> {
    const t = this.transport;
    const request = target;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_draft_get", { request })
      : httpRequest(t.baseUrl, "/draft_get", { body: request });
  }

  /** Saves the person's draft over the version `base` this device read. */
  async kanbanDraftSave(
    target: DraftTarget,
    draft: { text: string; to: string[]; links: LinkRequest[] },
    base: string | null,
  ): Promise<DraftSaveOutcome> {
    const t = this.transport;
    const request = {
      ...target,
      ...draft,
      ...(base === null ? {} : { base }),
    };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_draft_save", { request })
      : httpRequest(t.baseUrl, "/draft_save", { body: request });
  }

  /** Removes the person's draft, as this device last read it. */
  async kanbanDraftClear(
    target: DraftTarget,
    base: string,
  ): Promise<DraftClearOutcome> {
    const t = this.transport;
    const request = { ...target, base };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_draft_clear", { request })
      : httpRequest(t.baseUrl, "/draft_clear", { body: request });
  }

  /** Sets a card's kind or colour; an empty string clears one. */
  async kanbanCardStyle(
    cardId: string,
    cardVersion: string,
    style: { kind?: string; colour?: string },
  ): Promise<CardChangeOutcome> {
    const t = this.transport;
    const request = { card_id: cardId, card_version: cardVersion, ...style };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_style", { request })
      : httpRequest(t.baseUrl, "/card_style", { body: request });
  }

  /** Puts a card under another card, or with `null` takes it out. */
  async kanbanCardReparent(
    cardId: string,
    cardVersion: string,
    parentId: string | null,
  ): Promise<CardChangeOutcome> {
    const t = this.transport;
    const request =
      parentId === null
        ? { card_id: cardId, card_version: cardVersion }
        : { card_id: cardId, card_version: cardVersion, parent_id: parentId };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_reparent", { request })
      : httpRequest(t.baseUrl, "/card_reparent", { body: request });
  }

  /** Shows sub-cards as their own cards, or inside their parent. */
  async boardSubCardsSet(separate: boolean): Promise<{ separate: boolean }> {
    const t = this.transport;
    const request = { separate };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_board_sub_cards", { request })
      : httpRequest(t.baseUrl, "/board_sub_cards", { body: request });
  }

  /** Every stored version of a card, oldest first. */
  async kanbanCardHistory(cardId: string): Promise<KanbanCardVersion[]> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_card_history", { cardId })
      : httpRequest(t.baseUrl, "/card_history", {
          query: { card_id: cardId },
        });
  }

  /** One change to the board's columns; answers every column after it. */
  async boardColumnChange(
    request: BoardColumnRequest,
  ): Promise<KanbanColumn[]> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_board_column", { request })
      : httpRequest(t.baseUrl, "/board_column", { body: request });
  }

  /** Shows or hides the Archived lane. */
  async boardArchivedLaneSet(shown: boolean): Promise<{ shown: boolean }> {
    const t = this.transport;
    const request = { shown };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_board_archived_lane", { request })
      : httpRequest(t.baseUrl, "/board_archived_lane", { body: request });
  }

  /** Takes a session off the board's list. */
  async boardSessionRemove(name: string): Promise<{ name: string }> {
    const t = this.transport;
    const request = { name };
    return t.kind === "tauri"
      ? tauriInvoke("hylla_board_session_remove", { request })
      : httpRequest(t.baseUrl, "/board_session_remove", { body: request });
  }

  /** One change to the board's colours, card kinds or entry labels. */
  async boardTagChange(request: BoardTagRequest): Promise<void> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_board_tag", { request })
      : httpRequest(t.baseUrl, "/board_tag", { body: request });
  }

  async workflowRun(
    request: WorkflowStartRequest,
  ): Promise<WorkflowStartOutcome> {
    const t = this.transport;
    return t.kind === "tauri"
      ? tauriInvoke("hylla_workflow_run", { request })
      : httpRequest(t.baseUrl, "/workflow_run", { body: request });
  }
}

/**
 * Builds a {@link HyllaClient}. Transport auto-selects: Tauri `invoke` when
 * running in the desktop shell ({@link isTauriRuntime}), else HTTP to the
 * devserver at {@link resolveFeApiUrl} (`VITE_HYLLA_FE_API_URL` or the pinned
 * {@link DEFAULT_FE_API_URL}). Pass `opts` to force a leg — HTTP tests pin an
 * explicit `baseUrl`, bypassing runtime detection.
 *
 * @param opts optional forced transport (e.g. `{ transport: { kind: "http", baseUrl } }`)
 */
export function createHyllaClient(opts?: {
  transport?: Transport;
}): HyllaClient {
  const transport: Transport =
    opts?.transport ??
    (isTauriRuntime()
      ? { kind: "tauri" }
      : { kind: "http", baseUrl: resolveFeApiUrl() });
  return new HyllaTransportClient(transport);
}
