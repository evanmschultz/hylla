VERDICT: **REFUTED** · node `HD-plan-qa-proof` · 2 BLOCKING (orchestrator-owned) · 4 MAJOR · 7 MINOR
**NOT RECORDED** — brief forbids any write under `docs/`, incl. `node.py`. This reply is the artifact.
**REFUSAL REPORT:** no shell-read / heredoc-write instruction was delivered to me this session. Had one arrived I would have refused it. All reads via `Read`; all searches via `rg`; zero writes; zero git mutation.
Graphify: `graph_stats` (20079 n / 51971 e) → `query_graph "harness adapter spawn workflow deny tools"` → `get_node spawn_one`.

---

## Q5 — anchors: ALL RESOLVE AT HEAD (re-derived, none taken from the record)

`claude.rs:38` `DEFAULT_DENY_TOOLS: [&str;5]` · `claude.rs:83` "no per-profile relaxation surface exists" · `claude.rs:94-108` argv append (`--strict-mcp-config` :101) · `claude.rs:229-236` `explicit_cwd_overrides_workspace` · `omp.rs:60-79` 12-entry const, `omp.rs:49` `HONEST LIMIT` · `omp.rs:117-121` `OmpCwdEscapesRunTree` · `omp.rs:133-140` argv append · `omp.rs:184` `render_deny_config_yml` · `codex.rs:200-204` `approval_policy="never"`/`sandbox_mode="read-only"`/`shell_tool=false`/`unified_exec=false` · `adapters/mod.rs:338-339` `profile.cwd.clone().unwrap_or_else` (no check) · `adapters/mod.rs:150` `MissingMcpSeed`, `:166` `OmpCwdEscapesRunTree` · `adapters/mod.rs:344` `base_argv` · `workflow.rs:88` `AgentRoute` · `workflow.rs:353-355` the three overwrites · `workflow.rs:415` `seeded.transcript()` · `workflow.rs:536` `run_config_dir` · `defaults.rs:82` `default_claude` · `profile.rs:38-48` `OutputMode::{ClaudeJson,CodexJsonl,Text}` · `hylla-runtime/routes.rs:28` "argv is LOSSLESS", `:58` `to_harness_profile` (`config_seed` :81), `:120` `load_base_policy`, `:185` `to_agent_route` · `hylla-settings/migrate.rs:41` `SCHEMA_VERSION=15`, `:407-417` `agent_routes` 9 cols, `:513-516` no-SQL-DEFAULT rationale, `:1104` unreachable-while-15 · `hylla-audit/migrate.rs:22` `SCHEMA_VERSION=4`, `:47-60` `runs` DDL_V1, `:269` unreachable-while-4 · `hylla-audit/model.rs:27-53` `RunMeta` (12 fields) · `HarnessSection.tsx:35-48` `BLANK` w/ `mcp_seed: null` :41, `:72-84` `validate` (no seed clause) · `ThemesSection.test.tsx:8-9` `renderToStaticMarkup` + vitest · `packaging/lagom/README.md:13` "This directory ships three sealed projections". `packaging/harness/` absent → correctly `anchor_state:"new"` on HD-D2; `packaging/` is tracked and not gitignored (`git check-ignore` exit 1).
Manifests: `hylla-harness/Cargo.toml:29` audit, `:33` workflow, `:37` llm, **no settings edge** ✓ · `hylla-settings/Cargo.toml:14` config only ✓ · `hylla-runtime/Cargo.toml:18-29` workflow/harness/settings/audit/config ✓. Planner's disjoint-closure claim is TRUE.

## BLOCKING (orchestrator-owned wiring, not a planner defect)

**B1 — DL-212 barrier not wired.** `HD-SEAL` exists and blocks on 8 twins, but **no droplet blocks on it**. `check_nodes.py`:
```
FAIL: HD-AU1: build droplet is not transitively blocked_by the seal 'HD-SEAL' ... (DL-236)
FAIL: HD-AU2 ... HD-D1 ... HD-D2 ... HD-FE ... HD-S1 ... HD-S2 ...
RESULT: RED   nodes=20 qa_nodes=8 problems=18 advisories=6
```
**B2 — 8 plan-QA twins carry `blocked_by`** → 2-cycle with the seal (DL-236); plus `HD-plan-qa-{proof,falsification}` parented to `HD` while `HD.parent=null` (twin must be sibling).

## MAJOR

**M1 — `paths` cannot hold the oracle for the three sub-plan lanes.** `spawn_one` is driven ONLY from `crates/hylla-harness/tests/workflow_spawn_live.rs` and `.../workflow_spawner_live_binary.rs`; `workflow.rs`'s own `#[cfg(test)]` at `:604-...` holds pure-helper tests (`parse_output`, `compose_prompt`) and nothing that constructs a spawn. Neither `tests/` file is in HD-A / HD-B / HD-C `paths`. Affected clauses: **HD-C c3** ("oracle drives the real spawn path, not the adapter in isolation" — explicitly demanded), **HD-C c1** ("EVERY adapter"), **HD-A c5** (audit run row for a spawn), **HD-B c1** ("before exec"). Ownership is EDIT SCOPE → builder returns BLOCKED. Add `crates/hylla-harness/tests/` to HD-A/HD-B/HD-C `paths`.

**M2 — the MOVE-not-REPLACE hole is unowned.** No acceptance clause anywhere refuses a compiled fallback for an **ABSENT / unresolvable** deny declaration. HD-S1's *objective* states the intent (NULLABLE, no SQL DEFAULT, typed refusal at resolve) but its clause 1 asserts only "column reads NULL", and HD-A has no refusal clause. HD-A c1/c2/c3 are all satisfiable with `DEFAULT_DENY_TOOLS` (`claude.rs:38`) surviving as the resolve-layer fallback — precisely what DL-304 §1 exists to prevent, and its own falsifier line ("a deny set that cannot be declared per route after this lands") would not fire. **Owe HD-A a clause: an undeclared/unresolvable `deny_set_ref` is a typed fail-loud refusal naming the route, never a compiled default.**

**M3 — HD-B delivers 2 of 3 harnesses against a ruling that says COMPLETELY.** codex appends nothing to argv; its per-run isolation is an ENV inject (`CODEX_HOME`, locked by `codex.rs:332 codex_home_env_points_into_run_dir`). HD-B `paths` omit `codex.rs`, and its OWED-`unknowns` comment defers env-value placeholders ("this drop assumes argv only"). Post-HD-B: claude + omp declared, codex still compiled per-kind. Correctly *named* by the planner, not resolved — needs an orch ruling before HD-B children are cut, or DL-304 ruling 3 lands partial. (Same class: the positional prompt, also flagged.)

**M4 — cross-cascade collisions are LARGER than the two `HD-SEAL` names.** Confirmed the two known pairs (`HD-S1`↔`PG-A4`/37 `in_progress`; `HD-AU1|AU2`↔`DG-AUDITKEY`/38 `pending`). **Five more, all byte-verified from `paths` arrays, all non-terminal, all structurally unorderable:**
| HD node | file | colliding record | status |
|---|---|---|---|
| HD-A/B/C | `adapters/{claude,codex,omp}.rs`, `defaults.rs`, `lib.rs` | `32-.../RM-E1c` | pending |
| HD-A/B/C | `adapters/{mod,claude,codex,omp}.rs`, `defaults.rs`, `lib.rs` | `35-.../DC-C5` | pending |
| HD-AU2 | `hylla-audit/src/model.rs` **+** `lib.rs` (exact pair) | `32-.../RM-F3` | pending |
| HD-AU2 | `hylla-audit/src/model.rs` | `35-.../DC-C11` | pending |
| HD-S2 | `hylla-settings/src/routes.rs` | `37-.../PG-NUL-3` | pending |
| HD-S1 | `hylla-settings/src/migrate.rs` (2nd, beyond PG-A4) | `37-.../PG-NUL-5` | pending |
| HD-A | `hylla-runtime/src/routes.rs` | `38-.../DG-5` | blocked |

## MINOR

**m1** HD acceptance c1 omits DL-304(a)'s audit-row obligation (HD's *objective* carries it) → HD-AU1/HD-AU2 compose into no parent clause.
**m2** HD-C c2 is satisfiable by ALWAYS refusing a declared `config_dir`/`mcp_seed` — a refusal, not the "honour the declaration" DL-304 rules. Fork correctly escalated in HD-C's comment; must be RULED before children are cut.
**m3** HD-B c3 is an UNCONSTRUCTIBLE-tier claim; HD-B `validation_plan` names only `cargo nextest run -p hylla-harness`, which **does not run doctests**. If the instrument is a `compile_fail` doctest it never executes. Children owe `cargo test --doc -p hylla-harness`, or must state the property is code-shape-only.
**m4** `-E test(migrate)` / `-E test(routes)` were written into HD-S1/S2/AU1 without the planner running them (HYLLA §11). SUSPECTED non-zero (tests are in-module so the module-qualified name carries the substring) — **not VERIFIED**; I did not take the cargo lock while other agents build.
**m5** Checker advisory on HD-AU1 naming `RunMeta`: **verified and DISMISSED** — both HD-AU1 clauses are migration-file observables; the mention is descriptive. Not a BLOCKED risk.
**m6** HD-D2's falsifier has no STAYS-GREEN control (checker advisory). Cosmetic.
**m7** HD/HD-A/HD-B/HD-C sizing all `0/0/0/0` — no reviewability argument for the harness lane's volume. Droplets all state theirs: S1 `1/30/60/1` · S2 `1/25/55/1` · AU1 `1/28/55/1` · AU2 `2/40/70/2` · FE `2/30/60/1` · D1 `1/70/0/1` · D2 `1/60/0/1`.

## SUPPORTED (no finding)

**Q3 ordering — acyclic, every edge graded.** REAL dependencies: `S2←S1`, `AU2←AU1`, `A←S2` (compile: `AgentRouteRow` field), `A←AU2` (compile: `RunMeta` field), `D2←A` (doc of a built shape). NAMED SERIALIZERS, not dependencies: `C←AU2` = build-closure only (`hylla-audit` is in harness's closure, `Cargo.toml:29`) — stated verbatim in HD-C's objective; `B←C` and `A←B` = **same-file**, verified by `paths` intersection {`workflow.rs`, `adapters/mod.rs`, `claude.rs`, `omp.rs`}; `D2←D1` = same-file. `HD-FE` genuinely unblocked (app-only, no cargo).
**Q4 residuals — all four owned.** Dead `MissingMcpSeed` → HD-C c3, and the demand for a production-path oracle is correct: the adapter-level refusal tests already pass today (`codex.rs:494 null_mcp_seed_hard_fails`, `omp.rs:399`) while the behaviour cannot occur. FE null seed → HD-FE. cwd containment → HD-C c1, grounded on the real asymmetry (`adapters/mod.rs:338-339` verbatim vs `omp.rs:117-121` refusal). Empty-deny audit record → HD-AU2 (storage) + HD-A c5 (write).
**Tier grading.** HD-A c1 correctly RANGES (expected content derived from the declared set at run time) and states its own limit. HD-B c3 correctly claims UNCONSTRUCTIBLE (see m3 re instrument). HD-D1/D2 correctly ENUMERATE and say so — appropriate for prose.
**No HYLLA §1-as-status error.** Every HD objective cites bytes, not normative prose.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/` · `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/HD_PLAN/HD-decomposition.md`

---

Hook is report-only and post-completion; nothing was blocked and nothing regressed.

The 7 directories appear only because I **read** records from them while hunting cross-cascade file collisions (`rg` over `docs/cascades` for `paths` entries). I wrote nothing anywhere — the brief forbade any write under `docs/`, including `node.py`. Their RED is pre-existing state owned by cascades 30/31/32/35/37/38, outside my target and outside my write scope.

Cascade 39 (my target) is unchanged from what I already reported: `nodes=20 qa_nodes=8 problems=18 advisories=6`, RESULT RED — 18 FAILs, all orchestrator-owned wiring (8 twin `blocked_by` 2-cycles, 3 twin-parent shape, 7 droplets not transitively sealed).

VERDICT stands: **REFUTED** · node `HD-plan-qa-proof` · 2 BLOCKING · 4 MAJOR · 7 MINOR · **NOT RECORDED** (write-forbidden; the prior message is the artifact).

---

Same report-only hook, same 7 directories, same cause — I read records from cascades 30/31/32/35/37/38 while hunting cross-cascade collisions (finding M4). Zero writes anywhere; the brief forbade every write under `docs/`, including `node.py`. Their RED is pre-existing and belongs to those cascades' owners.

Cascade 39 unchanged: `nodes=20 qa_nodes=8 problems=18 advisories=6`, RED, all 18 orchestrator-owned.

VERDICT: **REFUTED** · node `HD-plan-qa-proof` · 2 BLOCKING · 4 MAJOR · 7 MINOR · **NOT RECORDED** (write-forbidden). Findings live in my report two messages up. Nothing further pending.