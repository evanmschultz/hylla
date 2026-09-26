# Recovery after the API-error kills: owed work, developer questions, lost work (2026-09-22)

> Verbatim synthesis of the 12-agent recovery sweep (every workflow run since 2026-09-19, the
> 09-17 session, every developer message, all lanes and branches), checked against main at
> `5d3b822f`. Status words are state at that SHA: re-derive from git before acting.

# Hylla recovery: owed work, questions for the developer, lost work (main at 5d3b822f)

## 0. What I checked myself, and corrections to the reports

**Confirmed against the actual bytes on main:**
- 321 commits are not pushed. `origin/main..main` = 321.
- Three lanes hold uncommitted work and have no commits of their own: wt-landrace, wt-portharden and wt-prepushfix.
- `globals.css:70` is still `oklch(0.56 …)`. A reviewer's mutation was left on main.
- `claude-default.toml:26` denies only Bash, Read, Edit, Write and NotebookEdit. The Glob and Grep entries were lost.
- `app/TERAX.md` is still tracked.
- Six probe files are still tracked:
  - `crates/hylla-ingest/tests/{probe_gopls,probe_occurrences,zz_probe_epub_pipeline,zz_probe_minted_kinds}.rs`
  - `crates/hylla-foundation/tests/{probe_imports,zz_review_probe}.rs`
- `ChatAnalogyJudge::new` is still called in production at `crates/hylla-mcp/src/tools/concepts.rs:968`.
- h2 is still 0.4.15 in `app/src-tauri/Cargo.lock:3503`.
- graphify has a version skew: the package is 0.9.63, the Claude and Codex skills are 0.9.54.
- `graph-canvas.spec.ts:221-222,333-334` still expects alpha 0.42, but `toCosmos.ts:70` uses 0.3.
- Cosmos is still 3.3.0.
- `cargo_target_guard` is mentioned only in HYLLA.md and MACHINE.md. `.claude/settings.json` does not wire it.
- `image_location_guard` is not wired.
- No osv, cargo-deny, deny.toml or dependabot.yml exists.
- pnpm is still 12.4.1 and `trustPolicy` is not set.
- The palette collision is still there: "Open git graph" at `commands.ts:243` and "Open the graph" at `:260`.
- `KNOWN_RED` still lists 2 tests: U6 and U14g.
- `../hooks` has post-commit and post-checkout but **no post-merge**.
- `concept_group.rs:155` still has `summary: slug`.

**Corrections to the reports:**
- **The paper.** The git-state and design-summary reports say `CONNECTIONS_PARADOX_KICKOFF.md` is missing. That is wrong: it exists at `/Users/evanschultz/Developer/hylla/CONNECTIONS_PARADOX_KICKOFF.md`, one level above the bare root, outside git. It names two candidates:
  1. Swanson's ABC model, 1986: fish oil and Raynaud's, Literature-Based Discovery (`EVAN_THINKING.md:11` says "The paper is confirmed"). Follow-ups are Swanson & Smalheiser 1996 and Preiss & Stevenson 2017.
  2. Calude & Longo 2017, "The Deluge of Spurious Correlations in Big Data", Foundations of Science 22(3):595-612, DOI 10.1007/s10699-016-9489-4. Its line is "Too much information tends to behave like very little information." This is the "more data, more fake connections" paper.
  - Swanson is the connection-finding paper. Calude & Longo is the diminishing-returns paper.
- **Node splitting.** The report calling it "wired at pipeline.rs:1459" is misleading. That code runs only when `split_size` is set, and `with_split_size` (`pipeline.rs:680`) is called only from tests. In production the split never runs. The memory note `node-splitting-is-unbuilt.md` is half-stale: the split code exists, but no production path uses it.
- **graph.json.** It is untracked on disk and was written Sep 21 at 14:23. The reports say 32 merges have landed since then; I did not recount that.

**Legend:**
- [D] = can be dispatched now, with no developer decision.
- [Q-n] = waits on question n in section B.

---

## A. Owed work, by area

### CI and the gate (these block the push, so they come first)
1. **321 commits not pushed.** Hosted CI last ran on 09-19 (03fa8468). Status: STRANDED behind the pre-push fail. Remains: fix items 2-3, run a quiet-tree §2.1 gate, push, watch CI on that exact SHA. [D]
2. **frontend-static is red.** `biome format` fails on `TerminalKeyBar.tsx` and `self-pair.test.ts`. The fix is uncommitted in **wt-prepushfix**, which also carries:
   - the act runner image and `--init` change
   - the arm64 `/proc/cpuinfo` bench provenance fix and its cpuinfo fixture
   - the `ci.yml` lsof step
   - CONTRIBUTING.md changes

   Nobody has reviewed it. Status: STRANDED. Remains: a break-it review, then land it. It conflicts with wt-portharden on `xtask/src/act.rs`, so these two cannot land in parallel. [D]
3. **7-8 Linux-only nextest failures and act `reap_test.py` failures** from the failed pre-push. Status: PARTIAL; they may be covered by prepushfix. Re-measure after it lands. [D]
4. **The e2e tier is red and no gate runs it.** HANDOFF says 26 specs; I confirmed the graph-canvas alpha failure. Other listed failures: the a11y contrast token, console errors, the duplicate graph button, an embedding-route 400, flaky trust and graph specs. Status: PARTIAL. Remains: re-measure, fix each one, put e2e and a11y into a gate that actually runs. [D]
5. **Dependency security plan.** The developer approved it on 09-18 (session 3f725962 L1836), but it was never recorded or built. It covers:
   - osv-scanner on all 3 lockfiles, per push plus daily
   - a pre-push step that fails on any finding (including MAL- entries)
   - `deny.toml` with dated ignores
   - Dependabot for Rust and Actions
   - pnpm `trustPolicy: no-downgrade` and the pnpm 12.4.2 bump
   - CI `permissions: read-all`, `persist-credentials: false`, actions pinned by SHA
   - a check of the bundled SQLite version against sqlite.org/cves
   - notifying the developer through kanban

   Status: NEVER-STARTED. Most can be dispatched [D]. Dependabot is Q22.
6. **Desktop h2 is still 0.4.15.** Bumping it pulls 16 windows crates backward. [Q22]
7. **Six Cargo ranges are exempt from exact pinning** (`xtask/src/exact_pins.rs:64-95`): tokio, futures, uuid, pdfium-render, ignore, rquickjs. This breaks DL-357. [Q22]
8. **Old action and toolchain pins.** Node-20 actions (`pnpm/action-setup@v4`, `setup-node@v4`) and a floating `dtolnay/rust-toolchain@stable`. Status: NEVER-STARTED. [D]
9. **`coverage.yml` has no foundation step and no recorded ruling.** [D]
10. **GitHub branch protection returns 404** even though GH Pro was bought. Dependabot alerts are off. [Q23]
11. **lagom has 17 open Dependabot PRs and 18 remote branches.** Status: NEVER-STARTED. [D] Apply the exact-pin and 72h rules.
12. **The act Linux tier was never re-run** after the pdfium fix, and the claim that `--rm` leaves no container has no proof. [D]
13. **Unmaintained crates list.** `paste` comes in through image's AVIF feature, so try image with default features off. The chacha20 0.10.1 yank also needs checking. [D]
14. **The pdfium runtime binding is untested.** The only tests are `#[ignore]`d (`loader.rs:290`, `builder_doc.rs:306`), and pdfium_latest has moved to 7881. [D]

### Ingest and enrichment
15. **`_N` node split is not wired in production.** `ingest.split.max_chars` never reaches `with_split_size`, and the `split` policy returns `SplitDeferred`, which aborts the ingest (`embedding.rs`). Status: PARTIAL. [D] for I3a. I3b and I3c (MCP and app settings) are [D] too.
16. **A carried-forward summary never gets its vector re-planned** (`carryover.rs`), which breaks "a summary is always embedded". [D]
17. **U14g: nothing sets `review_due=true`.** So GDD edits and refutations never mark dependants stale. `mark_refuted` has no production caller and `dependants_of` has zero callers. Status: PARTIAL. The writer is [D]. Edge marking is Q14.
18. **U6: ingest refuses the checkout.** KNOWN_RED says "Q3 pending" while HANDOFF says Q3 is superseded, so the two docs contradict each other. [Q11]
19. **Containers reach the summarizer with no content** (`enrich.rs:779`, from the content-once change). UNVERIFIED on main. [D] Probe it, then fix it.
20. **The prompt profile is checked at ingest, then thrown away.** It is not persisted per artifact, there is no CLI, Tauri or phone field for it, and the enrich loop never uses the per-node `prompt`. [D] This connects to Q2.
21. **`book.*` kinds are never created, and the `code.*` wildcard has `required=[]`** (`hylla-config/src/prompts.rs:139`). As a result, EPUBs get paper prompts. [Q10]
22. **Summary granularity is stored in settings but nothing reads it.** Wire it or delete it. [D], recommending wiring it.
23. **The enrichment claim policy has no setter** on MCP, Tauri or the phone. [D]
24. **`RejectedOverCap` / `content_rejected_over_cap` are dead** but still referenced in 6 files. [D]
25. **A workspace-member crate fails silently for 120 s in the language server.** The builder recommended refusing loudly. [D]
26. **Go has no implements edges, and `IngestReport` does not say so.** [Q32]
27. **`hylla_imports_find` probably returns nothing** because no `ImportTarget` is created any more. Needs an executed probe. [D]
28. **Root-marker issues.** The C/C++ gate may refuse Hylla's own repo. The refusal points to an escape route that cannot be reached. `with_root_markers` replaces the markers instead of merging them. [D] plus Q33.
29. **DL-341 item 3:** `EmbeddingsRequest` has no `dimensions` field (`openai_compat.rs:113`). [D]
30. **`AlgoModelSetting` lacks `max_batch_bytes` and `max_batch_items`.** Not re-checked. [D]
31. **Dogfood self-ingest is not proven.** A 2h50m run made no progress and the cause is unknown. The dogfood corpus has no concepts. [D] Diagnose it.
32. **bage owned-package fixes (DL-307):**
    - `use x as y` gives an empty `source_specifier`
    - TypeScript `export type *` is a blind spot (tree-sitter-typescript 0.23.2)
    - the docstring for the nested ATA shape is wrong
    - silent partial rename (X13)
    - GDD create/delete/move partial write

    [D] Release them in bage.
33. **Search on the dogfood corpus takes 14-20 s** against the front end's 10 s budget. [D]

### Concepts
34. **The concept verdict still runs on ChatModel** (`concepts.rs:968`, `verdict.rs:150`). This violates DL-193 and DL-300. Status: NEVER-STARTED. Remaining sequence: G9-B spawn seam, then G9-C harness judge, then G9-D delete ChatModel. [Q4]
35. **Refine lowering is built but not wired.** `apply_concept_refine` is called only from tests, and `submit.rs` still uses `apply_cas`. E7b-2B2, then E7c, then E8. [D] for E7b-2B2.
36. **Concept summaries are never stored** (`summary: slug`), so a corpus-wide pass cannot read its own input. [Q7]
37. **`hylla_submit_concepts` mints "human-curated" membership with no prefilter and no verdict** (INV-122). [Q8]
38. **No concept workflow definition, route, lagom profile, or consumers for the extract/refine/cross_judge prompts** (RM32/DL-260 deferred). Status: NEVER-STARTED. [Q4/Q5]
39. **Scheduled corpus-wide phase 3, off by default.** INV-125 and DL-337 item 6 ruled it; it was never built. EVAN_LOOK Q25 says it was "built", which is false. [Q6]
40. **Rejected pairs are dropped, and a re-review overwrites the old verdict** (`mint.rs:193`, last writer wins). No down-weighting exists. [Q3]
41. **No real-LLM end-to-end proof of concept mapping.** The live tests are `#[ignore]` and go through the ChatModel path that is slated for deletion. [Q5]
42. **Test gaps:**
    - `concept_extract_ready` and `_mark_done` have no integration tests
    - the `concept_seed.rs` working-band guard is untested
    - `tempdir().keep()` leaks temp dirs

    [D]

### Search and graph query
43. **DL-358/359, one composable graph query, is ruled but not built.** `hylla_node_full` returns no edges. The GraphSource / set-traversal migration should be re-planned under it. [D] Plan it.
44. **The TypeScript client has no search mode**, so the app cannot request vector search. [D]
45. **Seven fe-api request types lack `deny_unknown_fields`**: IngestRequest, CardAnswerRequest, HarnessWire, PromptUpsertReq, GranularitySetReq, TrustCheckReq, TrustSetReq. [D]
46. **Topological community detection has no owner.** It is the named gate for retiring graphify. [D] Plan it.
47. **Vector search does not use the rank blend** (gap-agent claim). Verify it. [D]
48. **The Cosmos 3.4.1 bump is ruled but not taken.** graphology is still in `package.json:104`. [D] with §2 verification.
49. **Graph issues at scale:**
    - an 11.4 s settle
    - an 8.6 s `graph_stats` call on the critical path
    - zooming to blank has no recovery
    - ArtifactPane overlaps search at 375-900 px
    - `transport.ts:297` leaks internal text
    - kanban.html and graph.html have no way back

    [D]
50. **The activation half-life "scaled snapshot" claim is probably false** (`activation.rs:18`). Probe it; don't fix it. [D]

### GDD
51. **The DL-322 paired-copy model is not built.** The plan is in `docs/evidence/GDD_COPY_MODEL_PLAN_2026-09-20.md`. [Q15]
52. **gdd-stop-losing-edits (794c3562) landed with no review.** A dangling WAL intent can revert correct bytes. [D] Break-it review.
53. **gddroot: create, delete and move still take absolute or caller paths.** [D]
54. **The GDD write gate bar:** declaration or spawn-probe. [Q16]

### Harness, isolation and settings
55. **The Glob and Grep deny entries were lost.** They were measured on claude 2.1.278 and never landed (see C). [D]
56. **`route.model` is recorded only in the audit row.** The model that actually runs comes from the profile argv, so the audit can name the wrong model. This is a defect. [Q2b]
57. **The audit row says `applied_deny_json: None` even though the deny set was applied**, and the comment beside it is false (`workflow.rs:494-497`). [D]
58. **The front-end route upsert erases `deny_set_ref`** (`router.rs:1713, 2254, 2341, 2443`). [D]
59. **A fresh install cannot run enrich.** No seeded enrichment route exists, and the harness profiles have a null MCP seed (`harness.rs:748,764,780`). [D] Ship it as a seeded, editable definition.
60. **Scoped settings are not built.** The developer's intent: settings per DB, per artifact type and per call, from desktop, mobile and MCP. Today routes are global and keyed by `agent_type` only. [Q2]
61. **The "zero bloat" defaults are compiled in.**
    - The adapter hard-codes the settings.json body.
    - There is no declared settings seed.
    - There is no allowlist floor (`--tools`/`--allowed-tools`).
    - `--setting-sources` is not declared.

    The live test's "zero inheritance" claim overstates what it proves (fake HOME). [Q2/Q25/Q29]
62. **The app has no UI for** routes, prompt group create/delete, deny sets, ceilings or claim policy. There is no `hylla routes remove` and no `DELETE /prompt_group`. [D]
63. **The agent-skill body is compiled in, and seeding clobbers a declared CLAUDE.md.** [Q26]
64. **The LSP registry can only be set from the CLI.** No MCP or Tauri surface. [D]
65. **`verify_narrows` has zero production callers.** [D]
66. **The launch settings the developer had to add by hand are still not defaults.** bindefaults only made the error clearer. [Q28]
67. **Small fixes:**
    - `hylla-storage-libsql/src/lib.rs:520` still exposes `libsql::Error`
    - only 1 of 3 Storage wrappers has the exhaustiveness guard
    - `migrate.rs:10` says 28 versions while `SCHEMA_VERSION` is 30

    [D]
68. **Tests owed from app-names, which landed over a FAIL review:**
    - `secrets_get` / `secrets_get_all` error handling
    - the ModelsSection and EditorPane rejection handlers
    - a check that no keychain call names terax-ai

    [D]

### Workflows and kanban
69. **RunWorkflowDialog needs 7 typed fields and has no workflow or artifact picker** (Group E). NEVER-STARTED. [D]
70. **DL-311 gaps:**
    - per-step retry as definition data, with exhaustion routed to a declared target
    - suspend/resume: not verified

    [D] Plan it.
71. **The audit agent has no production caller.** Devserver and Tauri use `load` instead of `load_declared`. `SHIPPED_COMPOSITES` is compiled in. [D]
72. **Workflow engine gaps:**
    - no check for a duplicate `activate`
    - a fixed `StepCache` temp name, so concurrent activations can crash
    - `qa_failed_repeated` and `step_skipped` have no emitters
    - a `hook_kind` with no predicate is silently ignored
    - Pipeline/Loop descent is untested

    [D]
73. **Non-agent command step** (DL-331 item 5). [Q17]
74. **Workflow engine redesign.** The developer is owed a restatement of his intent before research continues. [Q18]
75. **Orchestrate through Hylla kanban over MCP** (map units K-a and K-c). The escalate state (X3) is missing. [D] for K-a/K-c; X3 is Q40.
76. **Check that a work-graph comment's time is set by storage** and that it joins to the audit run. [D]

### Desktop front end
77. **a11y contrast:** `globals.css:70` should be `oklch(0.535 0.021 213.5)` (confirmed). [D] See Q31 for the long-term approach.
78. **terax leftovers:**
    - `app/TERAX.md` is still tracked and `@`-included from `app/CLAUDE.md:3`; the developer said to delete it
    - persisted `terax-*` keys need migrating
    - `notify;Terax` OSC 777 and `TERAX_TERMINAL` in `agent_detect.rs` and `agent.rs`
    - the nix packaging still pulls terax-ai releases
    - the storage key `terax.sidebar.layout`
    - nobody has looked at the Catppuccin default

    [D]. The theme name and `.terax-theme` are Q37.
79. **Two-sidebars units still open:** U0, U3, U4, U6, U8, drag and right-click routes, and Preferences storage. [Q30]
80. **ConceptPane:**
    - its comment "can never be covered" is false; it overlaps at 768-919 px
    - the CONCEPTS heading prints twice
    - the e2e overlap oracle omits node-detail-panel

    [D]
81. **Terminal ownership:**
    - resize to the owner's screen and blur the other side (the developer said yes on 09-21; `rpc.rs:1570` still refuses)
    - the blur overlay traps the keyboard
    - a refused tap is dropped silently while `onTaken` still fires

    [D] for the build. Q19 confirms and settles scrollback.
82. **Auth picker:** no Playwright screenshot, no live e2e with an unseeded event name, and the mode arrays should be derived from the Record keys. [D]
83. **Tauri `settings_provider_layer` has zero coverage.** `graph_head_command_advances_after_a_real_write` was reported red; re-run it. [D]
84. **A capture helper for real app windows** (Hylla windows only). NEVER-STARTED. [D] Research first.

### Mobile and phone link
85. **The link is flaky.** It needs auto-reconnect, and the reconnect button should appear only when there is truly no signal. Reattaching multiple sessions is untested and was never checked on a real device. A diagnosis workflow that runs the real app over and over is owed. [D] Needs the developer's pairing link (section B).
86. **Security leftovers:**
    - R16: `Shared::resume` and `enroll` (`server.rs:482-515`) check paused but not stopped
    - R15: `is_unspecified` misses `::ffff:0.0.0.0`
    - R17: no `last_fault`

    [D] Dispatch these first in this area.
87. **The remote-settings UI was never built.** The plan exists only untracked at `main/.claude/local/remote-settings/PLAN-rev6.md`. [Q21]
88. **Dead code:**
    - `TypingLockBar.tsx` is an orphan `export {};`
    - `CLOSE_OPERATOR_BUSY` at `terminal.rs:296` gives a dead terminal
    - the refusal screen is plain text
    - `PhoneDesktop.tsx:202` shows the fingerprint

    [D]
89. **Phone UI:**
    - the `PhoneHeader` aria-label fails WCAG 2.5.3
    - tab rename, pin and reorder were lost
    - there is no header or hamburger menu
    - the key bar is not on every tab
    - scrolling moves the terminal
    - the pinch magnifier is not clipped
    - the phone Settings write path is unguarded

    Rule Zero: nobody has run the phone with Claude Code and read the screenshots. [D] Blocked by the pairing link.
90. **Tap-to-complete, desktop naming, and remote access without Tailscale (X14).** [D]
91. **Face ID U10 needs a physical device. The packet-capture proof (R12) is blocked on `/dev/bpf`.** Developer action.
92. **Self-pair:**
    - `self-pair.sh:77,86` wait with no bound
    - the README heading says "Proven run" but the script was never run as a file
    - `hylla-selfpair-*` devices are never reaped

    [D]
93. **Per-lane simulator sets and a per-lane data dir** are not built. [D]

### Process, tooling and graphify
94. **main's graph is stale.** A merge fires no hook: there is no post-merge hook and `land.py` merges. The manual `graphify update .` rule was missed. [Q1]
95. **The graphify post-commit hook runs a detached rebuild in every lane.** It builds a partial graph (86 nodes) and races the lane's removal. That race left the `wt-e2eports` folder the developer deleted by hand. The fix is uncommitted in **wt-landrace**. [Q1]
96. **No lane has its own graph.** The graphify MCP server is pinned to main's graph, and `/workflows` agents share the orchestrator's MCP server, so the HANDOFF:349-353 recipe cannot reach them. MCP `project_path` per call does work. [Q1]
97. **`land.py` and `worktrees.py remove` each do half the job.** `land.py` skips target-dir reaping; `remove` skips the graphify-out clear. [Q1]
98. **graphify skill skew (0.9.54 vs 0.9.63).** Fix: `graphify install --platform claude` and `--platform codex`, then a full restart. Developer action or OK.
99. **The graphify-first audit is keyed to `cas_` agentTypes** (`agent_audit.py:427-435`), so every workflow agent audits as N/A, and it never checks which graph was queried. [D]
100. **cargo target-dir guard:** STRANDED in **wt-portharden**. It failed four review rounds, and the lane's `settings.json` would undo main's Stop→UserPromptSubmit change. HYLLA.md:499 and MACHINE.md falsely say it is enforced. Main also holds untracked `target-mobile/` and `target-tauri/` dirs. [Q9]
101. **`image_location_guard.py` is not wired.** [D] After Q9, because both edit settings.json.
102. **Cascade leftovers:**
    - `subagent_gate.py` points at deleted cascade files
    - `cascade_records_guard.py` is still wired
    - 22 "cascade" deny messages remain
    - lane locks say "cascade pid="
    - `reap.py` duplicates the prefix constant

    [D]
103. **Six tracked probe `.rs` files** (listed in section 0). [D] Delete them.
104. **Lanes set neither `CARGO_PROFILE_TEST_DEBUG=0` nor `CARGO_BUILD_JOBS`.** [D]
105. **Reap the bage lane-docker worktree (merged). Clean up the r5 mutation copies in scratch.** [D]
106. **TypeScript arm of `commit_fmt_guard`; `tests/**` is outside `formatter.includes`; no test locks the formatter's working directory.** [D]
107. **Landed with no review, or over a FAIL. Each owes one break-it pass on main:**
    - gdd-stop-losing-edits
    - phone-link r6
    - app-names r5
    - ios27 r4
    - phonetheme r4 (one of the two throwing seats is unclosed)
    - staticdelete r3 (the DL-356 absence report has an empty population)
    - the ffe64447 units: failuremode, hookkind, phoneui, gddroot, implements
    - MD-4
    - tsconfigloud (dropped after its reviewer died on a 529)

    [D]

### Docs and roadmap
108. **Edge-weighting roadmap entry and DL.** Per the developer:
    - an edge that ever existed survives, with a floor above 0
    - its weight falls with use and re-evaluation
    - accredited humans outweigh LLMs, in proportion
    - repeated paths reinforce the edge, like neurons
    - use the "10% of the brain" example

    Today only RM12 (one line), RM28 and RM29 exist. NEVER-STARTED. [Q3]
109. **Put the paper citations in a tracked doc**: Swanson 1986, Swanson & Smalheiser 1996, Preiss & Stevenson 2017, Calude & Longo 2017. [Q44]
110. **Persist the recovery lists that exist only in workflow journals** (see C). [D] Do this first.
111. **HANDOFF stale claims:**
    - pdfium in the Tauri lock (now 0.9.4)
    - "TS format gated nowhere" (it is gated now)
    - the B2 lane (gone)
    - the sweep arms (2608e111 added them)
    - the Q3 contradiction with KNOWN_RED

    MACHINE.md contradicts itself and wrongly says the guard is enforced. [D] With QA.
112. **`MVP_EXECUTION_PLAN` §0-A (July) is stale.** E7b is marked IN_PROGRESS; MCPID has no `get_info` override. [D] Re-derive each row.
113. **Never recorded as DLs:**
    - the dependency-security plan and its network exception (approved)
    - "no CLI as the UI"
    - the libsql→SQLite decision

    [Q22/Q42]
114. **Small doc fixes:**
    - `dto.rs:195` cites a U7 ruling that does not exist
    - `HYLLA.md:691` still says devserver has the only `SettingsError` match
    - `error.rs:174` still names `SettingsDb::lsp_set`
    - the `desktop-settings.toml:41` bind example is still there
    - CONTRIBUTING lacks the line DL-348 item 3 requires
    - `app/TERAX.md` describes a deleted auto-updater

    [D]
115. **Scoreboard gaps from what-is-left-for-mvp and the MVP gap map (13 questions)** are not persisted in any tracked doc. [D] Persist them.

---

## B. Questions for the developer, ordered by how much work each one blocks

### Tier 1: each blocks many units

**Q1. graphify per lane, and what happens to land.py**
- Origin: your message today, the wt-landrace race, and main's stale graph.
- Options:
  - (a) Fold land.py into a `worktrees.py land` verb. It keeps the safety checks, then: commit in the lane → merge → **run `graphify update .` on main and wait for it** → reap.
    - Build each lane's graph when the lane is created.
    - Agents call graphify with `project_path=<lane>`.
    - The hook stops rebuilding inside lanes.
  - (b) Delete land.py and land by hand.
  - (c) Keep land.py and land the race fix.
- Recommendation: (a).
  - It removes the race at its source.
  - It keeps the checks that caught real bugs (merge-abort, scratch-file leaks).
- Cost: ~55 s per lane create, ~27 s per refresh.
- Blocks: graphify in every workflow, and every landing.

**Q2. Where harness and summary settings live (scopes)**
- Origin: your note today, "not hard-coded zero bloat".
- Options for "per DB":
  - (a) One data dir per project. Works today, no code.
  - (b) A scoped bindings table in settings.db. Order: call > artifact > artifact type > DB > global. A conflict fails loud.
- Recommendation: (b). It is the only way to reach per-type and per-call settings.
- Sub-question (b2): the model lives on the **route** (recommended), not in the profile argv. Today the route's model is recorded but never used.
- Sub-question (b3): a per-call override may only **narrow** tools and authority. It may pick any declared model or prompt group.
- Sub-question (b4): concepts are "less fluid". Recommendation: store route, model and thresholds per scope; per call, allow only budget and prompt-key choice.
- Blocks: isolation work, the settings UI, concept settings.

**Q3. The edge-weight model**
- Origin: your note today, and the 8-seat weighting debate (EVAN_LOOK appendix, outside git).
- Options:
  - (a) One number per edge, overwritten on each review. This is what happens today.
  - (b) An append-only event log per edge, with two axes: **support** (is it true) and **salience** (does it matter).
    - Accredited humans get more weight than ordinary humans, who get more than LLMs.
    - An LLM re-review moves salience, not truth.
    - Any edge that ever existed has a floor above 0.
  - (c) The debate's result as written: no decay at all; use moves only activation.
- Recommendation: (b). It matches what you said and keeps history.
- Conflict with the debate: it said no time decay, that use moves truth by zero, and "don't build TrustRank" (EG1).
- Sub-question: are repeated paths an **edge activation** axis (recommended, kept separate from truth)?
- Sub-question: who counts as "accredited"?
- Blocks: the roadmap entry, the re-review agent, the live test's assertions.

**Q4. Concept verdicts through a harness agent**
- Origin: DL-193, DL-300, G9-A.
- Question: what scope and authority does one corpus-wide verdict agent get?
- Recommendation:
  - A spawned, audited judge under a declared route and lagom ceiling.
  - Tools: cross-artifact read, `concept_group`, and a "reassess edge" tool that writes a weight **event**.
  - Delete ChatModel.
  - Embeddings stay on plain HTTP.
- Blocks: DL-193 conformance, the real-LLM tier, scheduling.

**Q5. How to prove concept mapping with real LLMs, but not in CI**
- Recommendation:
  - A local command, `cargo xtask live concept`, not in hosted CI.
  - It runs on your subscription and refuses with a named SKIP when undeclared.
  - Corpus: 3 small artifacts, Pythagoras proof, vector-distance code, and one unrelated control.
  - It checks rows, not prose: the edge exists, its weight is **low**, it has a reason, there is no edge to the control, and every call has an audit row.
  - It saves the evidence.
  - CI keeps stubs, which prove only the wiring.
- Question: is running on your subscription OK? Should it gate a release?
- Blocks: the proof you asked for.

**Q6. Who runs the schedule (off by default)**
- Options: (a) a desktop timer; (b) a `hylla concept run --scheduled` command driven by launchd/cron; (c) a new timer primitive in the engine.
- Recommendation: (b), plus (a) as the app's switch, both reading one declared setting.
- Why: the engine stays free of process concepts (DL-311).
- Blocks: the scheduled concept pass (INV-125).

**Q9. The cargo build-dir guard**
- Options:
  - (a) The shell-parsing hook. It failed 4 review rounds and a new bypass was found each round.
  - (b) A per-lane `.cargo/config.toml` floor, with the hook dropped or kept only as a warning.
- Recommendation: (b).
- Also: fix the HYLLA and MACHINE claims that the guard is enforced.
- Blocks: landing wt-portharden, wiring the image guard.

### Tier 2: each blocks one area

**Q7. Concept summaries**
- Options: store them, derive them from members, or show slug + members.
- Recommendation: store them. The corpus pass needs to read them.

**Q8. `submit_concepts` skips the prefilter and verdict**
- Options: treat it as a bug, or write it into SPEC as a carve-out.
- Recommendation: a bug. "Human-curated" should mean a human actually made it.

**Q10. EPUB and books**
- Options: a real loader plus a `book.*` prompt profile, or a typed refusal.
- Recommendation: build the loader, because DL-348 names ebooks. Refuse loudly until then.

**Q11. U6: ingest reads the declared branch's objects, not the worktree**
- Recommendation: confirm it (DL-348 item 5). Then the contradiction between KNOWN_RED and HANDOFF gets fixed.

**Q12. What does a container embed in ENRICHMENT mode?**
- Options: its own content (DL-328) or only its summary (DL-348 item 6).
- HYLLA says only you can rule this.

**Q14. Refutation marking on edges**
- Options: set edge veracity now, use a separate mark, or wait for EG1.
- Recommendation: a separate mark, so the veracity axis stays clean.

**Q15. How the GDD copy is created**
- Options: run the `git` program, or wait for upstream gix work.
- Recommendation: run `git`. GDD repos are trusted by the rules.
- Blocks: DL-322.

**Q16. GDD write gate**
- Options: keep the declaration bar, or spawn-probe like ingest does.
- Recommendation: keep it (both reviewers agreed).

**Q17. Non-agent workflow step**
- Options: a sixth primitive, or a declared harness kind.
- Recommendation: a harness kind. It is just an argv; no new primitive.

**Q18. Workflow engine redesign**
- Needed: 10 minutes for the orchestrator to say your intent back to you before research goes further.

**Q21. Phone-link settings**
- Questions: does turning it on need a relaunch? Where is a chosen address saved? Can an empty command list reach a shell? Keep hand-written `0.0.0.0` binds?
- Recommendation: no relaunch; save in settings.db; an empty list means no shell; keep manual binds, with a warning.

**Q22. Dependencies (one batch)**
- Desktop h2 bump that drags windows crates backward. Recommendation: take it and pin the windows crates.
- The 6 exempt ranges. Recommendation: pin them in one reviewed lockfile change.
- Dependabot alerts on. Recommendation: yes, for Rust and Actions.
- pnpm 12.4.2. Recommendation: yes, it is now older than 72 h.
- libsql→SQLite. Recommendation: ship the beta on libsql and record it.
- Record the osv network exception as a DL. You approved it on 09-18.

**Q25. Deny sets**
- Question: add LSP to the enrichment deny list, and split the deny assets by role instead of by harness?
- Recommendation: yes to both.

**Q26. Agent-skill body**
- Question: should it become an editable settings.db definition?
- Recommendation: yes. It is compiled in today, which breaks "hardcodes nothing".

**Q27. Prompt fence and where the prompt group comes from**
- Fence (D2): adopt the checked fence path (zero production callers today) or ratify what ships. Recommendation: adopt it.
- D7: where the prompt group comes from at ingest.

**Q28. Launch defaults**
- Question: may they ship as seeded, editable declarations rather than compiled constants?
- Recommendation: yes.

**Q29. Allowlist and `--bare`**
- Question: use an allowlist floor (`--tools`) as a declared default, or per-agent API keys through `--bare`?
- Recommendation: the allowlist. No `--bare`, so your subscription auth keeps working.

**Q30. Sidebars**
- What is an "applet"? Are Graph and Board launchers or embedded? The 1024 px fit rule? localStorage or Preferences?

**Q42. The Hylla CLI as a UI**
- You said on 09-18 you don't want it: desktop, iOS and MCP instead. Confirm and record it.
- Note: the CLI is the only MCP host today, so that has to move first.

### Tier 3: small calls, one batch

- **Q13.** Split-size check: the necessary-only check, or a measured chars-per-token ratio.
- **Q19.** Terminal resize on control switch: you said yes on 09-21, so confirm. How should old scrollback that wraps wrongly be handled?
- **Q23.** Branch protection. Recommendation: require checks, not PRs.
- **Q24.** Untrack mobile `gen/apple`. Recommendation: yes.
- **Q31.** Contrast: change the token (recommended) or fix each call site.
- **Q32.** Go implements: declare implementable kinds (recommended) or fix bage's retry classifier.
- **Q33.** Root markers:
  - should TS/JS refuse without `package.json`?
  - C# markers need globs
  - allow an out-of-tree clangd database?
  - default servers: clangd, jdtls, csharp-ls, ruby-lsp?
  - do Bash and makefiles embed as units?
- **Q34.** Wording: rename HUD "hidden" to "folded away"? Group digits in numbers? The palette graph naming? "Profile" vs `prompt_group` on screen?
- **Q36.** Bundle the Nerd Font symbols (~2 MB). Recommendation: yes.
- **Q37.** Does the "Terax" theme name count as a name site under DL-344? What about the `.terax-theme` extension?
- **Q38.** Disk: `.claude/agent-records` (188 MiB), `.codex` (136 MiB), the `/Volumes/HyllaBuild/.pnpm-store` orphan (1.5 GiB), 43 unsure images.
- **Q39.** Memory: remove the auto-memory dir? This was ambiguous on 09-22. There are also 58 cascade records sealed on evidence whose files no longer exist.
- **Q40.** discussion.md: X3 escalate state, X5 file/diff views, X6 meta-orchestrator ladder, X7 orchestrator id. Are S5/S6 graph interactions MVP?
- **Q41.** Rust version of "no `any`": is `serde_json::Value` allowed at declaration boundaries?
- **Q43.** From EVAN_LOOK:
  - Lagom translation half: MVP or roadmap (recommended: roadmap)
  - skill-check CLI (recommended: B)
  - UUID scope (recommended: A)
- **Q44.** May the paper notes move into a tracked doc? They were kept out of git on purpose.
- **Q45.** Other small calls:
  - should the footer dot carry Revoke?
  - an empty embedding declaration: refuse, or report Undeclared?
  - import grounding: quarantine or refuse?
  - FULL ingest = ingest then enrich?
  - trust weight in the search blend
  - audit agent as a declared step
  - workflow editor timing
  - exact pins for the toolchain and Actions
  - concept refine tool in MVP
  - optional MCP version pin
  - does the phone get a graph?
  - send the TS preset fix and the terax fixes upstream?
  - the cargo-ledger GC design
  - update-all's 13 decisions, dotfiles, `brew uninstall rtk`

### Only you can do these
- Paste a pairing link. Every phone fix and screenshot is blocked on it.
- Install the new phone build. The profile expires around 09-24.
- Run `graphify install --platform claude` and `--platform codex`, then restart.
- Try VoiceOver for 5 minutes.
- Test Face ID on a real device.
- Allow `/dev/bpf` for the packet capture.
- Set iPad auto-lock back from "never".
- Decide on an `rm` allow rule for `lanes/*`.
- Turn on GitHub branch protection.
- Confirm the Stop-hook fix, so the temporary memory note can be deleted.

---

## C. Lost, or at risk of being lost

**Lost: work was done and no bytes survive**
1. **Glob and Grep in the Claude deny list.** Measured in wf_8be6f75a work:harnessdefaults, never committed. `git log -S'"Glob"'` is empty. Redo it (item 55).
2. **The portharden redesign.** The agent abf29bd4 died mid-work on a 529. Only the older round's uncommitted files remain in wt-portharden.
3. **The tsconfigloud re-review** (wf_f7618608, 529). It never happened; the unit was dropped.
4. **The phone-link r6 reviews** (wf_325844b2). Both reviewers never returned, so no review exists.
5. **The gate-fix builder's e2e verification** (wf_888e81b2). You interrupted it; it never finished.
6. **The background suite and HANDOFF stale-claim check running at 00:50Z on 09-22.** Killed by the 529 and never resumed.
7. **The killed prototype-board runs and the cascade plan-QA waves.** Moot: cascade is deleted (DL-355).

**At risk: these exist only in workflow journals, scratch or untracked files**
1. The recover-dropped-work reconcile, wf_56c535fb: R2-R19 rulings and X12-X18 do-it items.
2. The paused-work-state-audit ready queue, wf_23380d41: R1-R22, C1-C9, D1-D16.
3. The what-is-left-for-mvp full survey (wf_242726da and wf_0610a15a) and the Wave-1 map of about 40 units. The map is not in any tracked doc.
4. The MVP gap map with 13 questions: `scratchpad/recover/rep-a95a072af920ae1cd.txt`.
5. The 529 audit, the triage and the verify passes: `scratchpad/recover/rep-*.txt`.
6. The remote-settings plan: `main/.claude/local/remote-settings/PLAN-rev6.md`, untracked.
7. The dependency-security plan you approved: only in transcript 3f725962, L1819-L1994.
8. The paper write-ups, outside git:
   - `/Users/evanschultz/Developer/hylla/hylla/EVAN_THINKING.md`
   - `/Users/evanschultz/Developer/hylla/CONNECTIONS_PARADOX_KICKOFF.md`
   - `/Users/evanschultz/Developer/hylla/EVAN_LOOK.md`
   - `/Users/evanschultz/Developer/hylla/weights-debate/`
9. Uncommitted lane work:
   - wt-landrace: `land.py` / `land_test.py`
   - wt-portharden: 11 paths
   - wt-prepushfix: 7 paths plus the fixture

   A lane reap with `--force` would delete it.
10. Loose patch files in `/Users/evanschultz/Developer/hylla/`: `land.patch`, `hook.patch`, `fe.patch`, `fastpath.patch`, `bage.patch`. Whether they were applied was not checked.

The spot-check script lived in session scratch and was not kept. I did not edit any repo file or change any git state.
