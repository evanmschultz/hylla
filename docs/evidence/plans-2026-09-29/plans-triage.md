# MVP board triage, 2026-09-28 (read-only, HEAD 84118bad9)

I made no writes to the repo, board or git, and ran no builds.

- **Cards covered:** every open card whose title starts with "MVP" (about 55), plus the bug cards in backlog. I skipped the "Confirm:" cards recovered from old chats (see B17) and the "Owed:" cards other than two.
- **Running cards** are left to their lanes, as asked.
- **Card claims** were checked against the code on main where I say MEASURED. The other card text is the board's own verification from 2026-09-27.
- **Refused shell command:** one of my `rg` commands was blocked by the repo's shell-write hook as a "shell write". I split it into simpler commands.
- **Refused git command:** `git tag` in the lagom repo was blocked as orchestrator-only. Lagom's latest release is therefore inferred from `Cargo.lock` (v0.2.1), not read from its tags.

## Before any new lane starts

1. **The build disk is nearly full.** Reclaim first (`cargo clean` on finished lanes, `reap.py sweep`).
   - MEASURED: bug 192e0570 means `land.py --reap` keeps seed-cloned build dirs, so landing a lane frees no disk (reap.py:1340-1349 refuses any dir without CACHEDIR.TAG).
   - Lane L1 below fixes this, so it goes first.
2. **Most backend work collides with `mvp-ingest`.** MEASURED: that lane has 120 uncommitted files.
   - It adds a `structural_only` field to `Node`, which ripples into every place a `Node` is built.
   - It also touches the core of ingest, storage, the MCP server and settings: `hylla-ingest` (pipeline.rs, chunk.rs, split.rs), `hylla-storage-libsql` (schema.rs, reads.rs, reconcile.rs, apply.rs), `hylla-mcp` (lib.rs, registry.rs, and the concepts/gdd/ingest/skill/shadow tools), `hylla-concept`, and `prompt_seed.rs` / `prompt_profile.rs`.
3. **Two open lanes collide with each other.** MEASURED: `attach` and `mvp-small` both edit:
   - `packaging/lagom/orchestrator.toml` and `packaging/lagom/README.md`
   - `seed/lagom_policies.json` and `seed/phone_link_full_app.json`
   - `hylla-mcp` lib.rs, registry.rs and tools/card.rs
   - `hylla-fe-api` dto.rs, router.rs and work_board.rs
   - `hylla-work/src/lib.rs`, KanbanPage.tsx, client.ts, types.ts and cmd_hylla.rs
   
   Separately, seven lanes edit `GeneralSection.tsx`. Land them one at a time.
4. **Three worktrees exist that are not on your open-lane list.**
   - `wt-sqliteplan` holds uncommitted `mobile/src-tauri/Cargo.{toml,lock}`: the first step of BIG-1.
   - `wt-boardonly-default` is idle.
   - `wt-stable-build` sits at db79fad85; I don't know its state.
   - MEASURED: main's HEAD 84118bad9 already reverts the compiled messaging rule from a39773994.

## The ordered queue of (A) lanes

**Wave 1: can start now. MEASURED: no open lane touches these files.**

| # | Lane | Cards | Files | Collides with |
|---|---|---|---|---|
| L1 | lane-tooling (Python only, no cargo) | 192e0570, 86e3822c (the live-pid half), sweep-eats-live-scratch, guard-lows | `.claude/tools/{lanes,reap,land}.py` + their tests; `.claude/hooks/cargo_target_guard.py` + test | none (`attach` touches only `board.py`; `secretguard` touches only `settings.json` and a new hook) |
| L2 | workflow-engine | MEDIUM-4.3, MEDIUM-4.4, MEDIUM-4.1 | `crates/hylla-workflow/src/{fusion/*,lib.rs,def.rs,audit_agent.rs}`, `crates/hylla-runtime/src/{lib.rs,node_dispatch.rs}`, `crates/hylla-audit` | none; see B2 before starting 4.1 |
| L3 | community-detection (core) | MEDIUM-13, 555d8d36 | `hylla-search/src/analytics/community_projection.rs` + a new detect module, `hylla-search/Cargo.toml` (path dep on mapeq) | a one-line struct-field overlap with `mvp-ingest` (:366); the MCP tool comes later in L13 |
| L4 | lagom release (owned repo) | SMALL-10, 1c74b7dc | `lagom/main/crates/lagom-proxy/*`, root Cargo.toml:43 | none now; the Hylla pin bump waits for `aboutcli`, `attach` and `sessions` (all hold `Cargo.lock`) |
| L5 | bage go.mod grammar (owned repo) | BIG-9 go.mod part (DL-394 item 1) | bage repo, then the Hylla bage tag | the pin bump waits on `Cargo.lock` holders |
| L6 | fixtures + determinism | BIG-10, MEDIUM-18 part 2 | new external repos; a determinism test; `app/tests/e2e/graph-scale.spec.ts` | the CI wiring (`xtask/src/ci_job.rs`) waits for `aboutcli` and `secretguard`; needs B14 |
| L7 | LSP edge tests | SMALL-2 | `crates/hylla-foundation/tests/lsp.rs` + fixtures | none; see B15 |
| L8 | test refusal dialog | 4e149748 | `app/src-tauri/src/refusal.rs` (`dialog_mode`) | none if the fix stays out of `lib.rs` |
| L9 | SQLite iOS proof (resume `wt-sqliteplan`) | BIG-1 step 1 | `mobile/src-tauri/Cargo.*` + a probe | `appscale` if the probe needs `mobile/src-tauri/src/lib.rs`; heavy build, so reclaim disk first |
| O1 | orchestrator-only | SMALL-5, SMALL-12, 3c6cac5f remainder, MEDIUM-18 bump | `git rm app/src-tauri/src/modules/remote/pairing.rs.impl-scratch` (tracked, MEASURED); edit HYLLA.md:217 and constitution/architecture.md:344 to cite DL-377; bare-root hooks and `cas-reap-live.json`; Cosmos 3.3.0 → 3.4.1 (DL-323 item 3; check the 72h rule, then a Rule Zero graph render) | none |

What each Wave 1 lane must do, and how it is accepted:

- **L1**
  - Seed clones get a valid CACHEDIR.TAG, or `reap.py` recognises lanes that `lanes.py` minted.
  - `land.py` refuses when the pid in the lock reason is alive. MEASURED: it unlocks unconditionally at land.py:268-271, so the stale-lock half of 86e3822c is fixed but the live-pid half is not.
  - Sweeps honour a lease on agent scratch dirs.
  - The two missing guard tests are added and the `_config_keys` docstring is fixed.
  - Acceptance: reaping a seeded lane frees its build dir; reaping a lane whose owner pid is alive refuses.
- **L2**
  - MEASURED: `fuse` and `fuse_naive` are exported at hylla-workflow lib.rs:92-94 with test-only callers. Delete them once `definitions/composites/fusion.json` covers bage fusion.
  - MEASURED: `audit_workflow` (audit_agent.rs:1482) has only test callers. Call it when a run completes and persist the report.
  - Per-step retry becomes definition data, with exhaustion routed to a named target step (DL-311 item 3).
- **L3**
  - Run `mapeq` over the projection. MEASURED: no Hylla crate depends on `crates/mapeq`.
  - Read the non-member kinds from a declaration. MEASURED: `"code.ImportTarget"` is compiled in at community_projection.rs:49.
  - Default edge weights ship per DL-403 item 7.
- **L4**
  - lagom-proxy declares only the tokio features it uses. MEASURED: it inherits `full` from the workspace.
  - Held pings, a byte bound on held lines, and a stderr assertion in the overflow test.
  - Release lagom, then bump Hylla.
- **L6**
  - Create the six `hylla-fixture-*` repos plus `-scale` (DL-381).
  - An ingest-twice row diff runs on every push (DL-403 item 11).
  - The scale spec moves off `.hylla/dogfood-fe3b-e4c0.db` (MEASURED at graph-scale.spec.ts:44).
- **L7**
  - Cross-file `calls` edges tested for C, C++, C#, Java and Ruby.
  - MEASURED: only `/usr/bin/clangd` is installed; jdtls, csharp-ls and ruby-lsp are absent, so those tests must report SKIP, never PASS.
- **L8**
  - Under a test runner the app refuses on stderr with an exit code, never a GUI dialog.
  - MEASURED: `dialog_mode` defaults to Native (lib.rs:1222-1253).
  - Also find the test that launches the app without a declared data dir.

**Wave 2: after `mvp-ingest` lands. These lanes are disjoint from each other unless noted.**

| # | Lane | Cards | Files |
|---|---|---|---|
| L10 | GDD safety (highest value in this wave: edits are destroyed today) | BIG-2 units G0, G1a and G1d; verify ea288a17 | `hylla-storage-libsql/src/{reconcile,apply}.rs`, `hylla-ingest/src/pipeline.rs`, `hylla-storage/src/traits.rs`, `hylla-test-support/src/contract.rs`, `hylla-gdd/src/coordinator.rs`, bage for G1d |
| L11 | concepts end to end | BIG-3 | `hylla-concept/src/handlers/submit.rs`, `hylla-mcp/src/tools/concepts.rs`, a new `definitions/workflows/concepts.json`, wiring of `lower()` (E7b) |
| L12 | ingest core | MEDIUM-2 (U6), then MEDIUM-16 | `hylla-ingest/src/{source,git,pipeline,guard}.rs`, KNOWN_RED.txt:5; runs after L10 because both touch `pipeline.rs` |
| L13 | MCP surfaces (one lane, since every tool touches `registry.rs` and `lib.rs`) | MEDIUM-15 SARIF tool, the L3 detection tool, MEDIUM-8.3, the MEDIUM-9 `ui.workbench` tool | `hylla-mcp/src/{registry,lib}.rs` + new tool files; also after `mvp-small` and `attach` |
| L14 | settings.db | stop-seeding-prompts, settings-cli-ingest-skip, MEDIUM-8.4, BIG-7 (desktop-settings.toml, CLI `--config` / env layer, split size), MEDIUM-7 TOMLs | `hylla-settings/src/{prompt_seed,lib}.rs`, `hylla-skill/src/skilldef.rs`, `hylla-config/src/layers.rs`, `hylla-cli/src/cmd/{common,settings}.rs`, `app/src-tauri/src/desktop_settings.rs`, `packaging/lagom/*`; also after `attach`, `notices` and `mvp-small` |
| L15 | parse routes, part 2 | BIG-9a (a type declares its splitter, DL-395 item 3), EPUB book kinds (DL-378 item 6) | `hylla-ingest/src/builder/{chunk,doc,docload}.rs`, `split.rs`, `router.rs` |
| L16 | benchmark evidence | BIG-8 X3, MEDIUM-14 | `hylla-bench/src/{fusion,retriever}.rs`, a `hylla-h2h` run into docs/evidence; needs a live embedding key (the rotation card bd1a9f2d is open) |

What each Wave 2 lane must do, and how it is accepted:

- **L10**
  - G0: a working row injected between the pre-check and the candidate apply makes ingest return `EditSessionOpen`, and the row survives.
  - MEASURED: reconcile.rs:369 and :382 run `DELETE`, called from pipeline.rs:1538, and the comment at :1167-1169 admits it deletes.
  - This needs no developer answer (GDD_COPY_MODEL_PLAN:17-19).
- **L11**
  - The judge runs as a spawned harness agent (DL-193). MEASURED: it is `ChatAnalogyJudge` today (concepts.rs:1204).
  - `submit_concepts` runs the prefilter and verdict.
  - Extraction runs on containers only, and each verdict carries a confidence (DL-393 items 3-4).
- **L12**
  - U6 goes green and its KNOWN_RED line is deleted in the same change.
  - Ingest concurrency becomes a settings key. MEASURED: it is compiled at pipeline.rs:98.
  - Embedding runs in bounded parallel.

**Wave 3: after the UI lanes (`a11y-gate`, `aboutcli`, `appscale`, `attach`, `hideai`, `notices`, `phonepolish`, `mvp-small`) land.**

- **L17 settings UI:** MEDIUM-8.2, MEDIUM-8.1, MEDIUM-6.
  - MEASURED: settings still opens its own window (`open_settings_window` at lib.rs:47; `settings.html` at vite.config.ts:122).
  - MEDIUM-6 needs a "why" field carried through `ShippedDifference`.
  - Needs your screenshot OK before landing.
- **L18 sidebar controls:** the UI half of MEDIUM-9. MEASURED: `swapSides` and `moveViewToGroup` have no callers (useSidebarPanel.ts:325, :332).
- **L19 phone:**
  - MEDIUM-11.4: refuse public ntfy.sh (the rule is DL-391 item 3; the DL-393 item 2 relay is still allowed). It touches `notify.rs`, so it goes after `notices`.
  - 50223da7 pairing edge cases, after `phonepolish`.
  - The 258b8735 UX part, and timing the board RPC at idle and under load.
  - The MEDIUM-11.5 and MEDIUM-11.6 device runs, with your phone.
- **L20 CI:**
  - 7aed1d96: mount `hylla-lin-target` and `hylla-cargo-reg` in the act runner.
  - An xtask check that `rust-version` equals `rust-toolchain.toml`. MEASURED: both already say 1.98.1; the check is missing.
  - Touches `xtask/src/ci_job.rs`, so it goes after `aboutcli` and `secretguard`.
- **L21 release config:**
  - Change the app identifier `app.hylla` → `io.hylla.app` (DL-310 item 2; MEASURED at tauri.conf.json:6).
  - Add `[workspace.metadata.dist]` and the pdfium bundle in `release.yml`.
  - Do it with your stable and phone reinstall, because the identifier moves the app's macOS identity.
- **Also in this wave:**
  - ab470654: devserver settings lock (`devserver.rs`, `api.rs`).
  - 93bb2293: graph overlaps, a layout pass done with you looking.
  - BIG-11e: first-run mock-ups for your review only.
  - BIG-1: the full storage swap, planned first (DL-363; unblocks DiskANN, DL-396), after `mvp-ingest`.

## (B) Needs your ruling first

These are the numbered questions in the last section.

| Question | Cards it covers |
|---|---|
| B1 | RULING-1 (0658444c), BIG-4 (793de849), 138d65c0 |
| B2 | MEDIUM-4.1, MEDIUM-4.2 = RULING-4, MEDIUM-4.6 |
| B3 | RULING-9, MEDIUM-5 |
| B4 | RULING-2, BIG-5 |
| B5 | RULING-3, BIG-6, faeaab20, 87d7a79f |
| B6 | RULING-5 |
| B7 | RULING-10 |
| B8 | RULING-12, 8522905b (paused), MEDIUM-4.5, ea95bd29 |
| B9 | RULING-13 |
| B10 | RULING-14 |
| B11 | BIG-2 beyond G0/G1 |
| B12 | MEDIUM-11.3 |
| B13 | MEDIUM-19 |
| B14 | publishing the BIG-10 fixture repos |
| B15 | installing language servers for SMALL-2 |
| B16 | audit questions 290e7e1b and 92afda54 |
| B17 | the "Confirm:" cards (22 waiting, 3 in backlog) |
| B18 | 352e5fad (updater dependency) |

## (C) Already done or superseded

| Card | Evidence |
|---|---|
| SMALL-1 (.env.example) | MEASURED done (7b013b706): not_read.rs:263 "an env template is read"; router.rs:60 `dotenv` route |
| SMALL-3 (PDF gate over MCP) | MEASURED: tests exist at hylla-mcp/src/tools/ingest.rs:1896 and :1967 (added in 38d2e33d0) |
| 6820291d (rust-version) | bump done (Cargo.toml:11, rust-toolchain.toml:6); only the drift check remains, moved to L20 |
| BIG-11c (Terax naming) | done apart from the allowed remainder: `LEGACY_*` / `FORKED_*` migration names (removed later per DL-403 item 1, card 2d2a5466), the Terax theme, and credits (8abe88f18, 54db95492, a498bc355). I did not read the docs mentions line by line |
| d0926-cli-app-schema-skew | superseded by DL-403 item 3 (CLI bundled in the app, `aboutcli` lane) plus the loud refusal at app/src-tauri/src/hylla.rs:60 |
| d0926-owed-unchanged-re-ingest-refusal | post-MVP by ruling (docs/DEFERRED.md:38, RM27); the same-commit case is done in b99816b2e (`CommitAlreadyIngested`, pipeline.rs:250, :1331) |
| d0926-owed-remove-public-test-doubles-route | the ruling was withdrawn in 24fe9555b (MD_4_RULING_WITHDRAWN.md) |
| 26783e72 (cold-start alert) | accepted deferral under your condition: no official Tauri route exists (tao#1248) |
| ea288a17 (pin reaches working rows) | likely fixed: `reject_working_band_pin` at hylla-mcp/src/authority_gate.rs:132-136 and :198-209. INFERRED: I did not prove every read route passes through it; L10 checks this |
| 3431bec2 (lagom version_pin) | likely superseded: lagom has `ArgPolicy::Pin` (lagom-core/src/policy.rs:83) and Hylla pins `version_pin` as a fixed arg (hylla-harness/src/gate.rs:674-689). INFERRED |
| BIG-8 X1 and X2 | done (per the card); only X3 remains (L16) |
| MEDIUM-7 | the limits are in settings.db; only the TOMLs and `.mcp.json` remain (SMALL-9 in `mvp-small`, then L14) |
| ebcfb6f7 (phone keyboard button) | owned by the `phonepolish` lane |
| Audit item "the app needs `hylla serve` on PATH" | done in 72cb10bad |

**Board clean-up for the orchestrator:**
- Several cards are marked done when only the ruling was answered, and the build work is still open:
  - 41ebc1d2: the CLI install is still uncommitted in `aboutcli` (`cli_install.rs`).
  - 442bd319: the sessions daemon is in the `sessions` lane.
  - 095851a2: the phone settings.db waits on BIG-1.
  - ae205473 and 597efa7e: the updater is card 352e5fad, still in backlog.
- The audit card 4d8d690a still shows four OPEN questions that DL-403 items 8-11 answered (b9dbd5f2, 30bc03e1, 73d8e10f, 3ab916f0).
- Duplicate pairs: MEDIUM-4.2 / RULING-4, MEDIUM-5 / RULING-9, BIG-6 / RULING-3, BIG-5 / RULING-2.

## MEASURED vs INFERRED

- **MEASURED** (read in the bytes, via rg, git and gh):
  - every file:line cited above;
  - each lane's file set (`git diff`/`status`);
  - which language servers are installed;
  - the fixture repos: none of the DL-381 names exist on GitHub. Only `evanmschultz/hylla-fixture-go` and `hylla-fixture-go-2` exist, and the `hylla-io` org has none.
- **INFERRED:**
  - which lanes can run side by side (from file overlap only; nothing built);
  - that 3431bec2 and ea288a17 are closed;
  - how much of `fusion.json` covers bage fusion;
  - the priority order.

## UNCERTAIN - FOR THE DEVELOPER

Each item says what happened, why it matters, the question, the options, and my recommendation.

**B1. The direct OpenAI-compatible route**
- **What happened:** on 2026-09-26 you said on card 138d65c0 that workflows, summaries and concept mapping may run straight against any OpenAI-compatible API as an option, with the agent using Hylla's MCP tools. It was never recorded as a DL entry. DL-193 still says all summary and concept generation runs as spawned harness agents. Audit question 28fc607f is still open.
- **Why it matters:** BIG-4, and the judge path in BIG-3, can't be built to a clear rule.
- **Question:** may the orchestrator record your words as a ruling, and which shape does the direct route take?
- **Options:** (a) a text-only chat call that then submits through `hylla_submit_summary`; (b) a real agent loop that calls Hylla MCP tools; (c) both, with (b) for workflows.
- **Recommendation:** record it; (a) for summaries and verdicts now, (b) post-MVP. Harness agents stay the default, and GDD stays harness-only (DL-384 item 3).

**B2. The workflow redesign and the engine work**
- **What happened:** you asked to redesign workflows together after mobile. MEDIUM-4.1 (per-step retry), 4.2 (command step, DL-331 item 5) and 4.6 (viewer and editor) all shape the engine.
- **Why it matters:** building 4.1 now may be redone after the redesign.
- **Question:** does the redesign talk gate 4.1, and what shape does the command step take?
- **Options:** (a) build 4.1, 4.3 and 4.4 now; (b) build only the 4.3 deletion and the 4.4 wiring now, and wait on 4.1 until the talk.
- **Recommendation:** (b). The command step is a declared `argv` step with typed exit and output capture, like an agent step minus the model.

**B3. Route scopes**
- **What happened:** `agent_routes` has one global key (MEASURED: migrate.rs:489).
- **Question:** which precedence applies?
- **Options:** per call > per artifact type > per database > global, or another order.
- **Recommendation:** that order, with each resolution logged.

**B4. Applets for MVP**
- **What happened:** DL-340/342/343 and DL-348 item 13 disagree; nothing is built.
- **Question:** which parts are MVP: host, Pencil, templates, learning app, full/lite editions, replica?
- **Recommendation:** the host only, or none, for MVP.

**B5. Projects**
- **Questions:**
  - Are projects the same thing as Terax spaces?
  - Do DL-301's per-project databases survive DL-390?
  - Is RM40's "launch orchestrators" half in MVP?
  - Nested per-project boards are on the MVP bar (DL-403 item 11) but need prototypes first.
- **Recommendation:** projects replace spaces; one settings.db with a project key; RM40 is post-MVP; mock-ups come first.

**B6. Mobile settings sync**
- **What happened:** you asked to talk before anything is built.
- **Question:** when do we talk?
- **Recommendation:** after the phone polish lands, mobile→desktop only for MVP.

**B7. Connection weight**
- **Question:** which minimal field starts the connection weight (DL-360 item 4)?
- **Recommendation:** an edge's observation count.

**B8. Harness intents and the translation half**
- **What happened:** you paused card 8522905b. The same question gates RULING-12 (DL-158 translation), MEDIUM-4.5 (`HarnessKind` is still a compiled enum: Claude, Codex, Omp) and ea95bd29 (Claude Code's side traffic).
- **Questions:** (A) does translation live in lagom or `hylla-harness`? (B) where do translation updates come from before release? (C) when a harness can't honour an intent, warn and run, or refuse?
- **Recommendation:** lagom; shipped as definitions updated with a release; warn loudly on the board and run what the user chose. Claude Code only for MVP.

**B9. Summary quality in CI**
- **Question:** how does the summary-quality check run in CI?
- **Options:** a real-model tier that reports SKIP without a key, or a recorded run per release.
- **Recommendation:** the tier that SKIPs without a key, plus a required recorded run before a release.

**B10. RULING-14**
- **Questions:** how does effort reach Codex and omp? Do the default deny sets split by role? And Q6: language servers run repository code.
- **Recommendation:** refuse effort where a harness has no flag; deny LSP for the enrichment route only; keep DL-250 unchanged for Q6.

**B11. GDD on a copy (BIG-2)**
- **What happened:** G0 and G1 need nothing from you. The rest waits on the plan's questions:
  - Q1, how the copy is made: `git worktree` (DL-322) versus DL-329 item 2 barring worktrees;
  - Q3, what a merge does to the live checkout;
  - Q4, whether the two foundation GDD tests may address the copy branch;
  - OQ2-7.
- **Recommendation:** Q1 option A, reading DL-329 as limited to review lanes; Q3 A; Q4 (a).

**B12. iPad**
- **What happened:** DL-368 says device testing is phone AND iPad. DL-403 item 9 says the MVP platforms are macOS and iPhone.
- **Question:** is the iPad layout (MEDIUM-11.3) MVP?
- **Recommendation:** post-MVP, but keep iPad in device smoke tests.

**B13. Manual node-split tool (MEDIUM-19)**
- **What happened:** DL-41 asked for a declared split policy. DL-319/320 delivered automatic `_N` splits at a declared size.
- **Question:** is a manual split tool still wanted?
- **Recommendation:** close the card as covered; put the split size on MCP instead (MEDIUM-8.3).

**B14. Publishing the fixture repos**
- **What happened:** DL-381 approved six public `hylla-fixture-*` repos plus `-scale`. None exist on GitHub.
- **Why it matters:** publishing under your account is an outward action, and the MVP bar needs these repos.
- **Question:** may the orchestrator create and push them publicly now?
- **Recommendation:** yes.

**B15. Language servers for SMALL-2**
- **What happened:** jdtls, csharp-ls (which needs dotnet) and ruby-lsp aren't installed.
- **Question:** may they be installed on your machine?
- **Options:** yes, so the tests run; or no, and those tests report SKIP.
- **Recommendation:** yes. Otherwise the C#, Java and Ruby edge tests never run.

**B16. Two open audit questions**
- **Break-it mutations:** the safety classifier now blocks the mutations the verify stage makes. May they run in lanes? My recommendation is yes, because the verify stage depends on them.
- **cargo-shear:** DL-401 item 2 says unused dependencies fail, but the gate can't run until cargo-shear is approved (MEASURED: xtask/src/ci_job.rs:474). Approve `cargo-shear@1.14.0` as a dev tool? My recommendation is yes.

**B17. Recovered "Confirm:" cards**
- **What happened:** 25 are unanswered (22 waiting on you, 3 in backlog). Per DL-391 none is a ruling until you confirm it.
- **Question:** when do you review them?
- **Recommendation:** one batch session, "critical" ones first (for example the idle-disconnect dropped keystroke).

**B18. Updater dependency**
- **What happened:** Tauri's signed updater is ruled (DL-403 item 9), but as a new dependency it still needs your approval on a written justification (DL-382).
- **Question:** should the orchestrator write the justification now, for your approval?
- **Recommendation:** yes. Signing still waits on the EIN.