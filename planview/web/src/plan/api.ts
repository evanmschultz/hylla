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

export interface PlanNode {
  id: string;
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
  /** A read-first page's numbered items. */
  items: ContextItem[];
  short: string | null;
  needsYou: boolean;
  answer: string[];
  answerPrompt: string | null;
  comments: PlanComment[];
  body: string[];
}

/** `blocked_by` is a wait (DL-469): drawn in its own style, never part of the chain or a column. */
export type EdgeKind = "contains" | "shapes" | "changes" | "mentions" | "blocked_by";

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
  md: string;
}

export class WriteError extends Error {
  readonly status: number;
  readonly problems: string[];
  constructor(status: number, message: string, problems: string[]) {
    super(message);
    this.status = status;
    this.problems = problems;
  }
}

export async function fetchGraph(): Promise<PlanData> {
  const res = await fetch("/api/graph", { cache: "no-store" });
  if (!res.ok) throw new Error(`The server answered ${res.status} for /api/graph.`);
  const data = (await res.json()) as PlanData;
  // A server started before these fields existed sends none; the box then shows
  // the full text alone instead of failing to draw.
  for (const n of data.nodes) {
    n.inShort ??= [];
    n.words ??= [];
    n.why ??= null;
    n.answerSoFar ??= [];
    n.missing ??= [];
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

export async function fetchHash(): Promise<string> {
  const res = await fetch("/api/hash", { cache: "no-store" });
  if (!res.ok) throw new Error(`The server answered ${res.status} for /api/hash.`);
  return ((await res.json()) as { hash: string }).hash;
}

/** The phone link (the LAN URL with its token), given only to the page on the Mac when the server runs with --lan. */
export async function fetchPhoneLink(): Promise<string | null> {
  const res = await fetch("/api/phone", { cache: "no-store" });
  if (!res.ok) return null;
  const url = ((await res.json()) as { url?: unknown }).url;
  return typeof url === "string" ? url : null;
}

export type WritePath = "/api/comment" | "/api/choose" | "/api/thought" | "/api/use" | "/api/build";

/** POSTs one write; resolves to the file's new hash, or throws a WriteError. */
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
