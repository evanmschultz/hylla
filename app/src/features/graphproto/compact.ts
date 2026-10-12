/**
 * Shapes the prototype's two real sources into the small files the page loads.
 *
 * Runs at build time inside `vite.config.ts`, so it imports nothing: the config
 * is bundled on its own and cannot resolve the app's `@/` aliases.
 *
 * Every row a source holds is either kept or counted under `left_out` with its
 * reason. Nothing is dropped unsaid (NO SILENT CAPS).
 */

/** One code node: `[id, name, kind, area, file]`. */
export type CodeNodeRow = [string, string, string, string, string];
/** One code edge: `[from index, to index, relation index]`. `from` relies on `to`. */
export type CodeEdgeRow = [number, number, number];

/**
 * Where the code graph came from. Neither carries a Hylla summary: graphify
 * reads structure only, and a Hylla structural ingest embeds and summarises
 * nothing (DL-320 item 4).
 */
export type CodeOrigin = "graphify" | "hylla-structural";

/** The words the page shows for each origin. */
export const CODE_ORIGIN_LABEL: Record<CodeOrigin, string> = {
  graphify: "graphify structure",
  "hylla-structural": "structural only",
};

export interface CodeFile {
  origin: CodeOrigin;
  source: string;
  built_at_commit: string | null;
  nodes: CodeNodeRow[];
  edges: CodeEdgeRow[];
  relations: string[];
  left_out: { reason: string; nodes: number; edges: number }[];
}

export interface BoardOption {
  label: string;
  short: string;
  text: string;
  rec: boolean;
  /** Decisions this option would change if chosen. */
  changes: string[];
}

export interface BoardNode {
  id: string;
  ident: string | null;
  title: string;
  section: string | null;
  question: string | null;
  needs_you: boolean;
  answered: boolean;
  unblocks: string[];
  in_short: string | null;
  options: BoardOption[];
}

export interface BoardFile {
  source: string;
  sections: { id: string; title: string }[];
  nodes: BoardNode[];
  /** `[from, to]`: `from` relies on `to` (its answer depends on `to`'s). */
  edges: [string, string][];
  left_out: { reason: string; nodes: number; edges: number }[];
}

type Json = Record<string, unknown>;

function str(v: unknown): string {
  return typeof v === "string" ? v : "";
}

function fail(what: string): never {
  throw new Error(`graph prototype data: ${what}`);
}

/** What a code node is, from the fields graphify writes. */
export function codeKind(node: Json): string {
  const file = str(node.source_file);
  const label = str(node.label);
  if (file === "") return "unresolved";
  if (node._callable_class === true) return "type";
  // graphify names every function and method it parsed `name()`.
  if (node._callable === true || label.endsWith("()")) return "function";
  if (file.endsWith(`/${label}`) || file === label) return "file";
  if (node.type === "package" || node.type === "namespace") return "module";
  if (/^[A-Z][A-Z0-9_]+$/.test(label)) return "constant";
  if (/^[A-Z]/.test(label)) return "type";
  return "value";
}

/** Where a code node lives: a crate, an app area, or the top folder. */
export function codeArea(file: string): string {
  if (file === "") return "unresolved";
  const parts = file.split("/");
  if (parts[0] === "crates" && parts[1]) return parts[1];
  if (parts[0] === "app" && parts[1] === "src-tauri") return "app/src-tauri";
  if (parts[0] === "app" && parts[1] === "src" && parts[2]) {
    return parts[2] === "features" || parts[2] === "modules"
      ? `app/${parts[3] ?? parts[2]}`
      : `app/${parts[2]}`;
  }
  if (parts[0] === "mobile" && parts[1] === "src-tauri")
    return "mobile/src-tauri";
  return parts.length > 1 ? parts[0] : "root files";
}

/** graphify's `graph.json` → the code tab's file. Only `file_type: code` is kept. */
export function compactCode(raw: unknown, source: string): CodeFile {
  const g = raw as Json;
  if (!Array.isArray(g.nodes) || !Array.isArray(g.links))
    fail(`${source} has no nodes/links arrays`);
  const nodes: CodeNodeRow[] = [];
  const index = new Map<string, number>();
  const leftNodes = new Map<string, number>();
  for (const n of g.nodes as Json[]) {
    const id = str(n.id);
    if (id === "") fail(`${source} holds a node with no id`);
    const type = str(n.file_type) || "none";
    if (type !== "code") {
      leftNodes.set(type, (leftNodes.get(type) ?? 0) + 1);
      continue;
    }
    index.set(id, nodes.length);
    const file = str(n.source_file);
    nodes.push([id, str(n.label) || id, codeKind(n), codeArea(file), file]);
  }
  const relations: string[] = [];
  const relIndex = new Map<string, number>();
  const edges: CodeEdgeRow[] = [];
  let leftEdges = 0;
  let selfLoops = 0;
  for (const l of g.links as Json[]) {
    const s = index.get(str(l.source));
    const t = index.get(str(l.target));
    if (s === undefined || t === undefined) {
      leftEdges += 1;
      continue;
    }
    if (s === t) {
      selfLoops += 1;
      continue;
    }
    const rel = str(l.relation) || "related";
    let r = relIndex.get(rel);
    if (r === undefined) {
      r = relations.length;
      relations.push(rel);
      relIndex.set(rel, r);
    }
    edges.push([s, t, r]);
  }
  const left_out = [...leftNodes]
    .sort((a, b) => b[1] - a[1])
    .map(([type, count]) => ({
      reason: `not code (${type})`,
      nodes: count,
      edges: 0,
    }));
  if (leftEdges > 0)
    left_out.push({
      reason: "an end is not code",
      nodes: 0,
      edges: leftEdges,
    });
  if (selfLoops > 0)
    left_out.push({ reason: "points at itself", nodes: 0, edges: selfLoops });
  return {
    origin: "graphify",
    source,
    built_at_commit:
      typeof g.built_at_commit === "string" ? g.built_at_commit : null,
    nodes,
    edges,
    relations,
    left_out,
  };
}

/**
 * The plan view's build of PLANNING.md → the board tab's file. Decisions are the
 * nodes; a `shapes` line is the edge; sections colour the nodes.
 */
export function compactBoard(raw: unknown, source: string): BoardFile {
  const g = raw as Json;
  if (!Array.isArray(g.nodes) || !Array.isArray(g.edges))
    fail(`${source} has no nodes/edges arrays`);
  const all = g.nodes as Json[];
  const sections = all
    .filter((n) => n.kind === "group")
    .map((n) => ({ id: str(n.id), title: str(n.title) }));
  const decisions = all.filter((n) => n.kind === "decision");
  const ids = new Set(decisions.map((n) => str(n.id)));
  const nodes: BoardNode[] = decisions.map((n) => ({
    id: str(n.id),
    ident: typeof n.ident === "string" ? n.ident : null,
    title: str(n.title),
    section: typeof n.parent === "string" ? n.parent : null,
    question: typeof n.question === "string" ? n.question : null,
    needs_you: n.needsYou === true,
    answered: Array.isArray(n.answer) && n.answer.length > 0,
    unblocks: Array.isArray(n.unblocks) ? n.unblocks.map(str) : [],
    in_short: Array.isArray(n.inShort)
      ? n.inShort.map(str).join(" ") || null
      : typeof n.inShort === "string"
        ? n.inShort
        : null,
    options: (Array.isArray(n.options) ? (n.options as Json[]) : []).map(
      (o) => ({
        label: str(o.label),
        short: str(o.short),
        text: str(o.text),
        rec: Array.isArray(o.tags) && o.tags.includes("Rec"),
        changes: (Array.isArray(o.changes) ? o.changes.map(str) : []).filter(
          (id) => ids.has(id),
        ),
      }),
    ),
  }));
  const edges: [string, string][] = [];
  const skipped = new Map<string, number>();
  for (const e of g.edges as Json[]) {
    const kind = str(e.kind);
    const from = str(e.from);
    const to = str(e.to);
    if (kind !== "shapes") {
      skipped.set(kind, (skipped.get(kind) ?? 0) + 1);
      continue;
    }
    if (!ids.has(from) || !ids.has(to)) {
      skipped.set(
        "shapes from a page or section",
        (skipped.get("shapes from a page or section") ?? 0) + 1,
      );
      continue;
    }
    // A `shapes` line sits on the node that is UP; the target's answer relies on it.
    edges.push([to, from]);
  }
  const notDecisions = all.length - decisions.length;
  const left_out = [
    {
      reason: "sections and read-first pages (shown as colour, not nodes)",
      nodes: notDecisions,
      edges: 0,
    },
    ...[...skipped].map(([kind, count]) => ({
      reason:
        kind === "changes"
          ? "changes (shown when you preview an option)"
          : kind === "contains"
            ? "contains (shown as the section colour)"
            : kind,
      nodes: 0,
      edges: count,
    })),
  ];
  return { source, sections, nodes, edges, left_out };
}
