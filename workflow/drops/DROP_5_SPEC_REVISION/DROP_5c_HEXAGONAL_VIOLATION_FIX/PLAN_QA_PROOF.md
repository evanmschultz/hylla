# PLAN_QA_PROOF.md — DROP_5c hexagonal violation fix

**Round:** 1
**Verdict:** **PASS**
**Reviewer role:** plan-qa-proof
**Reviewed plan:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/PLAN.md` (R1 — 3 droplets 5c.1 / 5c.2 / 5c.3)
**Date:** 2026-05-18

---

## Round 1 (Proof)

### 1. Summary

DROP_5c's R1 plan correctly identifies that the `next/internal/ports/` package does NOT yet exist and the four hex-violation citations in OWNERSHIP_CONTRACT row 70 all reference paths under `next/` that have not been authored — the row was written in advance of the (never-built) DROP_4 port-interface step. The plan therefore reframes 5c from "refactor existing violation" to "clean creation of language-agnostic ports as the structurally-correct DROP_4 catch-up," which is the cleaner end-state per [[always-lean-clean-consistent]].

The decomposition into 3 droplets (5c.1 DTOs → 5c.2 interfaces → 5c.3 fakes + tests), all serialized by `blocked_by` chain on the single package `next/internal/ports`, respects the cascade single-package serialization rule. Each droplet has yes/no-verifiable acceptance criteria grounded in `rg`-checkable absence sentinels (no `golang.*` refs, no `internal/lang/go` imports, no `go/ast` / `go/token` / `go/types` imports) plus presence assertions (compile-time interface checks, at least one `TestX`).

The `go/ast` / `go/token` / `go/types` and tree-sitter-Go-hardcoding violations from row 70 are correctly scoped OUT of this drop (pre-fixed by §6.1 / future DROP_9+; tree-sitter Go adapter is DROP_16 per SPEC §11.10:1728).

Two low-severity observations recorded below — neither blocks build. **PASS.**

---

### 2. Evidence (independently verified)

#### 2.1 Scope claim — `next/internal/ports/` doesn't exist

- `ls next/internal/` returns only `core/`. (planner Audit §1 line 41 verified.)
- `ls next/internal/core/` returns 4 files: `artifact_ref.go`, `artifact_ref_test.go`, `enrichment_mode.go`, `enrichment_mode_test.go`. No `ports.go` or related.
- No `ingest/`, `adapters/`, or `lang/` exists under `next/internal/`. The pre-fixed-by-design claim (no `structural/service.go` to fix; no tree-sitter parser to fix) is structurally true today.

#### 2.2 Old-tree violation citations are accurate

- `internal/ports/parser.go:7` imports `golang "github.com/evanmschultz/hylla/internal/lang/go"`; line 13 returns `[]golang.File`. Matches PLAN.md §1 violation site 1.
- `internal/ports/lsp.go:7` imports same; lines 13-19 use `golang.Position`, `golang.Definition`, `golang.PackageInfo`, `golang.Reference`. Matches PLAN.md §1 violation site 2.
- `internal/ingest/structural/service.go:7-9` imports `go/ast`, `go/token`, `go/types`. Matches PLAN.md §1 violation site 3.

#### 2.3 OWNERSHIP_CONTRACT row 70 scope alignment

- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md:70` reads: *"Hexagonal violation fix (DROP_6+ precondition) — `next/internal/ports/parser.go:5-13` imports `golang.*`; `next/internal/ports/lsp.go:5-19` same; `next/internal/ingest/structural/service.go:7-9` imports `go/ast`/`go/token`/`go/types`; `next/internal/adapters/parser/treesitter/parser.go:33-38` hardcodes `tree_sitter_go.Language()`. Polyglot foundation claim is structurally false at port boundary today. Per Stream C §3. **DROP_5c new sub-drop** OR **DROP_5b retroactive** (dev decides scope). **DROP_6+** Go code drops (precondition)"*.
- Row 70 references paths under `next/` — but those paths don't exist in `next/` yet. The row was authored expecting `next/internal/ports/*` to mirror old-tree shape post-DROP_4. Since DROP_4 never ran (jumped from DROP_3 scaffold to DROP_5 SPEC-revision work), the citation lines are *pre-emptive* not *current*. Planner correctly reframes 5c as the catch-up of the missing DROP_4 step rather than a refactor.
- Row 70's "DROP_6+ precondition" clause is honored: 5c lands before any drop introducing port consumers (Logger / StoragePort / structural ingest), preventing the violation from entering the rebuild tree.

#### 2.4 SPEC §3.2.2 alignment

- SPEC.md:382 declares: *"§3.2.2 Go-DTO-coupled `LSPPort` and `ParserPort` (`ParserPort.ParseFiles` returns `[]golang.File` per `internal/ports/parser.go:11-14` per `RESEARCH_HYLLA_VERIFICATION.md` V7). Rebuild's ports return language-neutral DTOs per §6."*
- 5c.1's DTO-design scope (PLAN.md line 50) — `Position`, `Range`, `ParsedFile`, `Decl`, `Import`, `Definition`, `PackageInfo`, `Reference` — names language-neutral shapes that match the §3.2.2 rebuild promise. The AC bank (5c.1 A2 + A3) enforces absence of `internal/lang/go` imports + Go-specific field names at the struct level.

#### 2.5 SPEC §6.1 alignment

- SPEC.md:977-988 declares the `Per-language ingestion contract` listing 8 named adapter components (`Grammar`, `StructuralMapper`, `EnrichmentHooks`, `RefResolver`, `DepManifestParser`, `StdlibDetector`, `IDBuilder`, `TailSymbolFor`). None of these belong at the *port* layer — they're all per-language-adapter responsibilities that consume the language-neutral port DTOs.
- 5c.2's interface scope correctly limits to `ParserPort` (1 method) + `LSPPort` (4 methods) — the SPEC §6.1 components are NOT introduced at the port boundary, matching the hex contract.

#### 2.6 SPEC §8.1 fakes mandate compliance

- SPEC.md:1510: *"Every port has a fake under `internal/ports/<port>/fake.go` (or equivalent). Service-package tests use the fake; integration tests wire concrete adapters."*
- 5c.3 picks flat structure (`ports/parser_fake.go`, `ports/lsp_fake.go`) rather than sub-package (`ports/parser/fake.go`). The "(or equivalent)" clause in SPEC:1510 grants this flexibility. PLAN.md §Notes "Decision: DTO types in `next/internal/ports/types.go`, not a sub-package" explicitly cites SPEC §8.1's "(or equivalent)" carve-out as justification (line 119). Picks the smaller-footprint shape for a 6-file package — consistent with [[smallest-concrete-design]].
- 5c.3 AC bank: A1+A2 require fake files; A4+A5 require compile-time interface assertions (`var _ ParserPort = (*FakeParser)(nil)`); A8 enforces ≥70% coverage. SPEC §8.1's mandate is fully discharged.

#### 2.7 SPEC §11.10 / §11.11 DROP_16 deferral

- SPEC.md:1715 names DROP_4 as *"ports interfaces (carry-forward shape; language-neutral DTOs for `LSPPort` + `ParserPort` per §6)"*. DROP_5c executing this content as a retroactive precondition (post-DROP_5b) is consistent with the DROP_4 named obligation — the sequence just slid right.
- SPEC.md:1728 names DROP_16 as *"Go language adapter (gopls Tier-A bundled; tier-1 + tier-2 MVP set + tier-3 opaque body; LSP cross-file references per §1.1.11 + §1.1.12)"*. Tree-sitter Go adapter (the row-70 hardcoding violation site) is correctly scoped to DROP_16 per PLAN.md §Notes "Decision: Tree-sitter adapter hardcoding is DROP_16 scope" (line 125).
- Structural service (row-70 violation site 3) belongs to a post-DROP_11 ingest drop (the structural-service consumes `StoragePort` from DROP_11). The "pre-fixed by design — rebuild uses tree-sitter per §6.1" claim (PLAN.md line 36) is forward-looking and SPEC-grounded.

#### 2.8 mage gate plan correctness

- `next/magefile.go:108-123` declares `CheckPkg(pkg string) error` taking the package import-relative path and routing through `goTest("./" + pkg)` + `goVet("./" + pkg)` + `coverageGate("cover.out")`.
- `mage checkPkg internal/ports` from `next/` is the correct invocation form per the comment at lines 91-96: *"the argument form is the bare import-relative path (e.g. internal/core), NOT the dot-slash relative form."*
- 5c.1 A5 + 5c.2 A7 + 5c.3 A8 all cite `mage checkPkg internal/ports` from `next/` — correct.
- 5c.3 A9 cites `mage check` from `next/` for repo-wide regression check — also correct per the magefile's `Check()` function (lines 77-85).

#### 2.9 Coverage gate scoping

- `next/magefile.go:182-294` `coverageGate` excludes packages with zero `*_test.go` files (`packagesWithTests()` filter at line 263). Packages with `*_test.go` files present BUT zero test functions running fail loudly per the "placeholder-test bypass" check at line 282.
- 5c.1 + 5c.2 add NO `*_test.go` files — both droplets correctly note the gate is a no-op for those steps (5c.1 A5 + 5c.2 A7 cite "no test file yet at this droplet; gate is a no-op per `next/magefile.go:108-123` package-has-tests check").
- 5c.3 adds `ports_test.go` containing at least one `TestX` function — this lifts the package into the `hasTests` set and subjects it to the 70% floor. 5c.3 A8 explicitly requires coverage ≥70% via fake-method statement coverage + interface assertions. Consistent with `next/magefile.go:37` `coverageThreshold = 70.0`.
- The CLAUDE.md placeholder-test rule (*"a `*_test.go` file must contain at least one `TestX` function"*) is captured at 5c.3 A3.

#### 2.10 Droplet atomicity / LOC envelope

- 5c.1: 1 new file (`types.go`), 0 dependencies — atomic.
- 5c.2: 2 new files (`parser.go`, `lsp.go`), `blocked_by: 5c.1` — atomic, serialized.
- 5c.3: 3 new files (`parser_fake.go`, `lsp_fake.go`, `ports_test.go`), `blocked_by: 5c.2` — atomic, serialized.
- LOC envelope: planner-implied per-droplet sizing fits within the cascade's ~80 LOC typical / ~200 LOC soft ceiling. The 6-file footprint per droplet is below the ≤3-files-typical cascade target; the slightly higher count at 5c.3 (3 files: 2 fakes + 1 test) is justified by the 2-port symmetry (each port needs its own fake file by §8.1 mandate; tests co-located in `ports_test.go`).
- The full 6-file package footprint at drop close is well within the 1-package boundary the cascade calls atomic.

#### 2.11 No regression on prior closed work

- PLAN.md content does NOT propose any change to SPEC.md, DROP_5.1-5.7 source/SPEC artifacts, DROP_5b droplets (5b.1-5b.6 closed 2026-05-16), or `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` rows 51-80.
- All 6 paths in PLAN.md are NEW files under `next/internal/ports/`. No edits to existing tracked files claimed.

#### 2.12 `blocked_by` chain audit

- 5c (root): blocked_by `DROP_5b (closed 2026-05-16)` — correct (5b closed per recent commits; supersedes the prior 5b handoff per memory `project_drop_5_handoff_2026_05_16`).
- 5c.1: blocked_by `—` (none) — correct.
- 5c.2: blocked_by `5c.1` — correct (interface signatures depend on DTO types).
- 5c.3: blocked_by `5c.2` — correct (fakes implement the interfaces; tests assert interface satisfaction).
- Linear chain. No cycles. Single-package serialization (all 3 droplets touch `next/internal/ports`).

---

### 3. Findings

#### 3.1 Low — 5c.1 A1 module path string

- PLAN.md line 67 reads: *"A1: `next/internal/ports/types.go` exists and declares package `ports` (module `github.com/evanmschultz/hylla-next/internal/ports`)."*
- The phrasing conflates *package import path* with *module path*. The module is `github.com/evanmschultz/hylla-next` (per `next/go.mod` declaration referenced by `next/magefile.go:303-336` `packagesWithTests` / `readModulePath`); the *package import path* of `types.go` is `github.com/evanmschultz/hylla-next/internal/ports`.
- Severity: low — A1's enforceable intent (file exists, declares package `ports`, lives under the next-module's internal/ports subpath) is preserved either way. Builder should treat A1 as: file exists + `package ports` declared.

#### 3.2 Low — 5c.1's pre-fixed-by-design claim depends on future DROP

- PLAN.md line 36: *"Old structural service imports `go/ast`, `go/token`, `go/types`... Rebuild uses tree-sitter (§6.1), so these imports are pre-fixed by design: the rebuild structural service (DROP_9+) never imports `go/ast`. No droplet needed here."*
- This claim is correct AT 5c close but is a forward-looking commitment — a future structural-service drop (DROP_9+) could regress by importing `go/ast` directly (e.g. for type-info enrichment alongside tree-sitter). The claim's enforcement lives in that future drop's build-QA, not in 5c.
- Severity: low — outside 5c scope; the claim is structurally correct for 5c. Recommendation for forward planning: add a `go/ast` / `go/token` / `go/types` import-absence sentinel to the future DROP_9+ plan as a build-QA check.

---

### 4. Verdict

**PASS.** All 11 verification checks from the spawn prompt clear:

1. Scope claim (`next/internal/ports/` absent): verified by `ls next/internal/`.
2. Violation evidence (old-tree imports): verified by `Read` on 3 cited files.
3. Pre-fixed-by-design claim: verified — `next/` has no structural service today; future DROP_9+ uses tree-sitter per SPEC §6.1.
4. DROP_16 deferral: verified — SPEC.md:1728 confirms.
5. SPEC §8.1 fakes flexibility: verified — "(or equivalent)" clause grants flat structure.
6. mage gate plan correctness: verified — `next/magefile.go:108-123` accepts pkg argument form.
7. Coverage gate: verified — 5c.3 A8 enforces ≥70% on the gate, A3 prevents placeholder-test bypass.
8. Droplet atomicity: verified — each AC bank is yes/no-verifiable; explicit paths + packages + `blocked_by`.
9. LOC envelope: verified — within cascade ceiling.
10. No regression: verified — all 6 paths NEW; no edits to prior-closed artifacts.
11. OWNERSHIP_CONTRACT row 70: verified — scope captured; reframe from "refactor" to "clean creation" justified by row 70's pre-emptive file-path citation pattern + PLAN.md §1 line 41 audit.

Two low-severity findings recorded (3.1 module-path wording, 3.2 forward-looking DROP_9+ claim) — neither blocks build. Plan-QA falsification sibling reviews independently; both must close green before build dispatch.

---

## Hylla Feedback

N/A — Hylla MCP disconnected this session per spawn prompt override. All evidence sourced via `Read`, `Bash` (ls / rg), and direct SPEC / OWNERSHIP_CONTRACT / magefile reads. Plan-QA evidence pipeline functioned cleanly without Hylla; the gap is not blocking for plan-QA-of-markdown.
