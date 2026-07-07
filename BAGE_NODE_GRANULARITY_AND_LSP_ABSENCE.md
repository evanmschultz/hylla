# Båge Addendum — Node Granularity, Edge Sourcing & LSP-Absence Strategy

> **Purpose.** Companion to `BAGE_INTEGRATION_PLAN_ADJUSTMENT.md`. It tells the Hylla
> (`polyglot-foundation`) rebuild how to build the graph over the **full file-type
> surface** Båge round-trips — not just the LSP-backed programming languages — and how
> to source **edges** when no Language Server exists for a file type. Authored 2026-06-02.
> Status: DESIGN — **pending dev confirmation** (see §5, which is a required checkpoint
> before the graph-build drop fires).
>
> This document is INPUT to a Hylla SPEC-revision drop; it does not itself amend SPEC.md.

---

## 0. Why this exists

Båge is a **file editor**, not a programming-language tool. It round-trips *every* file a
modern codebase contains — source, config, markup, docs, build files — and gives Hylla a
stable region anchor (`region_hash` + byte range) for each. Most of those file types have
**no Language Server**, and several have no rich grammar. The graph must still:

1. create **granular nodes** at every meaningful tree-sitter block (not only functions), and
2. resolve **edges** (references, calls, "this config names that symbol") even where no LSP
   can supply them.

This is **not** a Båge concern — Båge stays graph-agnostic and ID-blind. It is a **Hylla
graph-layer** concern, recorded here so the integration is built deliberately.

---

## 1. Båge's contribution (what the file side guarantees)

- **Every file type round-trips.** Båge parses with a real tree-sitter grammar where one is
  registered, and falls back to a **plain-text/line parser** where none exists (`.txt`, and
  any unknown extension). Either way a region is hashable, relocatable, and editable. The
  lack of a grammar never blocks editing — it only reduces structural granularity.
- **Stable anchors regardless of LSP.** `region_hash` (normalized bytes) + byte/line offsets
  identify and relocate a region with no language server in the loop. LSP rename is just one
  *input* that expands a single rename into many edits; its absence does not weaken the
  edit/verify model, only the automatic cross-reference expansion.
- **EditResult is emitted for every commit** (`ChangedStart/End`, `NewRegionHash`,
  `NewFileNormHash`, new line span). This is the signal Hylla uses to re-resolve the graph
  incrementally — see §4.

---

## 2. Node granularity — REQUIRED: block-level, not function-level

The graph build MUST create a node at **every named tree-sitter block**, not only
functions/methods/types. Hylla's value for memory/concurrency/lifecycle reasoning depends on
addressing constructs that are not declarations. At minimum, create nodes for:

- **Declarations** — packages/modules, imports, types/structs/interfaces/enums, consts/vars,
  functions/methods, fields.
- **Lifecycle & resource constructs** — `defer`/`with`/`try-finally`/`using` blocks,
  file open/close calls, acquire/release, `Close()`/`Drop`/destructor sites. (Needed so the
  graph can be navigated for **memory open/close** and **file open/close** pairing.)
- **Concurrency constructs** — goroutine/thread/task spawns, lock/unlock, channel ops,
  `async`/`await`, mutex acquire/release. (Needed for **concurrency** navigation.)
- **Control-flow blocks** where they carry meaning — loops, conditionals guarding a resource,
  scopes that bound a lifetime.
- **Config/markup structure** — for non-code files: top-level keys/tables (YAML/TOML),
  elements (XML/HTML), targets (Make/Just), stages/instructions (Dockerfile), headings
  (Markdown). These become nodes so a config value that *names a symbol* can be an edge
  endpoint (§3).

Granularity rule: if a construct is something an agent might navigate to, reason about, or
that participates in a lifecycle/concurrency pair, it gets a node. The tree-sitter CST
already exposes these; the build must not collapse them to function granularity.

---

## 3. Edge sourcing — three tiers (tree-sitter → LSP → LLM)

Nodes come from tree-sitter; **edges** are sourced in priority order:

1. **Tree-sitter (structural edges).** Containment, sibling/order, and same-file syntactic
   references the grammar exposes directly. Always available, cheapest, exact.
2. **LSP (semantic edges) — when a server exists.** Cross-file references, call graph,
   definitions, and rename-impact sets. This is the accurate tier for the ~11 LSP-backed
   languages (Go, Python, TS/TSX/JS, Rust, C/C++, C#, Java, Swift). Use it whenever present.
3. **LLM (inferred edges) — when no LSP exists, or across the code↔non-code boundary.** For
   config/markup/doc/build files (YAML, TOML, Dockerfile, Make, Just, Markdown, XML, plain
   text) there is no server that links a string in the file to a code symbol. Infer those
   edges with the LLM (or a heuristic name match where confidence is high), tagged with lower
   confidence than EXTRACTED/LSP edges so the graph records *how* each edge was derived.

The boundary case that matters most: **a non-code file references a code symbol** — a
Dockerfile `CMD` invoking a binary, a YAML config naming a handler/class, a Justfile calling
a script, a Markdown doc referencing a function. No LSP spans config→code, so those edges are
tier-3 (LLM/heuristic). When the referenced code symbol is later **renamed via Båge**, the
EditResult (§4) tells Hylla which symbol changed; Hylla must re-resolve and **flag the now-
stale tier-3 references** in the config/doc files for review (they will not auto-rewrite,
because no semantic tool guarantees the link).

---

## 4. Re-resolution on edit (incremental, NOT full enrichment)

- A Båge commit emits `EditResult`. Hylla consumes it to re-resolve **only** the affected
  nodes/edges structurally (re-parse the changed file leg, relocate via `region_hash`,
  recompute tier-1 edges, re-run LSP queries for tier-2 where a server exists, and mark
  tier-3 references touching a renamed symbol as stale).
- This incremental re-resolution **MUST NOT** trigger the full LLM enrichment pipeline. Full
  enrichment is a separate, explicit, batch-level call gated on all configured checks passing
  (lint/vet/test/race/format/memory) — per `BAGE_INTEGRATION_PLAN_ADJUSTMENT.md` §8b. Tier-3
  *edge inference* during incremental re-resolution is a narrow, targeted LLM call scoped to
  the changed symbol's references, not a corpus re-enrichment.

---

## 5. REQUIRED dev confirmation before the graph-build drop

Hylla-poly orchestration MUST confirm the following with the dev **before** building the
graph layer, and record the decisions:

- **5.1** Node granularity is **block-level** per §2 (the build emits nodes for lifecycle,
  concurrency, and config/markup constructs — not only funcs/methods/types). Confirm the
  exact construct list per language with the dev; §2 is the floor, not the ceiling.
- **5.2** The **three-tier edge model** (§3) is wired, including the **LLM-fallback edge
  source** for file types with no LSP and for the code↔non-code boundary, with per-edge
  provenance/confidence recorded.
- **5.3** The **stale-tier-3-reference flagging** on rename (§3/§4) is in scope, since this is
  how a config/doc that names a renamed symbol gets surfaced when no LSP can track it.
- **5.4** The **full file-type surface** (below) is covered by Båge round-trip + Hylla nodes,
  and the dev agrees which types need a real grammar vs. the text fallback.

This is a discuss-and-confirm gate, not an assumption. The lack of an LSP for most file types
is the norm, not the exception — design for tier-3 from the start.

---

## 6. Target file-type surface (round-trip + nodes)

A modern codebase's files Båge must round-trip and Hylla must node. **LSP-backed** = tier-2
edges available; **grammar** = structural nodes/edges via tree-sitter; **text fallback** =
line/byte round-trip with coarse nodes only.

- **LSP-backed languages:** Go, Python, TypeScript, TSX, JavaScript, Rust, C, C++, C#, Java,
  Swift. (Ruby: round-trip + nodes only — ruby-lsp does not functionally implement rename;
  no LSP rename tier.)
- **Structured non-code (grammar, tier-1 + tier-3 edges):** JSON, YAML, TOML, XML, HTML, CSS,
  SCSS, Markdown, Dockerfile, Makefile, Justfile, shell scripts, `.ini`/`.env`-class configs.
- **Text fallback (coarse round-trip):** `.txt`, license files, and any extension without a
  registered grammar. Editable + anchorable; nodes are file/section-coarse.

Coverage bar: every one of these round-trips losslessly and is exercised by a test. Where a
grammar is added, a structural round-trip + block-node test; where text fallback applies, a
byte-exact round-trip test.

---

## 7. The LSP-absence strategy, stated plainly

The absence of an LSP is the **common** case across a real repo, not a Ruby-specific edge.
The strategy:

1. **Never gate editing on an LSP.** Båge's region-anchored model works without one; an agent
   or Hylla supplies the target region + new text directly. This is already true today.
2. **Degrade edges, not nodes.** Tree-sitter still yields granular nodes for any grammar'd
   file; only the *semantic edge* tier is missing without an LSP. Fill it with LLM-inferred
   edges carrying explicit lower confidence — the graph stays navigable, and provenance makes
   the uncertainty visible rather than silent.
3. **Use the rename signal to find blind spots.** Because tier-3 references can't be tracked
   semantically, treat every Båge rename's EditResult as a trigger to re-scan tier-3 endpoints
   that named the old symbol and flag them. This converts "we can't track it" into "we surface
   it for review" — the honest behavior for an unverifiable link.
4. **Reserve full LLM enrichment for the gated batch pass.** Incremental edits do targeted,
   narrow inference only; the expensive corpus enrichment stays behind the all-checks-pass
   gate.
