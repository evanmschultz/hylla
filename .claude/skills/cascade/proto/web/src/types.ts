/**
 * Mirrors proto/project.py and proto/server.py. A shape here that drifts from the
 * Python side is a defect here: the server is the authority for both.
 */

/** Bucket names come from advance.classify's keys at runtime; never a closed set here. */
export type BucketName = string;

export interface CascadeSummary {
  readonly name: string;
  readonly total: number;
  readonly buckets: Readonly<Record<BucketName, readonly string[]>>;
}

export interface EscalatedEntry {
  readonly cascade: string;
  readonly id: string;
  readonly title: string;
  readonly receiver: string;
  /** The receiver after the server's principal aliasing — what "for me" is decided on. */
  readonly principal: string;
  readonly body: string;
  readonly ts: string;
}

export interface BoardData {
  readonly cascades: readonly CascadeSummary[];
  readonly escalated: readonly EscalatedEntry[];
  readonly columns: readonly BucketName[];
}

export type GraphEdgeKind = "blocked_by" | "parent" | "twin_of" | "supersedes";

export interface GraphNode {
  readonly id: string;
  readonly cascade: string;
  readonly title: string;
  readonly kind: string;
  readonly structural_type: string;
  readonly status: string;
  readonly bucket: BucketName | null;
  readonly risky: boolean;
  readonly degree: number;
}

export interface GraphEdge {
  readonly source: string;
  readonly target: string;
  readonly kind: GraphEdgeKind;
}

export interface GraphData {
  readonly nodes: readonly GraphNode[];
  readonly edges: readonly GraphEdge[];
}

export interface CommentEntry {
  readonly ts: string;
  readonly author: string;
  readonly body: string;
}

export interface Sizing {
  readonly prod_symbols?: number;
  readonly prod_loc?: number;
  readonly test_loc?: number;
  readonly prod_files?: number;
}

/** `error` absent is what separates a record from a refusal; see NodeResponse. */
export interface NodeRecord {
  readonly error?: undefined;
  readonly id: string;
  readonly cascade?: string;
  readonly title?: string;
  readonly kind?: string;
  readonly structural_type?: string;
  readonly status?: string;
  readonly parent?: string | null;
  readonly blocked_by?: readonly string[];
  readonly target_id?: string | null;
  readonly superseded_by?: string | null;
  readonly discharged?: boolean;
  readonly risky?: boolean;
  readonly lens?: string | null;
  readonly qa_phase?: string | null;
  readonly verdict?: string | null;
  readonly outcome?: string | null;
  readonly objective?: string;
  readonly acceptance?: readonly string[];
  readonly validation_plan?: readonly string[];
  readonly unknowns?: readonly string[];
  readonly seams?: readonly string[];
  readonly paths?: readonly string[];
  readonly crates?: readonly string[];
  readonly evidence?: readonly string[];
  readonly sizing?: Sizing;
  readonly ts?: string;
  readonly comments: readonly CommentEntry[];
}

export interface NodeFetchError {
  readonly error: string;
}

/** Discriminated on `error`: project.node returns the record or {"error": ...}. */
export type NodeResponse = NodeRecord | NodeFetchError;

export function isNodeFetchError(r: NodeResponse): r is NodeFetchError {
  return typeof r.error === "string";
}

/** Order the node panel renders scalar/list fields in. */
export const NODE_FIELD_ORDER: readonly (keyof NodeRecord)[] = [
  "status",
  "kind",
  "structural_type",
  "lens",
  "qa_phase",
  "verdict",
  "outcome",
  "risky",
  "discharged",
  "parent",
  "target_id",
  "superseded_by",
  "blocked_by",
  "ts",
  "objective",
  "acceptance",
  "validation_plan",
  "unknowns",
  "seams",
  "paths",
  "crates",
  "evidence",
];

export interface NodeTouch {
  readonly cascade: string;
  readonly id: string;
}

export interface PingPayload {
  readonly ts?: string;
}

/** One SSE stream carries all of these, discriminated by the `event:` field. */
export type SseEvent =
  | { readonly type: "board"; readonly payload: BoardData }
  | { readonly type: "graph"; readonly payload: GraphData }
  | { readonly type: "node"; readonly payload: NodeTouch }
  | { readonly type: "ping"; readonly payload: PingPayload };

export type SseEventType = SseEvent["type"];

export const SSE_EVENT_TYPES: readonly SseEventType[] = ["board", "graph", "node", "ping"];

export interface CommentPost {
  readonly cascade: string;
  readonly id: string;
  readonly body: string;
  readonly author: string;
  readonly receiver: string | null;
  readonly escalate: boolean;
}

export interface CommentResult {
  readonly ok: boolean;
  /** The server's own message, shown verbatim. Never reworded by the client. */
  readonly message: string;
}

/**
 * The graph module plugs in here. app.ts never imports the renderer, so the
 * renderer's dependencies stay out of the shell's module graph.
 */
export interface GraphHandlers {
  mount(container: HTMLElement): void;
  update(data: GraphData): void;
  focus?(cascade: string, nodeId: string): void;
  resize?(): void;
  destroy?(): void;
}

export type GraphRegistrar = (handlers: GraphHandlers) => void;

declare global {
  interface Window {
    /** app.ts publishes this; graph.ts calls it on load. */
    registerGraph?: GraphRegistrar;
    /** Set by app.ts so graph.ts can open the shared node panel. */
    openCascadeNode?: (cascade: string, id: string) => void;
  }
}

// ---------------------------------------------------------------------------
// Runtime narrowing. JSON crosses the wire untyped; nothing below trusts it.
// ---------------------------------------------------------------------------

export function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function str(v: unknown, fallback = ""): string {
  return typeof v === "string" ? v : fallback;
}

function num(v: unknown, fallback = 0): number {
  return typeof v === "number" && Number.isFinite(v) ? v : fallback;
}

function strList(v: unknown): string[] {
  return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
}

function optStrList(v: unknown): string[] | undefined {
  return Array.isArray(v) ? strList(v) : undefined;
}

function optStr(v: unknown): string | undefined {
  return typeof v === "string" ? v : undefined;
}

function optNullStr(v: unknown): string | null | undefined {
  if (v === null) return null;
  return typeof v === "string" ? v : undefined;
}

function optBool(v: unknown): boolean | undefined {
  return typeof v === "boolean" ? v : undefined;
}

export function parseBoardData(v: unknown): BoardData | null {
  if (!isObject(v)) return null;
  // A BOARD ALWAYS CARRIES `columns`; anything without it is a different message wearing this
  // shape. Defaulting the arrays empty let a node-touch event render as a board with no work in
  // it, so posting a comment blanked the view behind it — the one action the tool exists for.
  if (!Array.isArray(v["columns"])) return null;
  const rawCascades = Array.isArray(v["cascades"]) ? v["cascades"] : [];
  const cascades: CascadeSummary[] = [];
  for (const entry of rawCascades) {
    if (!isObject(entry)) continue;
    const bucketsRaw = entry["buckets"];
    const buckets: Record<string, readonly string[]> = {};
    if (isObject(bucketsRaw)) {
      for (const [key, ids] of Object.entries(bucketsRaw)) buckets[key] = strList(ids);
    }
    cascades.push({ name: str(entry["name"]), total: num(entry["total"]), buckets });
  }

  const rawEscalated = Array.isArray(v["escalated"]) ? v["escalated"] : [];
  const escalated: EscalatedEntry[] = [];
  for (const entry of rawEscalated) {
    if (!isObject(entry)) continue;
    escalated.push({
      cascade: str(entry["cascade"]),
      id: str(entry["id"]),
      title: str(entry["title"]),
      receiver: str(entry["receiver"]),
      principal: str(entry["principal"]),
      body: str(entry["body"]),
      ts: str(entry["ts"]),
    });
  }

  return { cascades, escalated, columns: strList(v["columns"]) };
}

const EDGE_KINDS: readonly GraphEdgeKind[] = ["blocked_by", "parent", "twin_of", "supersedes"];

function parseEdgeKind(v: unknown): GraphEdgeKind | null {
  for (const k of EDGE_KINDS) if (v === k) return k;
  return null;
}

export function parseGraphData(v: unknown): GraphData | null {
  if (!isObject(v)) return null;
  const nodes: GraphNode[] = [];
  const rawNodes = Array.isArray(v["nodes"]) ? v["nodes"] : [];
  for (const entry of rawNodes) {
    if (!isObject(entry)) continue;
    const bucket = entry["bucket"];
    nodes.push({
      id: str(entry["id"]),
      cascade: str(entry["cascade"]),
      title: str(entry["title"]),
      kind: str(entry["kind"]),
      structural_type: str(entry["structural_type"]),
      status: str(entry["status"]),
      bucket: typeof bucket === "string" ? bucket : null,
      risky: entry["risky"] === true,
      degree: num(entry["degree"]),
    });
  }
  const edges: GraphEdge[] = [];
  const rawEdges = Array.isArray(v["edges"]) ? v["edges"] : [];
  for (const entry of rawEdges) {
    if (!isObject(entry)) continue;
    const kind = parseEdgeKind(entry["kind"]);
    if (kind === null) continue;
    edges.push({ source: str(entry["source"]), target: str(entry["target"]), kind });
  }
  return { nodes, edges };
}

export function parseNodeResponse(v: unknown): NodeResponse {
  if (!isObject(v)) return { error: "malformed response from /api/node" };
  const err = v["error"];
  if (typeof err === "string") return { error: err };

  const comments: CommentEntry[] = [];
  const rawComments = Array.isArray(v["comments"]) ? v["comments"] : [];
  for (const entry of rawComments) {
    if (!isObject(entry)) continue;
    comments.push({
      ts: str(entry["ts"]),
      author: str(entry["author"]),
      body: str(entry["body"]),
    });
  }

  const sizingRaw = v["sizing"];
  let sizing: Sizing | undefined;
  if (isObject(sizingRaw)) {
    sizing = {
      prod_symbols: num(sizingRaw["prod_symbols"]),
      prod_loc: num(sizingRaw["prod_loc"]),
      test_loc: num(sizingRaw["test_loc"]),
      prod_files: num(sizingRaw["prod_files"]),
    };
  }

  const rec: NodeRecord = {
    id: str(v["id"]),
    cascade: optStr(v["cascade"]),
    title: optStr(v["title"]),
    kind: optStr(v["kind"]),
    structural_type: optStr(v["structural_type"]),
    status: optStr(v["status"]),
    parent: optNullStr(v["parent"]),
    blocked_by: optStrList(v["blocked_by"]),
    target_id: optNullStr(v["target_id"]),
    superseded_by: optNullStr(v["superseded_by"]),
    discharged: optBool(v["discharged"]),
    risky: optBool(v["risky"]),
    lens: optNullStr(v["lens"]),
    qa_phase: optNullStr(v["qa_phase"]),
    verdict: optNullStr(v["verdict"]),
    outcome: optNullStr(v["outcome"]),
    objective: optStr(v["objective"]),
    acceptance: optStrList(v["acceptance"]),
    validation_plan: optStrList(v["validation_plan"]),
    unknowns: optStrList(v["unknowns"]),
    seams: optStrList(v["seams"]),
    paths: optStrList(v["paths"]),
    crates: optStrList(v["crates"]),
    evidence: optStrList(v["evidence"]),
    sizing,
    ts: optStr(v["ts"]),
    comments,
  };
  return rec;
}

export function parseCommentResult(status: number, v: unknown): CommentResult {
  if (isObject(v)) {
    const message = str(v["message"], str(v["error"], ""));
    const ok = v["ok"] === true;
    if (message !== "") return { ok, message };
    return { ok, message: ok ? "recorded" : `HTTP ${String(status)}` };
  }
  return { ok: false, message: `HTTP ${String(status)}: unparseable response` };
}

export function parseNodeTouch(v: unknown): NodeTouch | null {
  if (!isObject(v)) return null;
  const cascade = optStr(v["cascade"]);
  const id = optStr(v["id"]);
  if (cascade === undefined || id === undefined) return null;
  return { cascade, id };
}
