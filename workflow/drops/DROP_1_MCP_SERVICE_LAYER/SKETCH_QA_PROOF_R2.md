# Drop 1 — SKETCH QA Proof — Round 2

**Verdict:** pass
**Reviewed sketch:** SKETCH.md (post-QA-round-1 revisions, 2026-05-09)
**Round-1 reference:** SKETCH_QA_PROOF.md (verdict: fail)

## Summary

All round-1 proof findings (F1 BLOCKER, F2 MAJOR, F3-F9 + F12 + F14 minors) and round-1 falsification unmitigated attacks (A1, A2, A4, A10) listed in the appendix are Closed in the revised sketch with surgical, well-cited revisions. The sizing-math correction (F1) is arithmetically valid (`1817 + 564 + 697 + 669 + 977 = 4724`), the §6.7.6 reasoning chain now anchors correctly on `AGENT_CASCADE_DESIGN.md §5.3` (verified at line 144 of the cascade design — "if a planner node's output contains more than one Go package... it must decompose into child planners"). The orthogonality-to-independence reframe (A2) properly distinguishes API-surface independence from runtime join validation, and §5.1 specifies four concrete fail-loud rules. The four-role TUI expansion (A1) cleanly enumerates `tuiService`'s MCP responsibilities with matching ACs (6.5.5a-d) and an integration test (6.6.9) that closes the chat-planner risk. The decision-smuggling fix (A4) locks §8.6 in §2.5 with explicit reasoning. The `_BLOCKERS.toml` discipline (A10) lands in §6.8 ContextBlocks with the matching RiskNote 6.7.9.

No new errors introduced by the revisions. No memory-rule violations. One minor advisory in Phase C about stale package count in the drop's `PLAN.md` header (8 packages including `dql`, vs. the revised SKETCH's 7) — not a SKETCH defect because PLAN.md is stamped from `_TEMPLATE/` pre-revision; flag for Phase 1.2 planner spawn.

## Phase A — Round-1 finding closure

| Finding (round 1) | Severity | Status | Sketch reference (round 2 verification) |
|---|---|---|---|
| F1 (sizing math: bytes vs. lines) | blocker | **Closed** | §4.13 line 93 lists per-file line counts (1817 / 564 / 697 / 669 / 977 = 4724 lines via `wc -l`); §6.7.2 line 201 says "977 lines"; §6.7.6 line 205 anchors on `AGENT_CASCADE_DESIGN.md §5.3`. Arithmetic verified: 1817+564+697+669+977 = 4724 ✓. |
| F2 (tool count) | major | **Closed** | §4.4 line 78 reads "16 tools registered as a static hard-coded sequence." Bullet enumeration at lines 80-84 still lists 16 tools — count + list now agree. |
| F3 (`registerTools` line span) | minor | **Closed** | §4.4 line 78: "function span lines 19-212; `AddTool` call sequence lines 24-211." §11 line 326 also cites both spans correctly. |
| F4 (chat-planner cite) | minor | **Closed** | §4.12 line 92: "Chat planner uses real HTTP MCP via `mcpclient.NewStreamableHttpClient` (called from `runMCPToolLoop` in `tui_adapter.go`)." §11 line 329 reference points at `runMCPToolLoop`. |
| F5 (SPAWN_PIPELINE.md range) | minor | **Closed** | §3.1 line 58: cites `tillsyn/main/SPAWN_PIPELINE.md:51` for the bundle-only fact; argv shape attributed separately to `tillsyn/main/workflow/drop_4c_6/SKETCH.md` §2 line 112. Two separate cites for two separate facts. |
| F6 (`agents.toml` snippet format) | minor | **Closed** | §3.3 lines 60-64: snippet rendered single-line per source. Lead-in line 60 explicitly says "single line in source, reproduced single-line here." |
| F7 (till-gdd attribution) | minor | **Closed** | §3.5 line 67: cites `drop_4c_6 SKETCH §3.5 line 160` (corrected from `§3.5.1`). |
| F12 (planner-judges → §5.3 mandates) | minor | **Closed** | §6.7.6 line 205: "MANDATES sub-drop decomposition" (replaces "planner judges"). Reasoning chain explicitly cites `§5.3` package-count clause. |
| F14 (ValidationPlan sentinels) | minor | **Closed** | §6.6 added five new sentinels — 6.6.6 ingest-pipeline grep (line 192), 6.6.7 `go.mod` diff (line 193), 6.6.8 DQL keyword grep (line 194), 6.6.9 chat-planner integration test (line 195), 6.6.10 `explorerMCPServer` deletion grep (line 196). Exceeds the two requested in the appendix. |

## Phase B — Falsification round-1 unmitigated attacks closure

| Attack (round 1) | Severity | Status | Sketch reference (round 2 verification) |
|---|---|---|---|
| A1 (TUI 4 roles) | blocker | **Closed** | §6.4.2 lines 162-166 has four explicit subsections — (a) explorer screens REWIRE, (b) `StartMCP`/`StopMCP` UNCHANGED, (c) `explorerMCPServer()` DELETE, (d) chat-planner HTTP client UNCHANGED. ACs 6.5.5a-d (lines 175-179) verify each independently. Integration test 6.6.9 (line 195) confirms chat-planner end-to-end. RiskNote 6.7.8 (line 207) explicitly names the four-role risk. |
| A2 (orthogonality) | major | **Closed** | §5 (line 100): "**five independent axes**" + "interact via validation rules. **Conflicting tuples fail-loud at instance startup with a structured error**" replaces "five orthogonal axes." §5.1 (lines 112-121) specifies four concrete join-validation rules: capability×tool list (mutation), capability×tool list (ingest), shadow×capability (auto-copy), scope×tool list (bound-param compatibility). Drop 1 introduces `core.MCPInstanceConfig` validation entry point; Drops 2-4 wire the rules. |
| A4 (decision smuggling) | major | **Closed** | §2.5 line 50 LOCKS the by-domain split: "**By-domain service-layer package split is LOCKED.**" Reasoning given (testability + package-doc + isolation > flat alternative). §8 line 282: "Six gating decisions (was seven; §8.6 by-domain split was locked in §2.5 per A4)." Open-decision count went 7→6, decision count is consistent. |
| A10 (_BLOCKERS.toml) | major | **Closed** | §6.8 line 216 ContextBlocks: "constraint (high): droplets touching `internal/cli/mcp_*.go`...MUST be serialized via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2`." §6.8 line 222 references `AGENT_CASCADE_DESIGN.md §2` and `§2.2`. RiskNote 6.7.9 (line 208) names the discipline + cites `WORKFLOW.md § "_BLOCKERS.toml"`. |

## Phase C — New findings introduced by revisions

None.

Notes on edge-cases that I checked and found clean:

1. **Arithmetic** — `1817 + 564 + 697 + 669 + 977 = 4724`. Verified by hand. §4.13, §6.7.2, §6.7.6 all use these numbers consistently.
2. **Package count consistency** — §2.5, §6.2, §6.5.1, §6.7.6, §9.2 all say 7 packages (`dql` merged into `search`). §6.2 line 149 explicitly explains the merge: "`handleDQLQuery` is small and shares the search package's DI surface." §6.8 decision (normal) at line 218 also restates "7 packages." Internally consistent.
3. **Open-decision count** — §8 line 282 declares "Six" and lists 8.1-8.6 (six entries). §2.5 locks the former §8.6 (by-domain split); the new §8.6 is the renamed CLI-flag-vs-env-var (was §8.7). Renumbering is correct.
4. **§6.4.2 four-role expansion vs. §6.5.5 ACs** — (a) wires 6.5.5a, (b) wires 6.5.5b + 6.6.9, (c) wires 6.5.5c + 6.6.10, (d) wires 6.5.5d + 6.6.9. Every responsibility has a verifier. No orphans.
5. **§6.5.4 (formerly soft-target handler line count)** — replaced with testable invariant: "No MCP handler in `internal/cli/mcp_*.go` contains DQL string literals, post-query filter logic, or DQL response normalization" (line 174). Verifiable via grep (6.6.8). Aligned with falsification round-1 A6 recommendation.
6. **§7.1 Drop 2 commitment** — "Context7 check on v0.46.0's exact API surface is the first droplet" (line 233). Round-1 falsification A11 was Accepted; the sketch correctly carries forward Drop 2's first-droplet Context7 verification. ContextBlocks decision at §6.8 line 220 also explicitly defers Context7 verification to Drop 2.
7. **Chat-planner integration test path (6.6.9)** — covers both 6.5.5b and 6.5.5d correctly per §6.5 lines 177 + 179.
8. **`explorerMCPServer()` deletion** — §6.4.2(c) handles the "remaining caller" edge case explicitly: "If a builder finds a remaining caller during extraction, the planner is alerted and the call site migrates to direct service calls in the same droplet." Closed cleanly.

**Minor advisory (non-blocking)**: the drop's `PLAN.md` header at line 6 still lists 8 packages including `dql`. The revised SKETCH dropped `dql` (merged into `search`), so PLAN.md is stale. **Not a SKETCH defect** — PLAN.md is stamped from `_TEMPLATE/` and the planner subagent re-authors it in Phase 1.2. Flag for orchestrator: when spawning the Phase 1.2 planner, hand it the revised SKETCH.md so it produces a 7-package decomposition, not 8.

## Phase D — Memory-rule + adjacent-work conflicts

- **v2 naming check** (`feedback_no_v2_naming.md` rule active 2026-05-09): pass. Visual scan of the full SKETCH for "v1" / "v2" / "version 1" / "version 2" / "v 1" / "v 2" patterns found only:
  - `v0.46.0` — `mark3labs/mcp-go` library semver (lines 76, 124, 220, 233, 343).
  - `version_start` / `version_end` / `version_start/end` — DQL schema predicate names (lines 31, 90, 254).
  - `as_of_version` — proposed query input (line 90).
  - `snapshot_start/end` — DQL schema (line 90).
  - "old version stays intact" / "prior version of every row" — version-row semantics in DQL (lines 31, 90).
  None of these reference Hylla product/project versioning. Library semver and DB-schema predicate names are out of scope for the rule. Clean.
- **Pre-MVP rebuild framing check** (`project_hylla_pre_mvp.md`): pass. The SKETCH frames Drop 1 as a service-layer extraction foundation for downstream Drops 2-5 (§1, §6.1). No claim that the project has shipped users or that this is a v2-style upgrade. The "no behavior change" framing (§6.1, §6.8 ContextBlocks line 213) is a refactor invariant, not a "preserve user-facing parity" claim. §10 lists what's out-of-scope for this drop without invoking shipped-product vocabulary. Clean.
- **DROP_2 branching ambiguity**: advisory. Project `PLAN.md` line 22 adds DROP_2 ("Hylla SPEC.md — foundational specification for the rebuild on a new branch"). The revised SKETCH does **not** specify which git branch Drop 1's work lands on. If DROP_2 is the rebuild-on-a-new-branch initiative, Drop 1's service-layer extraction probably lands on the current `main` branch, but that's not stated. The SKETCH makes no branching claim that conflicts with DROP_2; the silence is the only issue. Recommend the orchestrator confirm with the dev whether Drop 1 lands on `main` or on the rebuild branch before Phase 1.2 planner spawn. **Not a SKETCH defect** because no claim was made; flagging here for orchestrator follow-up.

## Hylla Feedback

None — round 2 was a verification pass over the revised SKETCH.md against round-1 QA findings, the project PLAN.md, the cascade design doc, and memory rules. All evidence-gathering used direct `Read` on the revised SKETCH, the round-1 QA files, and the relevant cascade-design + project-PLAN files. The SKETCH is an MD file (not Go code), so `hylla_search` was N/A — Hylla's Go-only index doesn't cover MD content per `CLAUDE.md` § "Code Understanding Rules" rule 3. Bash `grep` was sandbox-denied for `v1/v2/version` pattern checks; visual scan of the full SKETCH content (read in single pass) sufficed. No tooling friction worth recording.
