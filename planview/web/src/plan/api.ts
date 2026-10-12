/** The plan graph as server.py sends it, and the writes it accepts. */

export interface PlanOption {
  label: string;
  /** The option's full words from the file. */
  text: string;
  /** Its first clause, for the card's one line. */
  short: string;
  changes: string[];
  /** The md gives this option no letter; the view numbers it. */
  numbered: boolean;
  /** What choosing it means in practice (DL-471 item 1); null when the file has none. */
  means: string | null;
  /** What it costs. */
  costs: string | null;
  /** What it opens or blocks. */
  opens: string | null;
  /** "Rec" and "Your answer", as the file marks them. */
  tags: string[];
}

export interface WordUsed {
  term: string;
  text: string;
}

/** One numbered item of a read-first page, with its own plain fields. */
export interface ContextItem {
  title: string;
  group: string | null;
  inShort: string[];
  words: WordUsed[];
  why: string | null;
  answerSoFar: string[];
  missing: string[];
}

export interface PlanComment {
  author: string;
  time: string;
  text: string;
}

/** A `**Touches plan:**` link: the node in another md this one meets. */
export interface TouchLink {
  file: string;
  /** The anchor in that file. */
  id: string;
  label: string;
  /** The served md it lands in; null when that file is not served. */
  src: string | null;
  title: string | null;
}

/** A node in another md whose Touches plan line names this one. */
export interface TouchedBy {
  file: string;
  id: string;
  src: string;
  label: string;
  title: string;
}

/** One md the server serves, as its own graph. */
export interface SourceInfo {
  key: string;
  label: string;
  file: string;
  hash: string;
}

export interface PlanNode {
  /** The id on screen: the md's own anchor, or `src:anchor` when every md is shown. */
  id: string;
  /** The md this node lives in; its writes go there. */
  src: string;
  /** Its anchor inside that md. */
  local: string;
  /** That md's file name. */
  file: string;
  touches: TouchLink[];
  touchedBy: TouchedBy[];
  /** "context": a read-first page (the whole picture, the 4/4, the look-ups), never a choice. */
  kind: "context" | "group" | "decision";
  ident: string | null;
  title: string;
  line: number;
  parent: string | null;
  question: string | null;
  questionFromMap: boolean;
  options: PlanOption[];
  /** Unlettered phrases on the Options line that no explanation names. */
  optionsLeftOut: string[];
  rec: string[];
  /** The Recommended box's first lines; they always read alone (DL-471). */
  recShown: string[];
  /** The Rec's own lines shown after its Why. */
  recMore: string[];
  /** "rec": the file's Rec line · "card": the Rec option stands in · "map": the Map's Rec cell. */
  recFrom: "rec" | "card" | "map" | null;
  /** Why the box does not show the file's own Rec line; null when it does. */
  recFallback: string | null;
  /** "In short:" and its sub-bullets, as Markdown lines. */
  inShort: string[];
  /** "Words used:", the small glossary. */
  words: WordUsed[];
  /** The Rec's *Why:* line. */
  why: string | null;
  /** "Your answer so far:" and its sub-bullets. */
  answerSoFar: string[];
  /** "Missing to decide:" and its sub-bullets, as Markdown lines. */
  missing: string[];
  /** "Unblocks:" and its sub-bullets: what answering it lets start, in the md's words. */
  unblocks: string[];
  /** A read-first page's numbered items. */
  items: ContextItem[];
  short: string | null;
  needsYou: boolean;
  answer: string[];
  answerPrompt: string | null;
  comments: PlanComment[];
  body: string[];
}

/**
 * `blocked_by` is a wait (DL-469): drawn in its own style, never part of the
 * chain or a column. `touches` joins two md files, and exists only when both
 * are shown: its own style too, never a column or part of the chain.
 */
export type EdgeKind = "contains" | "shapes" | "changes" | "mentions" | "blocked_by" | "touches";

export interface PlanEdge {
  from: string;
  to: string;
  kind: EdgeKind;
  option?: string;
}

export interface PlanData {
  nodes: PlanNode[];
  edges: PlanEdge[];
  check: {
    ok: boolean;
    counts: Record<string, number>;
    problems: string[];
  };
  hash: string;
  /** Each served md's hash: a write names the file it goes to and that file's hash. */
  hashes: Record<string, string>;
  md: string;
  /** The md shown, or "both". */
  view: string;
  sources: SourceInfo[];
}

export const BOTH = "both";

export class WriteError extends Error {
  readonly status: number;
  readonly problems: string[];
  constructor(status: number, message: string, problems: string[]) {
    super(message);
    this.status = status;
    this.problems = problems;
  }
}

export class ViewMissing extends Error {}

/** `view`: a served md's key, "both", or null for the server's first md. */
export async function fetchGraph(view: string | null): Promise<PlanData> {
  const url = view === null ? "/api/graph" : `/api/graph?view=${encodeURIComponent(view)}`;
  const res = await fetch(url, { cache: "no-store" });
  if (res.status === 404 && view !== null) throw new ViewMissing(`The server serves no md called “${view}”.`);
  if (!res.ok) throw new Error(`The server answered ${res.status} for /api/graph.`);
  const data = (await res.json()) as PlanData;
  // A server started before several md files existed sends one file and none
  // of these fields: the page then draws that one file.
  const only = data.md?.split("/").pop() ?? "";
  data.view ??= "";
  data.hashes ??= { [data.view]: data.hash };
  data.sources ??= [{ key: data.view, label: only, file: only, hash: data.hash }];
  // A server started before these fields existed sends none; the box then shows
  // the full text alone instead of failing to draw.
  for (const n of data.nodes) {
    n.src ??= data.view;
    n.local ??= n.id;
    n.file ??= only;
    n.touches ??= [];
    n.touchedBy ??= [];
    n.inShort ??= [];
    n.words ??= [];
    n.why ??= null;
    n.answerSoFar ??= [];
    n.missing ??= [];
    n.unblocks ??= [];
    n.items ??= [];
    n.optionsLeftOut ??= [];
    if (n.recShown === undefined) {
      n.recShown = n.rec.slice(0, 1);
      n.recMore = n.rec.slice(1);
      n.recFrom = n.rec.length > 0 ? "rec" : null;
    }
    n.recFallback ??= null;
    for (const o of n.options) {
      o.means ??= null;
      o.costs ??= null;
      o.opens ??= null;
      o.tags ??= [];
      o.short ??= o.text;
    }
  }
  return data;
}

/** Every served md's hash, keyed as the graph's `hashes`. */
export async function fetchHashes(): Promise<Record<string, string>> {
  const res = await fetch("/api/hash", { cache: "no-store" });
  if (!res.ok) throw new Error(`The server answered ${res.status} for /api/hash.`);
  const body = (await res.json()) as { hash: string; hashes?: Record<string, string> };
  return body.hashes ?? { "": body.hash };
}

/** The phone links, given only to the page on the Mac when the server runs with --lan or --tailnet. */
export interface PhoneLink {
  /** The plan view, with its token. */
  url: string;
  /** The graph prototype under /graph/, when the server serves one. */
  graph: string | null;
  /** Which network the links reach the Mac over; the panel's words follow it. */
  network: "lan" | "tailnet";
}

export async function fetchPhoneLink(): Promise<PhoneLink | null> {
  const res = await fetch("/api/phone", { cache: "no-store" });
  if (!res.ok) return null;
  const body = (await res.json()) as { url?: unknown; graph?: unknown; network?: unknown };
  if (typeof body.url !== "string") return null;
  return {
    url: body.url,
    graph: typeof body.graph === "string" ? body.graph : null,
    network: body.network === "tailnet" ? "tailnet" : "lan",
  };
}

export type WritePath = "/api/comment" | "/api/choose" | "/api/thought" | "/api/use" | "/api/build";

/**
 * Saves a picture beside the md named by `src`. Resolves to its path from
 * that md's folder, for a Markdown image link; throws a WriteError with the
 * server's reason (not a picture, over the size limit) otherwise.
 */
export async function postPicture(src: string, pic: { name: string; type: string; data: string }): Promise<string> {
  let res: Response;
  try {
    res = await fetch("/api/picture", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ src: src || undefined, ...pic }),
    });
  } catch (err) {
    throw new WriteError(0, `The server did not answer: ${String(err)}`, []);
  }
  const payload = (await res.json().catch(() => ({}))) as { path?: string; error?: string };
  if (!res.ok || typeof payload.path !== "string") {
    throw new WriteError(res.status, payload.error ?? `The server answered ${res.status}.`, []);
  }
  return payload.path;
}

/** POSTs one write; `body.src` names the md it goes to. Resolves to that file's new hash, or throws a WriteError. */
export async function postWrite(
  path: WritePath,
  body: Record<string, string | undefined>,
): Promise<string> {
  let res: Response;
  try {
    res = await fetch(path, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
  } catch (err) {
    throw new WriteError(0, `The server did not answer: ${String(err)}`, []);
  }
  const payload = (await res.json().catch(() => ({}))) as {
    hash?: string;
    error?: string;
    problems?: string[];
  };
  if (!res.ok || typeof payload.hash !== "string") {
    throw new WriteError(
      res.status,
      payload.error ?? `The server answered ${res.status}.`,
      payload.problems ?? [],
    );
  }
  return payload.hash;
}
