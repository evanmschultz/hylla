# DROP_7 — Plan-QA Falsification

Adversarial review of `workflow/drops/DROP_7_STORAGE_PORT/PLAN.md` (3-droplet Option-A shape: 7.0 SPEC author, 7.1 interface, 7.2 fake + tests). Goal: try to break the plan. Section 0 reasoning is in the orchestrator-facing return; this file carries finalized findings only.

## Round 1 (Falsification)

### Attack matrix

For each attack family I attempted, I record CONFIRMED / REFUTED / EXHAUSTED with evidence.

#### A. Method-set drift between §2.9 (Logger) and §2.10 (StoragePort)

EXHAUSTED, no counterexample found. Logger is stateless side-effect (5 method-name-as-level + `With`); StoragePort is a CRUD-ish persistence surface. Asymmetry in method count (5 vs 7) is content-driven; no role-separation issue. The 7-method skeleton is grounded in plan-cited invariants (§3.1.1, §3.1.13, §4.1, §4.7, §1.1.17) — not arbitrary. PASS.

#### B. Missing methods the rebuild needs that planner skipped

CONFIRMED counterexample (medium severity).

- **B.1 — Batch-write primitive missing, hits §1.1.17 (d) falsifiable invariant directly.**

  §1.1.17 invariant (d) is verbatim: *"any DB write path that serializes writes when batching is safe."* It is a HARD falsifiable. Plan's `WriteNode(ctx, node Node) error` is singular — no `WriteNodes(ctx, nodes []Node) error` and no batch-write doc. Current-tree storage (`internal/ports/storage.go:17` `WriteStructural(ctx, batch core.StructuralBatch) error`) is explicitly batch-shaped because per-node round-trips against DGraph kill ingest throughput. Forcing one-node-per-write at the port level is the exact serialization §1.1.17 (d) outlaws.

  Mitigation paths:
  - Add `WriteNodes(ctx, []Node) error` to the §2.10 method set (8 methods, not 7).
  - OR commit in §2.10 prose that "WriteNode is callable concurrently from many goroutines and the adapter MAY internally batch" — but that punts §1.1.17 (d) to the DROP_11 adapter, which is itself fine, AS LONG AS §2.10 names the contract. Plan currently does neither.

  Same gap applies to `WriteEdge`: no batch form, no concurrent-write contract documented at port level. Same falsifiable angle.

  **Verdict:** at least one of (batch primitive | concurrent-batchability contract clause) must land in §2.10. Plan section 1 / section 6 fail-loud invariants don't mention it.

- **B.2 — Version coordinate dropped from write signatures.**

  `core.ArtifactRef = (ArtifactID, Branch)` per `internal/core/artifact_ref.go:24-38`. Version is a separate `core.Version{Start, End}` struct per the same file lines 80-91 (DROP_3 scope-lock). SPEC §3.1.2 + §3.1.13 forward-only ingest require every write to carry `version_start`. The plan's `WriteNode(ctx, node Node) error` signature does NOT take a `Version` parameter. The plan defers `Node` field set to builder ("derives from §4.1 + §4.1.1"), so it's ambiguous whether `Node` carries `Version` fields itself or whether the adapter generates `version_start` from wall-clock at write time.

  Current-tree storage threads version explicitly: `LoadOpenStructuralBatch(..., currentStart int64)`, `PreviousSnapshot(..., currentStart int64)`. Dropping the version coordinate without an explicit decision is silent precedence — exactly the [[fail-loud-always]] anti-pattern.

  Mitigation: §2.10 prose must commit to ONE of: (a) `Node` carries a `Version` field; (b) write methods take `version core.Version` as a second arg; (c) adapter derives version internally from a Hylla-process-wide monotonic clock — and §2.10 says so. Plan currently leaves it open.

#### C. Excess methods — interface-segregation attack

EXHAUSTED, no counterexample found.

`Close() error` is on the same interface as `WriteNode` — Go convention is to keep `Close` on the type, not split into `io.Closer` (no caller would meaningfully accept a sub-interface that drops `Close`). `QueryNodes` on the same interface as `WriteNode` is justified — storage-as-port is a single bounded role; splitting into Querier vs Writer creates churn without callers needing the split. PASS.

#### D. DTO duplication of SPEC concepts

CONFIRMED counterexample (medium severity).

- **D.1 — `Node` cannot trivially represent §4.2.1's four type families.**

  Plan section 2 / 7.1 scope: `Node` is "language-neutral graph node DTO (id, kind, fields, version window). Builder derives field set from SPEC §4.1 (node-level predicates) + §4.1.1 (enrichment_* predicates)."

  But §4.2.1 declares four type families: `doc.*` (17 kinds), `concept.*` (1 kind), `paper.*` (2 kinds), `code.*` (4 base kinds + language extensions per §4.2.2). §4.2.2 explicitly decomposes `code.*` into "language-neutral core" (`code.Block`) + "per-language extension types" (`code.GoBlock`, `code.PythonBlock`, etc.) with DIFFERENT predicate sets.

  A single `Node` Go struct cannot represent 22+ kind shapes without one of:
  - (a) `Node.fields map[string]any` open bag — defeats the rebuild's typed-DTO goal.
  - (b) Sum-of-products via discriminated union (not idiomatic Go).
  - (c) Per-family DTO types (`DocNode`, `ConceptNode`, `PaperNode`, `CodeNode`) — then the port surface needs 4× write methods or generic dispatch.
  - (d) `Node` is purely the universal-fields layer (§4.1 + §4.1.1) and per-family fields land in extension-type DTOs that compose.

  Plan defers this to builder. The decision is load-bearing — it dictates the entire ingest pipeline shape. Punting to builder without scoping the choice is exactly the spec-under-constraint failure mode.

  Mitigation: §2.10 must commit to one of (a)-(d) before 7.1 can pick a method-signature shape. The choice changes `WriteNode`'s signature (`WriteNode(Node)` vs `WriteNode(any-of-DocNode/ConceptNode/PaperNode/CodeNode)` vs `WriteCodeNode + WriteDocNode + ...`).

- **D.2 — `NodeQuery` shape pointer is wrong domain.**

  Plan section 1 / `QueryNodes` row: "scoped query by artifact_ref + kind + limit; grounded in §3.1.3 `scope_binding.*` shape." Plan section "DTO types to introduce" row 4: "NodeQuery — query input for QueryNodes (artifact_ref scope, kind filter, limit). Builder derives from SPEC §3.1.3 `scope_binding.*` shape per §2.10 guidance."

  §3.1.3 is the per-spawn config tuple — a CONFIG shape (allow/deny lists, language filters, capability tier). It is NOT a query-input shape. The actual query-result + graph-nav contract lives in §1.1.16 ("Search-result + graph-nav consumer-gate invariant") and §4.7 (storage shape). Pointing `NodeQuery` at §3.1.3 is a category error.

  This isn't fatal — builder will plausibly figure it out from §1.1.16 — but the plan's SPEC-citation discipline is load-bearing for downstream agents who read the plan as authoritative. Misdirected cross-refs propagate into §2.10 prose and into 7.1's godoc. Fix: change the planner's citation to "§1.1.16 + §4.7" in both the section-1 row and the section "DTO types" row.

#### E. `ArtifactRef` non-duplication scope

REFUTED. `internal/core/artifact_ref.go:24-38` confirms `ArtifactRef{ArtifactID, Branch}` is the canonical two-field key. Plan correctly cites this and routes ports through `core.ArtifactRef`. Version is a separate `core.Version` struct (lines 80-91) — see B.2 attack on whether the StoragePort signatures thread it correctly. The non-duplication-of-ArtifactRef claim itself is fine. PASS.

#### F. Droplet 7.0 SPEC author drift — A7.0.2 "≥5" is loose

CONFIRMED counterexample (low-medium severity).

A7.0.2: *"§2.10 names ≥5 methods on `StoragePort` (the planner-proposed set has 7: …; builder verifies count against SPEC §4.7 + §3.1.1 + §3.1.2 + §1.1.17 before committing)."*

Compare DROP_6 droplet 6.1 A2: *"`Logger` interface declares exactly 5 methods: `Debug`, `Info`, `Warn`, `Error`, `With`. No setter methods …"*

DROP_6 enforces exact-method-set. DROP_7 enforces only a lower bound. A builder could legitimately ship §2.10 with 5 / 6 / 7 / 12 / 30 methods and pass A7.0.2. 7.1's A9 says "matches §2.10 verbatim" — so whatever §2.10 commits, 7.1 inherits — but that pushes the failure into 7.0 with no upper bound at all.

Plan section 1's prose does say *"Builder MUST verify this method set against SPEC §4.7 + §3.1.1 + §3.1.2 + §1.1.17 before committing"* — but verification ≠ acceptance criterion. AC must be falsifiable via the QA proof reviewer's read of the diff. ≥5 is satisfiable by many incompatible method sets.

Mitigation: tighten A7.0.2 to either (a) "exactly 7 methods: UpsertArtifact / DeleteArtifact / WriteNode / ReadNode / QueryNodes / WriteEdge / Close" OR (b) "exactly the method set named in plan section 1 (informational), modulo the B.1 batch-write decision and B.2 version-coordinate decision." The current bound is too loose to gate.

#### G. §11.10 DROP_7 entry update — verify reference text

REFUTED. Verified `SPEC.md:1717` DROP_6 entry text: *"**DROP_6**: `Logger` port (slog-backed; §2.9 + §1.1.19). Port shape: `Debug`/`Info`/`Warn`/`Error` + `With(keyvals) Logger`; setters in `LoggerConfig` struct; default slog adapter; NoOp adapter. Foundational — needed by all subsequent subsystems."*

`SPEC.md:1718` DROP_7 entry text: *"**DROP_7**: `StoragePort` interface (no implementation; sets contract for DGraph adapter)."*

Plan AC A7.0.6 correctly identifies the gap (no §2.10 cross-ref) and the parallel target (mirror DROP_6 entry format). PASS.

#### H. Existing `internal/ports/` catalog consistency

REFUTED. `internal/ports/` directory contains exactly the files the plan describes: `logger.go / logger_fake.go / logger_test.go / lsp.go / lsp_fake.go / parser.go / parser_fake.go / types.go / ports_test.go / artifact_ref.go / artifact_ref_test.go / enrichment_mode.go / enrichment_mode_test.go`. Adding `storage.go + storage_fake.go + storage_test.go` is consistent with the flat-structure convention (post-DROP_5c CE-2). `ports_test.go` is actually 236 lines, plan says 237 — off-by-one but immaterial. PASS.

#### I. DROP_11 dependency assumption

REFUTED. `SPEC.md:1722` confirms `**DROP_11**: DGraph adapter (\`StoragePort\` concrete implementation; actual persistence layer; required before any ingest drop).` Plan's "DGraph adapter scope is DROP_11" is correct. PASS.

#### J. SPEC §2.6-§2.9 protection

REFUTED. Verified `SPEC.md:182,188,200,212` are real sections (Error contracts, Magefile target surface, Non-Go contract artifacts, Rebuild Logger port specification). §2.9 ends at line 233 followed by `---` on line 234. Plan AC A7.0.5 (insert §2.10 after §2.9's `Cross-reference:` line, before the `---` separator) is structurally correct. PASS.

#### K. Fail-loud invariants in 7.0 SPEC scope

REFUTED. Plan section 6 ("Fail-loud invariants to document in §2.10") covers §1.1.16 write-op symmetric filtering and §3.1.13 forward-only. These are the most load-bearing fail-loud rules for storage write paths. PASS.

#### L. `StorageConfig` carries adapter-specific fields at port level

CONFIRMED counterexample (medium severity, design-level).

Plan section 3: *"`StorageConfig` struct — construction-time settings consumed at adapter construction; not exposed via the port interface. Carries (at minimum) the DGraph address + schema path (analogous to `LoggerConfig` carrying level + output writer in §2.9). Concrete fields are builder-derived from DROP_11's concrete DGraph adapter needs."*

Two distinct issues:

- **L.1 — Naming a DGraph-specific config struct at the port-level breaks hexagonal §1.1.5.**

  Per §1.1.5: *"Every external dependency goes through an `internal/ports/*` interface."* The whole point is that the port layer is adapter-agnostic. `LoggerConfig` carries `slog.Level + io.Writer + AddSource + Component` — all SPEC-§2.9-required slog adapter inputs, but each field is generic enough to make sense for any logger adapter (a charm-log NoOp adapter would also need Level + Output). Putting `dgraph_addr + schema_path` (DGraph-specific!) into a port-level `StorageConfig` couples the port layer to DGraph.

  The §3.2.2 "Go-DTO-coupled `LSPPort` and `ParserPort`" anti-pattern is exactly this category — leaking adapter-specific shapes into port-level types.

  Mitigation paths:
  - Drop `StorageConfig` from the port package entirely; let DGraph adapter own its own config struct in `internal/adapters/storage/dgraph/`.
  - OR declare `StorageConfig` as an empty / minimal struct (e.g. just `Logger ports.Logger`) at the port level, with adapter-specific fields living in adapter-package config structs.
  - OR rename `StorageConfig` to `DGraphStorageConfig` and locate it in the adapter package — `internal/adapters/storage/dgraph/config.go` — so the port file doesn't pin DGraph specifics.

- **L.2 — A7.0.3 contradicts the in-prose adapter-specific listing.**

  A7.0.3: *"§2.10 names a `StorageConfig` struct (construction-time settings consumed at adapter construction; analogous to `LoggerConfig` in §2.9)."*

  Logger's §2.9 names `LoggerConfig` because Logger has GENERIC construction settings every logger adapter needs. Storage doesn't have a corresponding generic surface — there is no "level" or "output" equivalent that applies across DGraph + memory + future Postgres adapters. Forcing a `StorageConfig` analogue creates an empty-shell or a DGraph-leaking struct.

  Mitigation: either drop A7.0.3, or rewrite to "§2.10 names a `StorageConfig` struct OR explicitly states that storage adapters own their own configuration types and the port declares none."

#### M. NodeQuery shape ambiguity / DGraph-adapter compatibility

CONFIRMED counterexample (low severity).

Plan defers `NodeQuery`'s field set to builder ("artifact_ref scope, kind filter, limit"). Risk: builder picks a query shape that doesn't map cleanly to DROP_11's DQL query patterns. DROP_11 lands ~4 drops later; if `NodeQuery` shape is wrong, retrofitting in DROP_11 cascades to existing service-layer call sites.

Mitigation: §2.10 should explicitly commit at least the field list for `NodeQuery` rather than defer to builder. A minimal commitment: `NodeQuery{ ArtifactRef core.ArtifactRef; Kind string; Limit int; Cursor string }` (the cursor field exists for pagination — DGraph query result sets can exceed memory).

#### N. LLMCallLedger sub-interface dropped without successor mention

EXHAUSTED, low severity.

Current-tree `StoragePort` embeds `LLMCallLedgerWriter` sub-interface (§2.4 line 155). Rebuild drops it from the 7-method set. §4.11 LLM-driven concept extraction step 4 ("Hylla persists edges with `algo_provenance=llm-concept-extraction@<model-id>@<prompt-version>`") implies LLM-call records still need persistence somewhere. Plan doesn't acknowledge the gap or route it to a separate `LLMLedgerPort` (which would mirror current-tree `LedgerPort` at `internal/ports/ledger.go` per §2.4 line 156).

This is acceptable deferral — LLM ledger lives in its own port, not StoragePort — but §2.10 prose should say so explicitly to prevent silent gap inheritance. Plan currently doesn't note this. Recommend §2.10 closing prose include: *"LLM-call ledger persistence is owned by a separate `LLMLedgerPort` in a future drop; not part of StoragePort."*

#### O. Drop-end mage gate omission for markdown droplet 7.0

REFUTED. Plan section "Verification target" + droplet 7.0 "Mage gate: none" + droplet 7.0 A7.0.7 ("`git diff --stat` after authoring shows zero `.go` files touched — markdown-only") correctly applies the per-feedback-no-mage-gate-for-markdown-droplets rule. Drop-end `mage check` in Phase 6 runs once. PASS.

#### P. Adapter-location plant in §2.10 (A7.0.4)

EXHAUSTED, no counterexample found.

Plan A7.0.4: *"§2.10 references `internal/ports/storage.go` as port file and `internal/adapters/storage/dgraph/` as default adapter location (new; not yet in tree — both are DROP_7 and DROP_11 landing sites respectively)."*

Naming future drop landing sites in SPEC is consistent with §2.9 naming `internal/adapters/log/slog/` and `internal/adapters/log/noop/` (line 226-228) before DROP_6 built them. PASS.

#### Q. §1.1.5 hexagonal direction violation in §11.10 entry

REFUTED. `internal/ports/storage.go` imports `core.ArtifactRef` — this is ports→core which is the correct hexagonal direction per §1.1.5 (ports may depend on core; adapters depend on ports; nothing in `internal/` depends on adapters). Plan section "ArtifactRef lives in `internal/core/`" confirms this. PASS.

### Counterexamples summary

| # | Severity | Family | Finding |
|---|---|---|---|
| B.1 | medium | missing-method | Batch-write primitive absent; hits §1.1.17 (d) falsifiable invariant. Add `WriteNodes`/`WriteEdges` OR explicit concurrent-batchability prose. |
| B.2 | medium | spec-under-constraint | Version coordinate dropped from write signatures without explicit decision. §2.10 must commit how `version_start` is supplied at write time. |
| D.1 | medium | DTO-shape-ambiguity | `Node` cannot trivially represent §4.2.1's 4 type families. §2.10 must commit to one of 4 decomposition shapes before 7.1 picks signatures. |
| D.2 | low | cross-ref-mis-cite | `NodeQuery` shape pointer at §3.1.3 is category-error; correct ref is §1.1.16 + §4.7. |
| F | low-medium | acceptance-criterion-too-loose | A7.0.2 "≥5 methods" gives builder unbounded latitude. Tighten to exact-method-set parallel to DROP_6 A2. |
| L.1 | medium | hexagonal-leak | `StorageConfig` carrying `dgraph_addr + schema_path` at port-level couples ports to DGraph. Same anti-pattern as §3.2.2 LSP/Parser DTO coupling. |
| L.2 | medium | spec-design-contradiction | A7.0.3 forces a Logger-analogue config struct where storage has no generic-cross-adapter equivalent. |
| M | low | spec-under-constraint | `NodeQuery` field set deferred to builder; should be committed in §2.10 to prevent DROP_11 retrofit. |
| N | low | gap-not-acknowledged | LLM-call-ledger persistence path not routed (silently dropped from StoragePort vs current-tree embedded sub-interface). §2.10 should explicitly route to future `LLMLedgerPort`. |

### Summary

**FAIL.** Plan-QA round 1 produces 7 distinct counterexample classes spanning 9 specific findings. The plan's overall 3-droplet shape (7.0 SPEC author / 7.1 interface / 7.2 fake+tests) is structurally sound and mirrors the Logger precedent correctly. The failures are localized to §2.10 author scope under-specification:

- **2 spec-under-constraint findings** (B.2 version coordinate, M NodeQuery field set) where the plan punts a load-bearing decision to the builder.
- **1 missing-primitive finding** (B.1 batch-write) that directly contradicts §1.1.17 (d).
- **1 DTO-shape-ambiguity finding** (D.1) where a single `Node` struct cannot represent §4.2.1's four type families without an explicit decomposition decision.
- **2 hexagonal-design findings** (L.1 / L.2 StorageConfig DGraph leak).
- **1 spec-cross-ref correctness finding** (D.2 NodeQuery citation).
- **1 acceptance-criterion-too-loose finding** (F A7.0.2 lower-bound only).
- **1 gap-not-acknowledged finding** (N LLM ledger).

None of these are fatal to the plan's overall shape — all can be addressed in Phase 3 discuss + revise as tightening of droplet 7.0's acceptance criteria and §2.10 scope prose. Recommend orchestrator route findings back to planner for R2.

## Hylla Feedback

N/A — action item touched non-Go files (`PLAN.md`, `SPEC.md` planning scope). Hylla is Go-only today; no MCP queries required for plan-level review.
