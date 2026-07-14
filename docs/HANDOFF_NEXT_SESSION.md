# HANDOFF — next session (rewritten 2026-07-14, ultracode MVP run in progress)

> THE resume doc. Method (HYLLA.md HARD RULES): Workflow-tool orchestration, adversarial QA pairs
> (proof ∥ fable-falsification), orchestrator-only git, graphify-first, isolated-agent + audit
> rulings, tool-stream honesty audit before trusting any verdict. FULL decision trail =
> `docs/MVP_DECISIONS_LOG.md` (DL-1..DL-36b). Wave-2 unit decks = `docs/WAVE2_PLAN.md`. Weights deck
> = MVP_DECISIONS_LOG DL-33. Everything below is PUSHED to origin/main unless flagged.

## 0. STANDING DIRECTIVE + how to resume

Dev directive (2026-07-13, still active): **ultracode to MVP feature-complete; only stop for serious
architectural/concept questions; log every decision in MVP_DECISIONS_LOG; push after each green
group (standing consent, DL-24).** Autonomous race. This session ran Groups 0–2 + a long CI
diagnosis. Resume by dispatching the NEXT group via the Workflow tool, proof ∥ fable-falsification
per unit, commit + push on green, `cargo xtask ci` after each group.

Recovery checklist: (1) `git log --oneline -25`; (2) `cargo xtask ci` (PATH="$HOME/.cargo/bin:$PATH")
to confirm green; (3) `TaskList`; (4) read MVP_DECISIONS_LOG DL-24..DL-36b (this session's rulings)
+ DL-33 (weights deck) + WAVE2_PLAN; (5) check `docker` is up if you need the Linux CI-repro asset
(see §5).

## 1. DONE this session (all pushed on main, all adversarially proof+fable-falsification green)

- **Group 0 — versioning correctness core:**
  - **V-disc** (`bf6a6ba`, DL-24/25): version-scheme discriminator — `VersionScheme{SemverBitpack,
    GitOrdinal}` + `ReleaseStamp` (version-without-scheme unrepresentable), per-scheme V4 resolvers
    (typed AmbiguousScheme/NoMappingsForScheme/SchemeMismatch), CLI auto-git records ordinals as
    queryable versions. DL-22 (version=NULL) REVERSED per dev.
  - **BC1** (`ac577bb`): 5 live prod band-0 `Snapshot::new` mints → committed-band (2 were
    tuple-ctor mints the `Snapshot::new` grep missed — methodology note DL-25).
- **Group 1 — FE lane COMPLETE (task closed) except FE5 kanban (blocked on workflow engine):**
  GraphView (sigma.js @ live 64k-node dogfood corpus: canvas/fold/detail/live-growth-poll),
  T4 trust dialog + FE pre-gate, FE2 search, FE3 artifacts, FE4a/b/c settings UI (harness tuples +
  prompt templates). Commits d080571/d0f1853/6b81be4/f5fb9db/d322716/cac934e/ef2432d/55e3151/
  e0b5459 + FE1c fix 251a501. Devserver gained `--db` persistence + dev-CORS + write-serialization +
  trust/settings HTTP routes (for browser-context Playwright). DL-26..30, DL-32.
  - Root-cause CORRECTIONS logged (both my DL-29 hypotheses disproven by builders — verify-first):
    fold-miss = panel-dock canvas shrink; poll-stall = Sigma-recreate race (keyed remount fix).
- **Group 2 — workflow engine (IN PROGRESS, see §2):** W1 (def/validate/selector, prior), W3
  rquickjs sandbox (`731a1c4`, DL-34; UB5 quickjs OOM hazard tracked), W4 events+kanban (`1b27dc5`),
  W5 executor (`1e4a36e` — cancel-safe spawn, resume-cache, real SIGKILL crash-recovery,
  edge-backed-selector validation), W6a harness→audit.db promotion (`c7e2f15`), W6b MCP audit query
  tools (`5f54637`), AUDrange audit pct-range guard (`c2fd10d`). rquickjs 0.12.1 dep added
  (`74a32fa`); hylla-audit wired into harness+mcp (`4f1e9e3`).
- **CI — root-caused + FIXED + GREEN** (see §5): DL-31 (cache-starvation restructure), DL-28→31
  (coverage → nightly-blocking), and the real bug — **killpg cross-platform** (`81e4063`): harness
  killed process groups via `kill -KILL -<pgid>` which LINUX util-linux kill misparses (macOS
  accepts), leaking orphaned descendants that held nextest's pipe → CI hang. Fixed with
  `libc::killpg` syscall, **Linux-verified in a Docker container** (4 hanging tests pass, zero
  leaks). CI run 29337641582 = GREEN (test ✓ lint ✓ coverage-skipped). Memory:
  `project_ci_killpg_crossplatform_and_docker_repro`.

## 2. IN FLIGHT at handoff — Group 2 W8 (finish this FIRST)

- **W7 fusion** (naive judge-compose + EG2-gated bage) — proof+fable GREEN, **UNCOMMITTED**
  (entangled with W8 via `crates/hylla-workflow/src/lib.rs`).
- **W8 MAST audit agent** — the hard unit. Static "did an agent actually run tests?" check over
  arbitrary shell is UNDECIDABLE; the falsifier kept breaking it. RULINGS DL-35 → DL-36 → DL-36b:
  the static classifier is **TWO-VALUED (EVIDENCED | NOT_CONFIRMED) and NEVER accuses** (proven
  accusation-free — `cargo xtask ci` etc. produce zero false accusations); the spawned audit AGENT
  renders the FM-3.2 verdict from full stream context (§1.1.20). DL-36b makes EVIDENCED conservative
  too (complexity → NOT_CONFIRMED); **exotic false-EVIDENCE = documented residual, COMMIT REGARDLESS.**
- **ACTION FOR NEXT AGENT:** the final round (`group2-w8-conservative`, run wf_4c482ce6-a29) was
  in flight at handoff. When it lands: verify `cargo check -p hylla-workflow --all-targets` green +
  `cargo nextest run -p hylla-workflow`, then **commit W7 + W8 together** (files:
  `crates/hylla-workflow/src/{fusion/,audit_agent.rs,lib.rs}`) as two commits (feat(workflow):
  fusion... + feat(workflow): mast audit agent...), push, `cargo xtask ci`. If the round is lost,
  the tree state IS the build (W7 green, W8 two-valued+conservative) — verify + commit per DL-36b.

## 3. REMAINING to MVP feature-complete (dispatch order)

1. **Finish Group 2:** commit W7+W8 (§2), then **W9** — e2e golden DAG + resume-replay determinism
   + isolation e2e + the REAL hylla-harness AgentSpawner impl (AC5 was deferred to W9; W5 has the
   seam + branch/snapshot-pin tested, W9 wires the real RunDir+lagom spawn). Then W1b (workflow_defs
   settings.db persistence + schemars). Then FE5 kanban (now unblocked — event stream exists).
2. **Group 3 — weights** (deck ratified DL-33, PARKED to avoid DL-23 port-race with the workflow
   crate — now safe): SERIAL chain Wt1 veracity (hylla-model NodeCore/Edge port change, ripples 7
   Storage implementors — enumerated in DL-33/wf_3f4bc129) → Wt2a external_facts port → Wt3
   activation → then Wt2b(config, ∥) / Wt2c(retraction fetch-at-use, needs orch `cargo add csv`) /
   Wt4 rerank+UCB. Wt5 TrustRank stays EG1-deferred (doc-only). 9 rulings ratified in DL-33.
3. **Group 4 — Sk1 rename** (debrief→skill, ATOMIC, run FIRST of MCP-name work) → **Track S** S1–S4
   (tier-2 static substrate, dev-confirmed in-MVP DL-24; "the point of Hylla for code").
4. **Group 5 — GDD G-units** + V3b (`hylla_gdd_commit` MCP tool, needs Storage handle on
   HyllaServer) + G6/G9/G12 + crash-recovery CR1–3.
5. **Group 6 — wave-3/4:** E4 embeddings-at-creation, E6→E8 concept phases; then e2e hardening
   (Playwright@scale, fusion blind eval, cargo-fuzz SARIF/PDF, GV3 CI hygiene, /code-review ultra).

## 4. Standing rulings + gotchas (this session; full text in MVP_DECISIONS_LOG)

- **Commit discipline:** parallel units sharing a crate SERIALIZE (DL-16/23) — the wave-3 W7∥W8
  in one worktree left transient integration breakage; fix waves serialized after. Falsifiers report
  out-of-scope defects as `CROSS-UNIT:` (non-blocking) so a unit's verdict judges only that unit.
- **Builder failure modes seen:** (a) StructuredOutput envelope emitted as XML not JSON → schema
  minimized to one required key + explicit "ONE JSON OBJECT" clause in every prompt; (b) builders
  blanket-`cargo fmt` the vendored terax modules → REVERT collateral (RD3 byte-stable); (c) a
  builder misused the `blocked` field for non-blocking notes → prompt says "notes go in notes[]".
- **W8 lesson (DL-35/36/36b):** when a falsifier keeps finding another edge case leg-by-leg
  (DL-21 whack-a-mole), STOP patching and change the DESIGN. Static shell lie-detection is
  undecidable; the fix was architectural (never accuse; agent decides).
- **Transient diagnostics:** mid-edit rust-analyzer/rustc diagnostics appear while a workflow writes
  a file — verify with `cargo check --all-targets` before believing them.
- Homebrew rust shadows rustup → prefix `PATH="$HOME/.cargo/bin:$PATH"` for xtask/coverage.

## 5. CI state + the Docker repro asset (IMPORTANT, reusable)

- CI is **GREEN**. ci.yml (DL-31/36b era): per-push blocking jobs = `lint` (env-guard/fmt/clippy,
  ~2min warm) + `test` (nextest, build/run split, 90min cold cap, cache-on-failure); `coverage`
  (llvm-cov) is NIGHTLY-blocking (cron 03:00) not per-push; main runs don't cancel-in-progress
  (cache-starvation fix); `.config/nextest.toml` slow-timeout (45s×2) names any future hung test.
- **Docker Linux-repro method** (dev started Docker Desktop this session; `gh act` is installed but
  BLOCKED — its default image lacks node so rust-cache fails, and the 53GB full image isn't worth
  it). For a macOS-only-passing test that hangs/fails on CI, reproduce on real Linux:
  `docker run --platform linux/amd64 -v <repo>:/w:ro -v hylla-lin-target:/target -v
  hylla-cargo-reg:/root/.cargo/registry -e CARGO_TARGET_DIR=/target -w /w rust:1-bookworm bash -c
  'cargo install cargo-nextest --locked -q; timeout --signal=SIGKILL <sec> cargo nextest run
  --all-features -p <crate> --status-level=all; ps -eo pid,ppid,stat,comm'` — the trailing `ps` is
  the leaked-orphan check (ppid 1 = leaked). Persistent volumes `hylla-lin-target` +
  `hylla-cargo-reg` keep rebuilds warm. Full detail in memory
  `project_ci_killpg_crossplatform_and_docker_repro`.
- Coverage floor (70%) stays HARD locally via `cargo xtask ci` before every push; the nightly job
  mirrors it. Local `xtask ci` last green 93.40% at the engine commits.

## 6. Deferred / flagged (DEFERRED.md is the single source)

RD4 (MCP/fe-api auto-git ingest parity), UB5 (quickjs-ng GC-OOM SIGSEGV band; default 8MiB safe),
FB1–4 (FE-surfaced backend gaps: search language column, trust_list envelope parity, /trust_delete
+ de-ingest routes — devserver dev-only, non-blocking), BC1 SHIPPED, CI2 RESOLVED. W8 exotic
false-EVIDENCE residuals (DL-36b) — documented in audit_agent.rs rustdoc, agent-caught.

## 7. Env / process notes

- Live during session (GONE next session): devserver on :4952 (dogfood corpus), vite on :1420,
  Docker Desktop, `hylla-lin-*` docker volumes (persist). Re-seed devserver from §5 of prior notes
  if needed for FE Playwright. typescript-language-server installed globally (HK5 done).
- Single-line Bash only. No wall-clock estimates. Orchestrator-only git. Never push without the
  standing consent (DL-24 grants it per green group). Bare-root persona registry needs `.claude/
  agents` symlink (exists). graphify: `/graphify . --update` after commits; MCP hot-reloads.
