# Drop 1 — PLAN-QA Proof — Round 2

**Verdict:** pass
**Reviewed plan:** PLAN.md (post-qa-round-1 revision, 2026-05-09)
**Round-1 reference:** PLAN_QA_PROOF.md (PASS, 5 minor) + PLAN_QA_FALSIFICATION.md (FAIL, 4 unmitigated: A1 blocker / A2 major / A3 major / A14 minor)

The planner re-spawn applied option α to A1 (new sub-drop 1.0 = `internal/service/scope/` shared helper package as Phase 1a precursor) and resolved A2 (path enumeration), A3 (1.9 / 1.10 hedge), and A14 (`mage check` UI coverage spot-check). Round-1 proof minor findings F1-F5 also addressed: F1 closed via path additions; F2 promoted into the 1.7 row scope itself with explicit cascade-recursion authorization; F3-F5 reaffirmed in Notes N.7.f. `_BLOCKERS.toml` regenerated for the 11-sub-drop tree; PLAN.md ↔ TOML consistent; DAG acyclic; no new contradictions surfaced; §6.5 AC coverage preserved; Notes section coherent; no v1/v2 / §8 / DROP_2 leakage.

## Phase A — Round-1 finding closure

| Finding | Severity | Status | Verification |
|---|---|---|---|
| A1 (Phase 1 disjoint-compile-units claim broken by shared `internal/cli`-private helpers) | blocker | **Closed** | PLAN.md adds sub-drop 1.0 (`internal/service/scope/`) as Phase 1a precursor (lines 32-39). Sub-drops 1.1-1.7 each carry `Blocked by: 1.0` (lines 48, 57, 66, 75, 84, 93, 102). Package name choice justified explicitly (line 26: "the new package's only responsibility is scope parsing — `internal/service/scope/` keeps the naming flat with the other six service packages" — `internal/core/scope/` rejected). Helper enumeration: `ParseScopedRepoRef`, `ParseOptionalRepoRef`, `StringField`, `BoolField`, plus sub-planner discretion to pull strictly-private transitive helpers (line 36). Pure-additive invariant restated for 1.0 (line 36: "internal/cli/mcp_tools.go and internal/cli/mcp_nav.go are NOT modified in this sub-drop"). Phase split framing (1a / 1b / 2) documented explicitly in lines 24-28. Parallel width 7 still holds AFTER 1.0 ships (line 22). |
| A2 / F1 (mcp_refs.go and mcp_nav.go missing from sub-drop paths) | major + minor | **Closed** | Sub-drop 1.3 (line 64): `internal/cli/mcp_refs.go is read-only reference for the extraction; not in this sub-drop's write footprint` + scope text on line 63: `their content is COPIED into the new package and the duplicates wait for Phase 2 sub-drop 1.8 to delete`. Sub-drop 1.4 (line 73): same pattern for `mcp_nav.go`. Sub-drop 1.8 paths (line 109): `mcp_refs.go` and `mcp_nav.go` enumerated explicitly alongside `mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`. COPY-then-DELETE pattern explicit at all three sites. |
| A3 (1.9 / 1.10 "Possibly also" hedges violate explicit-paths contract) | major | **Closed** | Sub-drop 1.9 (line 118): "**Decision (resolves round-1 hedge):** the per-op `args map[string]any → typed request` translators stay inline at the explorer call sites in `tui_adapter.go` itself (verified by reading lines 5803–6270 ...) ... `internal/cli/tui/` is OUT of this sub-drop's write footprint." Spot-checked against `tui_adapter.go`: `invokeExplorerTool` IS at line 5803 with `arguments map[string]any` parameter (consistent with translators-are-inline-at-call-sites claim); explorer method `tuiService.SearchGraph` follows at line 5868. Sub-drop 1.10 (line 127): "**Decisions (resolves round-1 hedge):** (i) `internal/cli/inspect_runtime_sync.go` IS in the write footprint" with read-evidence cited; "(ii) `internal/cli/update_tui_adapter.go` is NOT in the write footprint" with read-evidence cited. Spot-checked against `update_tui_adapter.go` line 15: imports `updatepkg "github.com/evanmschultz/hylla/internal/update"` (not `internal/service/ingest`) — claim verified. Spot-checked against `inspect_runtime_sync.go`: `upsertInspectRuntimeRegistryEntry` exists at line 322, `inspectRuntimeRegistry` machinery at lines 32-65. Both decisions concrete + path-list explicit; no "Possibly also" remains. |
| A14 (mage check UI target coverage spot-check evidence missing) | minor | **Closed** | N.4 (lines 159-161) records L1 planner spot-check on `magefile.go`. Verified against magefile.go directly: `Check()` (line 471) calls `runDeterministicChecks(printer, session, "./...")` (line 480) which runs Format/Vet/Lint/Fixtures/Tests/Coverage/Build (lines 743-791). `(UI).Golden()` (line 598) and `(UI).VHS()` (line 611) are NOT invoked by `Check()` directly. Implication recorded by planner: `TestAppGolden_*` runs under `mage check`'s `go test ./...` transitively (no env gate); `TestTUIVHS_*` is SKIPPED (gated by `HYLLA_TUI_VHS=1`, set only in `(UI).VHS()` body line 630). Sub-drop 1.9 verification step adds explicit `mage ui:vhs` (line 117) — addresses the gap. Evidence trace coherent. |
| F2 (1.7 cascade-recursion authorization in scope or notes) | minor (sub-planner brief) | **Closed** | Sub-drop 1.7 scope (line 99) embeds: `**Cascade-recursion authorization:** per AGENT_CASCADE_DESIGN.md §5, this sub-drop's L2 planner is explicitly authorized — not merely permitted — to decompose into sub-sub-drops if the extraction + arg-handling merge exceeds droplet sizing (~200 LOC / ~3 files soft ceiling).` Cross-reference to N.7.e (line 186) for the design-risk rationale. Authorization phrasing exact match to F2's recommendation. |
| F3 (1.4 mcp_logical_traversal.go mixed-content judgment) | nit | **Closed (deferred to L2)** | Round-1 F3 was a "is the file 100% graph.nav?" question that L2 planner under 1.4 reads + decides. Round-2 PLAN.md sub-drop 1.4 scope (line 72) preserves this delegation: "Extract `graph.nav` logic from `internal/cli/mcp_logical_traversal.go` (669 lines) AND the nav-specific helpers (`graphNavItem`, ...) that today live in `internal/cli/mcp_nav.go` (155 lines)." L2 planner's own scope-bounding remains in scope per `AGENT_CASCADE_DESIGN.md §5`. No round-2 action required. |
| F4 (1.9 "explorer is read-only" assumption robustness) | nit | **Closed (mitigated)** | Round-1 F4 noted the L2 planner under 1.9 should attack the read-only assumption before its builder phase starts. N.7.d (line 185) covers Phase 2 ordering brittleness; 1.9 verification now explicitly adds `mage ui:vhs` (line 117). VHS scenarios exercise full TUI flows including any hidden ingest paths, so the gate would surface a contradiction if the assumption were wrong. Procedural mitigation in place. |
| F5 (Phase 2 loose-Paths reading reaffirmation) | nit | **Closed** | N.7.f (line 187) explicitly: "round-1 plan-QA-proof F5 noted that Phase 2 sub-drops' `Paths` should be readable as `primary-file footprint plus test-migration-as-needed` rather than an exhaustive list. The 1.10 row's enumerated paths cover the `inspect_runtime_sync.go` decision concretely; for the broader test-migration boundary across 1.8 / 1.9 / 1.10 (touching `mcp_*_test.go`, `tui_adapter_test.go`, etc.), each Phase 2 sub-planner brief at L2 must reaffirm this loose-`Paths` reading explicitly." Direct cite-back to F5; loose-`Paths` reading authorized for Phase 2. |

All 4 round-1 unmitigated falsifications and all 5 round-1 proof findings: Closed.

## Phase B — `_BLOCKERS.toml` ↔ PLAN.md consistency

| Node | PLAN.md `Blocked by:` | TOML `[[blockers]]` row | Match? |
|---|---|---|---|
| 1.0 | — (line 39) | (no row — leaf precursor; comment lines 11-12 explain) | ✓ |
| 1.1 | `1.0` (line 48) | `node="1.1" blocked_by=["1.0"]` (line 21-22) | ✓ |
| 1.2 | `1.0` (line 57) | `node="1.2" blocked_by=["1.0"]` (line 26-27) | ✓ |
| 1.3 | `1.0` (line 66) | `node="1.3" blocked_by=["1.0"]` (line 31-32) | ✓ |
| 1.4 | `1.0` (line 75) | `node="1.4" blocked_by=["1.0"]` (line 36-37) | ✓ |
| 1.5 | `1.0` (line 84) | `node="1.5" blocked_by=["1.0"]` (line 41-42) | ✓ |
| 1.6 | `1.0` (line 93) | `node="1.6" blocked_by=["1.0"]` (line 46-47) | ✓ |
| 1.7 | `1.0` (line 102) | `node="1.7" blocked_by=["1.0"]` (line 51-52) | ✓ |
| 1.8 | `1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7` (line 111; 1.0 transitive, parenthetically noted) | `node="1.8" blocked_by=["1.1","1.2","1.3","1.4","1.5","1.6","1.7"]` (line 56-57) | ✓ |
| 1.9 | `1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.8` (line 120) | `node="1.9" blocked_by=["1.1","1.2","1.3","1.4","1.5","1.6","1.8"]` (line 61-62) | ✓ |
| 1.10 | `1.7, 1.8, 1.9` (line 129) | `node="1.10" blocked_by=["1.7","1.8","1.9"]` (line 66-67) | ✓ |

Walk every PLAN.md `Blocked by:` bullet → matching TOML row exists. Walk every TOML row → matching PLAN.md bullet exists. PLAN.md is truth (per WORKFLOW.md § "_BLOCKERS.toml — Sibling Blocker Ledger"); TOML mirrors it exactly. 1.0 correctly omitted from TOML (leaf precursor, no blocker), with comment header (lines 11-12) explaining the omission. The TOML's `reason` strings are coherent with PLAN.md's scope text:

- 1.4's reason: "imports `internal/service/scope` (StringField/BoolField + scope parsers); does NOT re-copy these helpers" — matches PLAN.md line 72 "shared scope helpers `stringField` / `boolField` (also today in `mcp_nav.go`) come in via `internal/service/scope` (sub-drop 1.0) — they do NOT get re-copied into `internal/service/nav`." ✓
- 1.8's reason: "deletes duplicates of mcp_refs.go / mcp_nav.go file-level helpers + scope helpers in mcp_tools.go / mcp_nav.go (originals stayed alive through Phase 1)" — matches PLAN.md line 108 "Delete the moved-out logic from `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`, `mcp_refs.go`, `mcp_nav.go`, AND the duplicate `parseScopedRepoRef` / `parseOptionalRepoRef` definitions in `mcp_tools.go` AND the duplicate `stringField` / `boolField` definitions in `mcp_nav.go`." ✓
- 1.9's reason: "shares internal/cli package with 1.8 so serializes after it per §2.2" — TOML phrasing carries the §2.2 invocation correctly.
- 1.10's reason: "shares internal/cli package with 1.8 + 1.9 so serializes after both per §2.2" — TOML phrasing carries the §2.2 invocation correctly (round-1 A4 nit is closed at TOML level).

## Phase C — DAG check

Walk the new graph: `1.0 → {1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7} → 1.8 → 1.9 → 1.10`. Per-node trace:

- **1.0** — no inbound dependency. Source.
- **1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7** — each blocked_by `[1.0]`. No sibling-to-sibling dep. No node reaches itself.
- **1.8** — blocked_by `[1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7]`. None of these reaches 1.8 (they only reach 1.0). Acyclic.
- **1.9** — blocked_by `[1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.8]`. None reaches 1.9. Acyclic. (1.7 correctly excluded — explorer is read-only per SKETCH §6.4.2a; round-1 A15 verified.)
- **1.10** — blocked_by `[1.7, 1.8, 1.9]`. None reaches 1.10. Acyclic.

No cycles. DAG ✓.

## Phase D — New findings from revisions

None.

Adversarial pass attempted on the round-2 changes:

- **Does 1.0 violate §6.4 surface contract?** §6.4 enumerates MCP handler shrink (§6.4.1) + TUI rewire (§6.4.2) + CLI inspect/update rewire (§6.4.3). 1.0 is pure-additive helper extraction; no §6.4 surface touched. No conflict.
- **Does 1.0 violate §6.5 ACs?** §6.5.1 declares "7 service packages exist." 1.0 is NOT counted in the 7 (line 30 sub-drop count framing: "11" total = 1.0 + 1.1-1.7 + 1.8-1.10). Round-1 proof coverage map mapped 6.5.1 onto sub-drops 1.1-1.7. 1.0 is foundational infrastructure, not a §6.5 service package. Coherent.
- **Path overlap between 1.0 and any other Phase 1 sub-drop?** 1.0 paths: `internal/service/scope/**`. 1.1-1.7 paths: `internal/service/<other-domain>/**`. 1.8-1.10 paths: `internal/cli/**`. Disjoint. No overlap.
- **Does 1.4's scope contradict 1.0's exports?** 1.4 line 72: `stringField/BoolField come via internal/service/scope, NOT re-copied`. 1.0 line 36 exports `StringField`, `BoolField`. Internally consistent — 1.0's exports match 1.4's import claim.
- **New transitive blocker into 1.8/1.9/1.10?** Yes — 1.0 is transitive ancestor of 1.8 (via 1.1-1.7), 1.9 (via 1.1-1.6 + 1.8), and 1.10 (via 1.7 + 1.8 + 1.9). PLAN.md handles this explicitly at 1.8 (line 111: "(1.0 is upstream of all seven, so transitively required; not listed directly because the chain is complete via Phase 1b.)"). N.5 (line 167) restates the transitive shape for all three Phase 2 sub-drops. Coverage explicit.
- **Could 1.0's L2 planner expand the scope-helper enumeration in a way that breaks 1.1-1.7?** PLAN.md line 36 authorizes the L2 planner to "walk each helper's transitive dependencies inside `internal/cli/mcp_tools.go` / `internal/cli/mcp_nav.go` and pulls any other strictly-private helpers required for the four exported functions to compile in isolation." Bounded by the four named helpers' transitive deps — cannot grow arbitrarily. 1.1-1.7 don't enumerate which scope helpers they need beyond those four; if L2 of 1.0 surfaces an additional helper, 1.1-1.7's L2 sub-planners will discover the imports during their own builder phase. No contradiction at L1.
- **Does the 1.0 + 1.1-1.7 → 1.8 → 1.9 → 1.10 chain reduce parallelism vs round-1 baseline?** Round-1 had width 7; round-2 has width 7 AFTER 1.0 ships (line 22). Critical path: `1.0 → max(1.1..1.7) → 1.8 → 1.9 → 1.10` (5 serialized stages). Round-1 critical path was `max(1.1..1.7) → 1.8 → 1.9 → 1.10` (4 serialized stages). One additional serialized stage (1.0) — but 1.0 is small (one new package, four exported helpers + their tests, no `internal/cli` writes). Acceptable cost for closing A1's blocker.

No new contradictions surfaced.

## Phase E — §6.5 AC coverage with 11 sub-drops

| AC | Closed by sub-drop(s) | Status |
|---|---|---|
| 6.5.1 — 7 service packages exist with package docstrings; `dql.query` served by `search.RawDQL` | 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7 (each creates one of the 7 packages); 1.0 NOT counted | covered |
| 6.5.2 — no `mcp-go` types in `internal/service/**` signatures | 1.0, 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7 (each enforces in its own package) | covered |
| 6.5.3 — no Cobra / Bubbletea types in `internal/service/**` signatures | 1.0, 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7 | covered |
| 6.5.4 — no DQL literals / post-filter / response normalization in handler bodies | 1.8 | covered |
| 6.5.5a — `tuiService.{Search,...}Graph` call `service.*` directly; `invokeExplorerTool` callers gone | 1.9 | covered |
| 6.5.5b — TUI `StartMCP` / `StopMCP` UNCHANGED | 1.9 | covered |
| 6.5.5c — `tuiService.explorerMCPServer()` deleted | 1.9 | covered |
| 6.5.5d — chat-planner HTTP client path intact | 1.9 | covered |
| 6.5.6 — CLI inspect / update + MCP `hylla.ingest` both call `internal/service/ingest/Service` | 1.10 (CLI) + 1.8 (MCP handler-side) | covered |
| 6.5.7 — `mage check` green from clean tree | drop-end Phase 6 | covered |
| 6.5.8 — coverage ≥ 70%; delta zero or positive | every sub-drop via per-package `mage checkPkg` | covered |
| 6.5.9 — no new external deps | every sub-drop; verified at drop close | covered |

All 9 §6.5 ACs (12 leaf criteria with 6.5.5 expanded) still mapped. No AC double-counted; no gaps. The new sub-drop 1.0 contributes to 6.5.2 / 6.5.3 (it lives under `internal/service/scope` and must hold the no-mcp-go / no-cobra / no-bubbletea invariants too), but does NOT count toward 6.5.1's "7 service packages" tally — round-1's mapping for 6.5.1 (1.1-1.7) is preserved.

## Phase F — Notes section verification

| Note | Required content | Status |
|---|---|---|
| N.1 | γ-vs-α/β rationale + 1.0 cut origin (A1 resolution option α) | **Present** (lines 133-143). Three-cut comparison correctly recapitulates SKETCH §6.7.6. 1.0 origin explicitly attributed to "plan-QA round 1 / falsification A1" (line 141). Critical-path comparison documented. |
| N.2 | Pure-additive invariant covering 1.0 + 1.1-1.7 | **Present** (lines 145-149). First sentence: "Sub-drops 1.0 and 1.1–1.7 MUST NOT modify any file under `internal/cli`." Spec for duplicate-helper-stays-through-Phase-1 explicit; deletion landed in 1.8. |
| N.3 | Behavior change forbidden in Drop 1 | **Present** (lines 151-153), unchanged from round-1. |
| N.4 | `mage check` UI coverage evidence (closes A14) | **Present** (lines 155-161). Magefile.go inspection result documented: `(UI).Golden()` covered transitively by `mage check`'s `go test ./...`; `(UI).VHS()` SKIPPED (env-gated). Sub-drop 1.9 verification adds `mage ui:vhs` step. Independently re-verified against magefile.go lines 471-484, 597-645. ✓ |
| N.5 | `_BLOCKERS.toml` shape covering all 11 sub-drops | **Present** (lines 163-167). Expected shape enumerated explicitly: 1.0 leaf → 1.1-1.7 each `["1.0"]` → 1.8 `["1.1"-"1.7"]` (1.0 transitive) → 1.9 `["1.1"-"1.6","1.8"]` (1.7 excluded) → 1.10 `["1.7","1.8","1.9"]`. Matches TOML body exactly. |
| N.6 | Sub-planner brief shape | **Present** (lines 169-178), unchanged from round-1. |
| N.7.a-f | Risk rows including N.7.e (cascade-recursion auth) + N.7.f (Phase 2 loose-Paths) | **Present**. N.7.a-d unchanged; N.7.e (line 186) authorizes 1.7 cascade recursion; N.7.f (line 187) reaffirms Phase 2 loose-`Paths` reading per round-1 F5. |
| N.8 | Corrected MCP-side line totals (~5000) | **Present** (lines 189-193). Restates round-1 A2 / F1 finding: SKETCH §4.13's ~4724 omits `mcp_refs.go` (121) + `mcp_nav.go` (155); corrected total ~5000. SKETCH frozen post-§8 sign-off; correction recorded HERE per round-1 falsification's required revision. |

All required Notes subsections present and coherent. No drift between Notes content and PLAN.md sub-drop rows.

## Phase G — Memory + adjacent work

- **v1/v2 naming check.** Read full PLAN.md. No `v1`/`v2`/`version 1`/`version 2` patterns. (The string `v25` appears in CLAUDE.md tech stack as `DGraph v25` — unrelated.) ✓
- **§8 LOCKED leak check.** Scanned PLAN.md for tier names (`scoped-read` / `scoped-edit` / `full`), transport flags (`--transport=stdio` / `streamablehttp`), tool-allowlist flags (`--allow-tools=*`), capability flags (`--allow-mutation` / `--allow-ingest`), shadow flags (`--shadow-*` / `auto_cleanup`), mutation tools (`hylla.graph_edit.*` / `hylla.shadow.*`), env-var overrides (`HYLLA_SCOPE_*`), and `MCPInstanceConfig`. **Zero matches** — Drop 1 scope is pure refactor; §8 LOCKED inputs land in Drops 2-5 only. (Note: `HYLLA_TUI_VHS=1` appears in N.4 — that's a verification env var, not a §8 axis.) ✓
- **DROP_2 cross-impact.** PLAN.md scope (line 16) + N.3 invariant explicitly forbid behavior change. No DROP_2 entanglement. SKETCH §2.6 also documents "Drop 1 lands on `main`; DROP_2 is independent" (per round-3 C2 closure). ✓

## Verdict

**PASS.** Phase A: all 4 round-1 unmitigated falsifications (A1, A2, A3, A14) and all 5 round-1 proof findings (F1-F5) closed. Phase B: PLAN.md ↔ TOML consistent across all 11 sub-drop rows. Phase C: DAG acyclic. Phase D: no new contradictions from the round-2 revisions. Phase E: §6.5 AC coverage preserved across 12 leaf criteria. Phase F: all 8 Notes subsections (N.1-N.8) present and coherent with PLAN.md sub-drop rows. Phase G: clean — no v1/v2 / §8 / DROP_2 leakage.

Plan ready to descend to Phase 3 (discuss + cleanup) and Phase 4 (build) per WORKFLOW.md.

## Hylla Feedback

Two minor frictions during round-2 evidence-gathering, both small enough to record but neither blocks the review.

- **Query**: `hylla_search_keyword query="externalInspectTitleFromMCPArgs" fields=["content"]` against `github.com/evanmschultz/hylla@main`. **Missed because**: zero results despite the symbol being a private function actively defined in `internal/cli/inspect_runtime_sync.go` (a file that exists in `main`, ingested with snapshot 3 per Hylla's response). Same shape as round-1's `stringField` miss — `visibility_mode: public_only` (the default) drops private-function content matches. **Worked via**: `Read /Users/.../internal/cli/inspect_runtime_sync.go` directly; private function visible at line 322 (`upsertInspectRuntimeRegistryEntry`). **Suggestion**: when keyword fields explicitly include `content`, even `public_only` should surface matches whose call sites are in public functions OR whose definitions appear in production (non-test) code — the current cut treats the function's visibility as the gate even when the user is searching content.
- **Query**: `hylla_search_keyword query="upsertInspectRuntimeRegistryEntry"` — also zero hits. Same `public_only` filter behavior. Worked via `Read` fallback. Suggestion same as above.

Otherwise Hylla's `hylla_node_full` was the load-bearing tool for verifying `tuiService.UpdateArtifacts`'s `code.depends_on` set (confirmed `internal/cli/tui/UpdateArtifactsRequest`, `internal/update.Service` not in the dep list — supports the planner's "update_tui_adapter.go does NOT use internal/service/ingest" claim). The hybrid-search + node-full path remains the most reliable route once any foothold is found.
