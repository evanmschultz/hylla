# 5.3 Research — File Update Tracker

**Purpose**: durable record of EVERY file affected by DROP_5.3 research findings. No lingering stale context — every file the research touches gets an entry here with status.

**Lifecycle**: created 2026-05-13 at TME-audit + plan-QA R1 + dev-directed deep-research phase. Updates appended as each research stream returns. Never `git rm`d (audit-trail integrity).

---

## Research streams dispatched

| Stream | Agent | Model | Status | Output path |
|---|---|---|---|---|
| A — DGraph v25 dep-tracking shape | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/dgraph_v25_dep_shape.md` (36.5K) |
| B — Unstructured doc parsing libraries (incl. ta vs goldmark deep compare) | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/doc_parsing_libs.md` (48.9K) |
| C — Current Hylla schema/design audit | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/hylla_audit.md` (50.0K) |

---

## Major corrections surfaced by research

- **Stream A correction**: prior analysis (mine + plan-QA twins) said "current Hylla has no `@facets`" based on schema-file alone. **WRONG.** Current Hylla uses `@facets` at the storage-adapter layer (`storage.go` lines 515-526, 546-561, 829, 951, 2942-2969). Facets aren't declared in DGraph schema — they're mutation-time edge attributes. Schema-file alone is misleading.
- **Stream B correction**: `goldmark` recommended for parsing + `ta` for structured editing via MCP composition. Backport-into-ta REJECTED as massive build. Mode 3 GDD path is ta-MCP-client (zero ta-side change).
- **Stream C correction**: current Hylla has hexagonal-architecture violation at port boundary (`internal/ports/parser.go:5-13` imports `golang "internal/lang/go"`); structural service is Go-EXCLUSIVE (`internal/ingest/structural/service.go:7-9` imports `go/ast`, `go/token`, `go/types`); dual-write JSON-blob anti-pattern (`deps_*` lists AND `dependency_relations_*` JSON blobs). The "polyglot foundation" claim is structurally false at the port boundary today.

---

## Files affected by research findings — action list

### Worktree-root authoring files

| File | Affected by | Action | Status |
|---|---|---|---|
| `SPEC.md` | All 3 streams | Major: §4.1.1 enrichment_metadata flatten; §6.6 ingest skip-list confirm; §6.7 dep-tracking refined-hybrid (NOT pure facets, NOT denormalized-only); NEW §4.2 doc.* / concept.* / paper.* type families; doc-side adapter port additions | pending dev decision |
| `POLYGLOT_GDD_DESIGN_NOTES.md` | All 3 streams | Part XIX revise (dep tracking shape); NEW Part XX for doc-side parsing strategy (goldmark + ta-MCP) | pending dev decision |
| `REFINEMENTS.md` | All 3 streams | Add: ta-as-library future post-MVP; academic-PDF parser gap; format defer set (`.doc`, `.rst`, `.adoc`, `.org`); hexagonal violation fix as DROP_6 precondition; CLI monolith decomp post-MVP; comment-shape decomp post-MVP | pending dev decision |

### DROP_5.3 sub-drop files

| File | Affected by | Action | Status |
|---|---|---|---|
| `DROP_5.3_.../SKETCH.md` | All 3 streams | R3 substantial — §4.1.1 reshape; §6.7 replace dep-tracking with refined-hybrid; NEW doc-side parsing §; §14.X new LOCKs from research | pending dev decision |
| `DROP_5.3_.../PLAN.md` | All 3 streams | R2 absorbing plan-QA r1 findings + research findings — A1-A29 revisions, A30+ for new doc-side scope, sentinel rewrites per plan-QA F-findings | pending dev decision |
| `DROP_5.3_.../OWNERSHIP_CONTRACT.md` (container) | Streams A, B, C | New cross-sub-drop boundary items: doc-side ports retroactive (5.3 or 5b); ta-MCP integration scope ownership; hexagonal-violation-fix scope ownership | pending dev decision |

### Sibling sub-drops (retroactive via DROP_5b)

| File | Affected by | Action | Status |
|---|---|---|---|
| `DROP_5.1_.../SKETCH.md` + `PLAN.md` | Streams B, C | DROP_5b adds: doc-side adapter ports (markdown via goldmark+ta-MCP; pdf via pdfcpu; docx via nguyenthenguyen/docx pending license; txt via stdlib); per-language `DepManifestParser` + `StdlibDetector` ports | tracked for DROP_5b retroactive (not 5.3) |
| `DROP_5.4` / `5.5` / `5.6` / `5.7` (not yet scaffolded) | Pending scaffold | Scope may shift: 5.6 algo registry may absorb concept canonical-ID + doc-side ID-gen; 5.7 may absorb structured-editing seam if ta-MCP integration deep | track when scaffolded |

### Hexagonal violation fixes (DROP_5b retroactive OR new dedicated sub-drop)

| File | Affected by | Action | Status |
|---|---|---|---|
| `next/internal/ports/parser.go` | Stream C | De-Goify: remove `golang "internal/lang/go"` import; `ParserPort.ParseFiles` must return language-agnostic type | precondition for DROP_6+ |
| `next/internal/ports/lsp.go` | Stream C | De-Goify: similar | precondition for DROP_6+ |
| `next/internal/ingest/structural/service.go` | Stream C | De-Goify: remove direct `go/ast`, `go/token`, `go/types` imports | precondition for DROP_6+ |
| `next/internal/adapters/parser/treesitter/parser.go` | Stream C | Abstract tree-sitter grammar selection (currently hardcoded to `tree_sitter_go.Language()` at init); `findDecls` hardcoded to Go-specific node kinds | precondition for DROP_6+ |

### Cross-org files (org-controlled, READ-ONLY for hylla-next research)

| File | Affected by | Action | Status |
|---|---|---|---|
| `ta` repo at `/Users/evanschultz/Documents/Code/hylla/ta/main/` | Stream B | ta-MCP-composition path requires ZERO ta-side changes for MVP. Future ta-as-library path (extract `internal/` to `pkg/`) is a ta-side breaking change, deferred to ta's own roadmap. | tracked; no immediate action |

### Cross-format library license verifications

| Library | Affected by | Action | Status |
|---|---|---|---|
| `pdfcpu` | Stream B | Verify license (likely Apache 2.0); confirm pure-Go | pending license verify |
| `nguyenthenguyen/docx` | Stream B | Verify license + maintenance status | pending license verify |
| `yuin/goldmark` | Stream B | Verify MIT license | pending license verify (high confidence MIT) |
| `unioffice` | Stream B | REJECTED — verbatim Context7 quote shows commercial metered-key requirement | rejected |

### Research artifacts (durable, never `git rm`d)

| File | Purpose | Status |
|---|---|---|
| `RESEARCH/FILE_UPDATE_TRACKER.md` | THIS file — orch-managed file tracking | updated 2026-05-13 |
| `RESEARCH/dgraph_v25_dep_shape.md` | Stream A deliverable | committed |
| `RESEARCH/doc_parsing_libs.md` | Stream B deliverable | committed |
| `RESEARCH/hylla_audit.md` | Stream C deliverable | committed |

---

## Update protocol

After dev decisions on the research-derived design questions:

1. Orch surfaces synthesized findings to dev with per-question recommendation + rationale (THIS TURN).
2. Dev decides per-question accept / reject / defer.
3. Orch executes approved SKETCH R3 + PLAN R2 edits.
4. Orch updates "Status" column above per file edit.
5. Plan-QA R2 dispatched (separate dev consent).
6. After R2 + build + closeout: this tracker carries the audit trail; never `git rm`d.

---

## Round-1 dispatch status

**ALL THREE STREAMS RETURNED 2026-05-13.** All deliverables on disk, sizes verified, ready for orch synthesis + dev decision routing.
