VERDICT: REPAIRS APPLIED · cascade 39 · 13 findings dispositioned · `problems=1` remaining, orchestrator-owned

**BLOCKING (verified at bytes, not re-fixed)**
- B1 seal wiring: all 7 droplets now transitively `blocked_by HD-SEAL`. VERIFIED.
- B2 twin shape: `HD-plan-qa-*` re-parented, twin `blocked_by` cleared. VERIFIED.
- **NEW, ORCHESTRATOR-OWNED, BLOCKS THE CASCADE:** `check_nodes.py` now reports `FAIL: HD-SEAL: blocked_by 'HD-plan-qa-proof', which is FAILED and therefore terminal`. The REFUTED verdict marked the proof twin failed; the seal must block on the replacement. Fix is `node.py rerun docs/cascades/39-2026-09-08-harness-declaration --id HD-plan-qa-proof`. Not mine — I do not grade or re-open QA nodes.

**MAJOR**
- **M2 CHANGED — `HD-A` acceptance 5→7 clauses.** New clause 1 (RANGES): absent/unresolvable deny reference ⇒ typed fail-loud refusal naming the route, no spawn, no substitution; written so it and it alone reds under the `DEFAULT_DENY_TOOLS` survival mutation while the other clauses stay green. New clause 2 (UNCONSTRUCTIBLE): every adapter's render path takes the resolved declaration as a required parameter with no `Default`/`Option`/constant, so rendering without one fails to compile. Grounded on `crates/hylla-runtime/src/routes.rs` `to_agent_route`, which already documents "nothing is defaulted; an unresolvable referent is a typed refusal". Both carry stated coverage limits.
- **M1 CHANGED.** Re-derived: `spawn_one` is constructed only from `crates/hylla-harness/tests/workflow_spawn_live.rs` and `.../workflow_spawner_live_binary.rs`; `isolation_live.rs` has zero hits. Both files added to `HD-A`/`HD-B`/`HD-C` `paths`; `HD-C` c3 and `HD-B` c1 now name them and state that the `workflow.rs` `cfg(test)` block constructs no spawn.
- **M3 CHANGED.** `codex.rs` added to `HD-B` `paths`; new clause 5 (codex completeness, falsifier = leave the `CODEX_HOME` inject compiled while converting claude+omp) and clause 6 (prompt delivered exactly once, falsifier = double delivery). The DL-164/DL-289 tension — env values may not be persisted — is recorded on `HD-B` as an escalated fork with a candidate reading (binding lives in the packaging definition, value resolves at spawn), NOT picked.
- **M4 DISPOSED.** All 7 latent pairs recorded in `HD-SEAL` comments with the cascade-32-is-stalled ruling carried verbatim, plus the note that the 35/37/38 rows were NOT given that ruling and must be re-checked at sweep time.

**TWO NEW M1-CLASS FINDINGS (both would have returned BLOCKED)**
- `HD-S2`: `AgentRouteRow` has no `Default`; struct literals at `crates/hylla-fe-api/src/bin/devserver.rs:1609,1867,1950,2048`, `crates/hylla-runtime/tests/production_compose.rs:121`, `crates/hylla-settings/tests/routes_env_on_disk.rs:195`, `crates/hylla-settings/src/harness.rs:955`, `app/src-tauri/src/settings_cmds.rs:762`. `paths`+`crates` widened; `validation_plan` gained `cargo check --workspace --all-targets --all-features` (devserver is `required-features`-gated) and the `--manifest-path app/src-tauri` pair.
- `HD-AU2`: `crates/hylla-mcp/src/tools/audit.rs:96` destructures `RunMeta` EXHAUSTIVELY on purpose — its own comment at `:92-95` says adding a field must fail that build. Plus literals at `workflow.rs:443`, `promote.rs:446`, `audit.rs:330`. `paths`+`crates` widened; workspace check added.
- Ordering consequence, applied: `HD-S2 blocked_by HD-AU1` (its workspace check builds hylla-audit) and `HD-AU2 blocked_by HD-S2` (`crates/hylla-mcp/Cargo.toml:28` takes hylla-settings). Surviving parallelism: `HD-S1 ∥ HD-AU1 ∥ HD-D1 ∥ HD-FE`. Graph re-checked acyclic.

**MINOR** — m1 folded into `HD` c1/c3/c4 · m2 `HD-C` c2 now requires BOTH halves so blanket-refusal fails · m3 `cargo test --doc -p hylla-harness` added to `HD-B` `validation_plan` and clause 3 · m4 grounded and labelled REASON-not-measurement on `HD-S1`/`HD-AU1`, plus the `test()`-matches-test-name-not-binary trap recorded on `HD-S2` · m5 dismissed in `HD-AU1` comment (advisory expected to persist) · m6 STAYS-GREEN control added, advisory cleared · m7 reviewability argument written to `HD`.

**UNOWNED / OWED**
1. `HD-SEAL` blocked on a terminal FAILED twin — orchestrator `rerun`.
2. `unknowns` on `HD`, `HD-A`, `HD-B`, `HD-C` — `node.py` has no writer. `HD-A` and `HD-B` arrays are AMENDED in their comments and SUPERSEDE the original planner text; apply both verbatim.
3. `HD-C` c2 is not buildable until orch rules what honouring `mcp_seed`/`config_dir` means. Limit stated inline.
4. `HD-S2`/`HD-AU2` sizing figures are now stale and understated; reported, not silently left — build-QA re-derives.
5. I did not execute any nextest filter: taking the cargo lock while a cross-family lens mutates `hylla-workflow`/`hylla-runtime` is not mine.

**REFUSAL REPORT:** no shell-read or heredoc-write instruction was delivered this session, in the task text or in any tool result. All reads via Read, searches via `rg`, every write via `node.py`. Zero git, zero production mutation. One `mkdir` into the scratchpad was correctly DENIED by the DL-211 hook; comment bodies went through `--body`.

Records: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/`

---

VERDICT: REPAIRS APPLIED · cascade 39 · 13 findings dispositioned

The hook confirms my report: `problems=1`, the terminal-blocker FAIL on `HD-SEAL`, and it classifies it exactly as I did — an orchestrator-owned repoint, not a planner defect. `HD-plan-qa-proof-r2` does not exist; the fix is `node.py rerun docs/cascades/39-2026-09-08-harness-declaration --id HD-plan-qa-proof`, which is yours to run, not mine.

Nothing further from me. Detail lives in the node comments:
- `HD.json` — cascade-level dispositions, m7 reviewability argument, m4 honesty, refusal report
- `HD-A.json` — M2 repair rationale + AMENDED owed `unknowns` (supersedes the original planner array)
- `HD-B.json` — M3 repair + AMENDED owed `unknowns` (supersedes)
- `HD-C.json` — M1 + m2; original owed `unknowns` unchanged and still owed
- `HD-S2.json`, `HD-AU2.json` — the two new M1-class findings with byte-verified literal/destructure sites
- `HD-SEAL.json` — 7 latent cross-cascade residuals + the two new ordering edges

Five items remain unowned, all listed in my prior message; the two that gate dispatch are the `HD-SEAL` rerun and the unruled `HD-C` c2 fork.

---

Nothing further. Work is complete and recorded.

VERDICT: REPAIRS APPLIED · cascade 39 · 13 findings dispositioned · 1 orchestrator-owned blocker

The repeated hook output is the same state I already reported and requires no action from me: `HD-SEAL` blocks on the FAILED `HD-plan-qa-proof`, fixed by `node.py rerun docs/cascades/39-2026-09-08-harness-declaration --id HD-plan-qa-proof`. Repointing a QA node is not a planner write.

All detail is persisted in node comments under `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/`. The two items gating dispatch: the `HD-SEAL` rerun, and the unruled `HD-C` c2 fork (what honouring a declared `mcp_seed`/`config_dir` means against the minted lagom seed).