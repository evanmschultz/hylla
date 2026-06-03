# Båge Integration — Hylla Plan Adjustment (SPEC deltas)

> **Purpose.** This file tells the Hylla (`polyglot-foundation`) rebuild how to adjust its
> SPEC + drop plan so that **Båge** — the bidirectional code-graph round-trip file editor
> (repo `github.com/hylla-io/bage`) — plugs in cleanly and the hard invariant holds:
> **there is never separate state in the Hylla DB and the actual files.**
>
> Companion docs: `bage/main/HYLLA_NODE_CONTRACT.md` (the read contract — already absorbed
> into Hylla `SPEC.md` §6.7), `bage/main/code_graph_architecture.md` (Båge internals),
> `bage/main/docs/adr/0001-bage-architecture.md` + `0002-parser-engine.md` (the decisions
> this file operationalizes). Authored 2026-06-01. Status: DESIGN — pending Hylla SPEC
> amendment.
>
> This document is INPUT to a Hylla SPEC-revision drop; it does not itself amend SPEC.md.

---

## 0. Mental model (the shared invariant)

- **Files are the source of truth. The graph is a reconcilable projection.** Båge owns the
  file/write side; Hylla owns the graph/read side. In **integrated mode** Hylla links Båge
  as a Go library (Hylla → Båge; never the reverse) and statically links it into the Hylla
  binary. In **standalone mode** Båge edits files + LSP with no graph at all.
- **One MCP edit entrypoint, one process, one transaction.** An agent's GDD edit lands in
  both the graph and the files as a single all-or-nothing operation, coordinated in-process.
- **Båge is locator-addressed / ID-blind.** Båge sees only `(file_path, byte_range, hashes)`
  + LSP ops. Hylla constructs and owns all node IDs and translates node-ID ↔ locator at the
  coordinator boundary.

---

## 1. The dual-write coordinator + two-phase API (NEW)

Hylla hosts the **coordinator** (it owns the graph leg and the single MCP edit tool). Both
legs expose **`Prepare` / `Commit` / `Rollback`**. Sequence per edit:

1. Write a durable **WAL / edit-intent log** entry (the edit + original bytes + expected
   before/after hashes), `fsync`. **Storage: a plain file** (Hylla SPEC §1.1.13 forbids
   SQLite — the WAL is filesystem-as-files, consistent with that).
2. `bage.Prepare` — apply the edit to an in-memory buffer, stage to a **sibling temp file**
   in the same directory, run the project's configured **formatter + linters** (§7 below),
   parse the **CST from the formatted bytes**, return `{changed_byte_range, new_raw_hash,
   new_norm_hash, cst_delta}`. Parse-error (tree-sitter `ERROR`/`MISSING` over non-ws) →
   Prepare fails, nothing staged.
3. `graph.Prepare` — stage node/edge updates from the CST delta.
4. `bage.Commit` — atomic temp→rename. `graph.Commit` — DQL mutation.
5. On **handled failure**: restore the file from the WAL, abort the graph transition, return
   a clean synchronous failure. On **crash**: replay the WAL on restart and converge the
   graph to the files.
6. **Ordering is file-first** so the projection never leads the truth.

**SPEC actions:** NEW § "GDD dual-write coordinator" naming the 2-phase contract + WAL +
file-first ordering + handled-vs-crash rollback semantics. The mode-3 parse-error
auto-rollback already at §1562 becomes a special case of `bage.Prepare` failing.

---

## 2. Two-hash drift gate — REPLACES single normalized hash (§6.7.5)

SPEC §6.7.5 currently mandates **one** normalized `file_content_hash`/`region_hash`. A
byte-offset locator **cannot** survive whitespace normalization (strip one trailing space
and every later offset shifts). So:

- **`raw_hash`** (xxHash64 of raw file bytes) — the **byte-offset-validity gate**. Any raw
  change invalidates offsets.
- **`norm_hash`** (xxHash64 of LF/BOM/trailing-ws-normalized bytes) — a **drift
  classifier**: `raw` mismatch + `norm` match ⇒ whitespace-only drift ⇒ cheap re-resolve
  from the graph; `norm` mismatch ⇒ real content drift ⇒ re-ground or reject.

`cespare/xxhash/v2` is already a Hylla dependency. **SPEC action:** amend §6.7.5 to persist
**both** hashes with the documented normalization, and amend the §6.7 falsifiable invariants
accordingly (a consumer trusting a byte range without a matching **raw** hash is the
violation).

---

## 3. Parser ownership — Hylla consumes Båge's ParserPort (reshapes §6)

To guarantee graph==file by construction, the post-edit CST must be produced **once**, by
**one** parser. Decision: the shared parser is a **subsystem in Båge behind a `ParserPort`**
(contract = byte-range-located CST + incremental reparse + queries). **Hylla consumes that
port** for ingest of byte-addressable formats instead of owning a second tree-sitter parser.

- **SPEC action:** §6 ("Polyglot tree-sitter ingestion") changes from "Hylla owns the
  tree-sitter engine" to "Hylla consumes Båge's `ParserPort`." `StructuralMapper` /
  `RefResolver` stay Hylla's; the *parse + locator production* is Båge's.
- **Engine (ADR-0002 — DECIDED):** the official `github.com/tree-sitter/go-tree-sitter` CGO
  bindings, for **both Båge and Hylla**, behind the `ParserPort`; cross-compiled via `zig cc`.
  gotreesitter/WASM were considered and rejected (unaudited / immature). This is the chosen
  engine, not a placeholder.

### 3.1 The CGO tenet conflict — Hylla team must decide (LOAD-BEARING)

SPEC §1.1.2 mandates tree-sitter; SPEC §1.1.12 forbids **any CGO** in the Hylla Go binary;
the official binding **is CGO**. These already contradict each other, independently of Båge.
Since Båge links into Hylla, its parser's CGO becomes Hylla's CGO.

- **DECISION (dev, 2026-06-01):** Hylla uses the official CGO tree-sitter bindings, same as
  Båge. Therefore **amend §1.1.12** to decouple its two goals — keep "single static binary,
  no runtime shared-lib dependency" (satisfied by static linking) and **drop the blanket
  "no CGO at build time."** Cross-compile via `zig cc`. gotreesitter/WASM are not planned.
- This is the load-bearing SPEC amendment for the Hylla rebuild's parser drops.

---

## 4. Mode 3 rehomed to Båge

The deferred "mode 3 (Hylla-applied edits)" editor-adapter work (GDD notes Part VIII;
SPEC §1.1.3) is **Båge's scope**, not Hylla-native per-language editor primitives.

- **SPEC action:** `file_write_mode=hylla-applied` means "Hylla's coordinator delegates the
  file leg to the linked-in Båge library, then incrementally re-ingests." Mode-3 invariants
  already in SPEC (e.g. §1562 parse-error rollback) are **implemented by Båge**. Remove the
  "6–12 months of Hylla editor-adapter work" framing; it's Båge.

---

## 5. Node identity under rename — versioned bulk transition (verify § identity + time-travel)

Node identity is **path-based and unique** (Go: `path/to/package/<block-name>`; Python
includes the module file; the file path is a node field) and **intentionally NOT stable
across rename** — by design, leaning on Hylla's time-travel model.

A symbol rename (driven by Båge's LSP `WorkspaceEdit`, which enumerates every reference
site) is a **versioned bulk transition**, surgical and bounded by that reference set — **no
full re-ingest**:

- The **renamed declaration** node: close `version_end` on the old identity, open a new
  node version under the new path-based ID; **migrate its edges into the transition** (old
  edges closed, new edges opened against the new node version) — never orphaned.
- Every **referencing** node: identity unchanged, but a **new content version** (its
  call-site text changed). Do NOT re-identify referencers.
- Identity transition + locator refresh (`byte_range`, `raw_hash`, `norm_hash` from Båge's
  Prepare result) land in the **same commit**.

- **VERIFY against Hylla's current plan:** time-travel (`version_start/version_end`) exists;
  what may not be planned is **bulk edge re-pointing in a single transaction driven by an
  external LSP reference set**. Confirm or add it. **SPEC action:** state the two update
  kinds (re-identify declaration vs content-version referencers) explicitly.

---

## 6. Doc-adapter routing constraint (refines §6.6)

- **Byte-addressable Tier-1 formats** (code; and text docs: markdown, html, json, yaml,
  toml, rst, etc. with meaningful byte offsets) route through **Båge's shared `ParserPort`**
  — one parser, and these formats are **round-trip editable**.
- **Non-byte-addressable formats** (EPUB/ebooks, docx/OOXML, pdf, ipynb) stay on **Hylla's
  own doc-adapter framework** (pandoc/markitdown), **read-only**; their nodes carry
  `Position == nil` (Båge contract §3) and are not editable.
- **Node granularity is always Hylla's** — tiering, token-aware splitting (§6.10), summary
  policy (§1.2.4.5), hierarchical IDs (§6.9) layer on top of whatever parse, including
  Båge's.
- **SPEC action:** constrain §6.6's "parser backend may differ" + the doc-adapter
  research-spike so byte-addressable formats are NOT given a second parser (e.g. a separate
  goldmark path that diverges from Båge's CST). The spike chooses the *engine inside Båge's
  port*, not a parallel Hylla parser.

---

## 7. Tools, LSP, read-path

- **Tool config** — Båge reads Hylla's `[tools.format.*]` / `[tools.lint.*]` / `[tools.lsp.*]`
  config (SPEC §3.1.x tool cascade, keyed by tool) to choose the formatter/linter/LSP per
  file kind. fmt/lint run in `bage.Prepare` on the staged temp; lint failure **blocks** the
  edit by default (parse-error always blocks).
- **LSP** — Båge owns **one LSP manager** (client + process lifecycle) that **Hylla also
  uses** for ingest-time reference resolution (avoids two server instances). LSP binaries
  stay bundled-in-distribution (§6.8), never embedded in the binary. Missing LSP →
  byte-range edits still work; rename/refactor **errors loudly**. Centralize **UTF-16 ↔
  UTF-8** offset conversion at the LSP boundary.
- **Read path (resolves Båge contract §5 open question)** — integrated Båge reads the graph
  via an **in-process port call** into Hylla's `StoragePort`, NOT raw DGraph-over-the-wire
  and NOT Båge-over-MCP. So **Hylla need not freeze `schema.dql` predicate names as a public
  API** for Båge.

---

## 8. Write contract (companion to the read contract in §6.7)

After an edit, Båge returns to the coordinator an `EditResult` per affected file:
`{changed_start, changed_end, new_region_hash, new_file_raw_hash, new_file_norm_hash,
new_start_line, new_end_line}`, so Hylla **incrementally re-ingests** only the changed region
(tree-sitter `Tree.Edit` + `ChangedRanges`). **SPEC action:** add this write contract
alongside §6.7; promote incremental re-ingest from "fast-follow" to a dependency of the
dual-write tool.

## 8a. Edit-input model + concurrency (Båge ADR-0003 — load-bearing for the coordinator)

Båge's edit unit is **region-anchored**, mirroring Hylla's per-node locator bundle minus
graph identity (Båge is ID-blind):

- The coordinator resolves a `node_id` → `Region{file_path, start_byte, end_byte, start_line,
  end_line, start_col, end_col, region_hash}` + `FileAnchor{file_raw_hash, file_norm_hash}`
  from Hylla's store, and passes those + `new_text` to Båge. The LLM's MCP payload is the
  **smallest possible** — `{node_id, new_text}` — because Hylla supplies the hashes; the
  model only *echoes* a region_hash it was shown (omp-style), never resends old text.
- **`region_hash` is the concurrency anchor.** A concurrent commit elsewhere in the file
  shifts a node's offset but not its content, so its region_hash is unchanged; Hylla's
  incremental re-ingest updates the node's locator to the new offset, so a `node_id` always
  resolves to the *current* position. If the concurrent edit changed *this* node, its
  region_hash differs → **conflict → hard reject** (never merge).
- **Coordinator obligation:** resolve `node_id` → locator **under Båge's per-file lock,
  immediately before applying** (not earlier), so each edit sees prior concurrent commits.
  Cross-file edits run parallel; same-file serialize. After each commit Hylla re-ingests the
  changed region (the EditResult), keeping subsequent resolves current.
- **Hard errors:** parse failure / configured lint failure / unresolvable region_hash → Båge
  rejects; the coordinator must surface the rejection, not silently retry onto drifted state.

**Hylla-side implication:** the coordinator's node-ID→locator resolution must be a function it
can call *per edit under lock* and that reflects the latest re-ingest — i.e. resolution reads
live graph state, not a snapshot captured at request entry.

## 8b. Edit re-ingest ≠ full enrichment (DO NOT auto-fire the LLM pipeline)

The incremental re-ingest triggered by a Båge `EditResult` is **structural only**. It updates
the changed node's CST, byte/line ranges, `region_hash`, `file_raw_hash`/`file_norm_hash`, and
raw `content` — and it **stages the context** a summarizer would need (the bottom-up
dependency inputs per SPEC §6.3). It MUST NOT, on a per-edit basis, invoke the **full
enrichment** pipeline (LLM summary cascade / embeddings / concept-extraction, SPEC §1.2.4,
§4.11, Part IV). Reasons:

- **No third-party LLM call per edit.** A model already doing the edits does not need Hylla to
  re-summarize on every keystroke-scale change; that would be wasteful and slow, and would
  enrich half-finished work. The structural re-ingest gives an orch/agent (via MCP) everything
  needed to request summaries itself if it wants them — without Hylla auto-calling an external API.
- **Enrichment is a SEPARATE, explicit call.** Full enrichment fires only when **the MCP
  consumer or the user explicitly asks for it**, and only **after all edits in a batch have
  landed** — never implicitly per edit.
- **Gates run BEFORE enrichment.** All consumer-configured checks — lint, vet, tests, `-race`,
  formatting, resource/memory-leak (tier-2) analysis, and any other configured gate — run and
  pass *before* full enrichment is allowed to run. Enriching code that hasn't passed its gates
  is wrong; enrichment is the *last* step, gated on a green batch.

**SPEC action (Hylla):** the incremental-re-ingest path (write-contract consumer) is a
**structural-update + enrichment-context-staging** operation, explicitly distinct from the
full-enrichment pipeline. Document that full enrichment is consumer/user-triggered, batch-level
(all edits landed), and gated on the consumer's configured checks — never auto-fired by an edit
re-ingest. This aligns with the existing "Hylla never runs tests; test execution is the
consumer's call" invariant (§1.1.X / VII.5) and the per-kind summary policy (§1.2.4).

---

## 9. SPEC delta summary

| SPEC § | Action |
|---|---|
| §6.7.5 | Single normalized hash → **two hashes** (`raw` gates offsets, `norm` classifies drift). §2. |
| §6.7 invariants | Trust requires a matching **raw** hash; add write-contract fields. §2, §8. |
| §6 | Parser: Hylla **consumes Båge's `ParserPort`**, not its own engine. §3. |
| §1.1.2 ↔ §1.1.12 | **DECIDED:** official CGO tree-sitter for Hylla too; amend §1.1.12 to permit CGO (single-static ≠ no-CGO; build via `zig cc`). §3.1. |
| §1.1.3 / §1562 | Mode 3 implemented **by Båge**; coordinator delegates the file leg. §4. |
| §(identity) / time-travel | Versioned bulk rename transition; verify bulk edge re-pointing in one txn; declaration re-identify vs referencer content-version. §5. |
| §6.6 | Doc-adapter routing: byte-addressable → Båge port; non-byte-addressable → Hylla read-only. §6. |
| NEW § | GDD dual-write coordinator: 2-phase `Prepare/Commit/Rollback` + WAL-as-file + file-first + handled-vs-crash rollback. §1. |
| §6.7 companion | Write contract + incremental re-ingest as a dual-write dependency. §8. |
| §5 (read path) | Båge reads via in-process `StoragePort`; predicate names need not be frozen for Båge. §7. |

---

## 10. Parked / deferred (named so the API doesn't churn later)

- **External-edit file watcher** — human edits a file outside Båge; MVP catches it lazily
  via the hash gate on next edit; proactive watch+re-ingest is post-MVP.
- **Concurrency + shadow graphs** — multi-agent edits and shadow-graph (GDD notes Part X)
  interaction with the dual-write; coordinator locking story is post-MVP.
- **MCP edit-tool naming** — the single GDD edit entrypoint (provisionally `graph_edit.*`)
  named deliberately at implementation time.

---

## 11. File-lifecycle ops — create / delete / move / batch (bage ADR-0004 / SPEC §10)

Båge is gaining lifecycle ops (next minor, not in v0.1.0). They extend the dual-write
coordinator (§1) from "edits only" to a heterogeneous **`[]Op`** batch (`Edit | Create |
Delete | Move`) committed all-or-nothing. In GDD the **agent edits the graph**; **Hylla
derives the file work** and drives the batch — the agent never issues create/delete/move
directly. Each op maps to a graph action in the **same** transition:

- **Create** → the coordinator supplies `{path, content}`; bage anchors on non-existence
  (hard-reject-on-clobber) and returns whole-file hashes + a per-node **outline** → Hylla
  **ingests N new nodes**.
- **Delete** → coordinator supplies `{path, expected raw_hash}`; bage hard-rejects on drift,
  WAL-captures bytes, unlinks → Hylla **closes every node version** in that file (time-travel
  keeps history). The version-close is Hylla's; the byte-capture/rollback is bage's.
- **Move** → coordinator supplies `{src, dst, expected src raw_hash}` → Hylla **re-identifies
  the moved file's nodes** (path-based ID change). This is the **§5 versioned-bulk-transition
  machinery, now triggered by a file path change** rather than a symbol rename: re-identify
  the moved declarations, content-version the referencers, in one commit. Reference/import
  breakage surfaces as **diagnostics** (the agent/orch then fixes, or opt-in `--fixup` drives
  an LSP `WorkspaceEdit` through the same atomic batch).
- **Mixed batch** → one `[]Op` = **one graph mutation** spanning new nodes + closed versions +
  re-identifications + content-versioned referencers.

### SPEC actions

| SPEC § | Action |
|---|---|
| NEW § (dual-write coordinator, from §1) | Accept a heterogeneous `[]Op` (edits **+** create/delete/move), one `Prepare`/`Commit`/`Rollback`. Cross-file atomicity = **WAL-backed all-or-nothing on recovery** (no multi-file syscall) + **file-first** ordering. |
| §(identity)/time-travel (extends §5) | A **file move** re-identifies that file's nodes via the same versioned-bulk-transition path as symbol rename; state the trigger (path change) explicitly alongside the rename trigger. |
| §6.3 / §1.2.4 (enrichment ordering, reaffirm §8b) | Lifecycle ops obey the same gate boundary: bage = **parse floor** + Hylla-configured fmt/lint executed on staged bytes; **Hylla owns whole-module compile/run, tests + `-race`, and commit timing; bage never runs the build/tests.** Full enrichment stays consumer/user-triggered, batch-level, gated on green checks — never auto-fired by a create/delete/move re-ingest. |
| §6.7 write contract (extend §8) | The write-back envelope gains op kind + (for create) the new-file outline and (post edit/move) **diagnostics** (LSP `publishDiagnostics` + parse result); Hylla decides what to do with them. |

### Båge stays graph-agnostic + open

These are locator-addressed primitives. Hylla originates them from a graph mutation
(integrated); an MCP wrapper originates them directly (standalone). No bage-side ID awareness
is added. Forward contract detail for consumers is in `BAGE_UPDATE.md` §5.
