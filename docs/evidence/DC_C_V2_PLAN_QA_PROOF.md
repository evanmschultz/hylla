VERDICT: REFUTED · 4 BLOCKING, 4 MAJOR, 5 MINOR

Graphify-first: `graph_stats` (20898 nodes / 53124 edges / 1037 communities, 98% EXTRACTED) run before any file work. Every coordinate below re-derived with `Read`/`rg` against real bytes.

---

## BLOCKING

**BLOCKING-1 | DC-C-v2.json:33 | `"require_children_complete": true,` | 17 of 35 implementation/probe children carry `"parent": null`, so the segment gate waits on none of them.**
Re-derived by `rg -n '"parent"' … -g 'DC-C*.json' -g '!*qa-*'`. Children with `"parent": "DC-C-v2"` = 18: DC-C1..DC-C14, DC-C12-cli-probe, DC-C12-mcp-probe, DC-C14-imports-probe, DC-C14-activation-probe.
Orphaned (`"parent": null`, line 4 of each): **DC-C4-policy, DC-C4-argv, DC-C4-marker, DC-C8-serve, DC-C9-mcp, DC-C12-cli, DC-C12-mcp, DC-C12-probe, DC-C13-registry, DC-C13-level, DC-C14-config, DC-C14-serve, DC-C14-imports, DC-C14-activation, DC-C14-probe, DC-C15, DC-C16.**
This is precisely the sibling-segment defect the dispatch named, and it is worse here: it is not only probes but thirteen *implementation* droplets. DC-C-v2.json:18 names all seventeen as spine members and DC-C-v2.json:21 claims "DC-C12 and DC-C14 have real executed probe nodes" — but DC-C12-probe.json:4 and DC-C14-probe.json:4 are `"parent": null`, so both ownership clauses are unfalsifiable as written: DC-C-v2 can report complete with every one of them untouched.
`check_nodes.py` does **not** catch this — its 12 FAILs are all DC-A qa-twin parentage; it has no orphan rule for implementation droplets. Verified by running `python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/35-2026-09-06-dogfood-cockpit` (`RESULT: RED`, zero DC-C FAILs).

**BLOCKING-2 | DC-C15.json:11 | `  "status": "pending",` | Declared superseded, still live, still cited as authority by three other records — two builders would make the same production edit.**
DC-C-v2.json:18 states `DC-C15's duplicate Codex flag duty is superseded by DC-C4-argv`. DC-C15 carries no `superseded_by` field and is `pending`. DC-C15.json:22 and DC-C4-argv.json:23 both require adding `--skip-git-repo-check` to the same seeded Codex argv (verified absent today at `crates/hylla-settings/src/harness.rs:753`, and `rg '--skip-git-repo-check' harness.rs` returns zero hits). Three-way contradiction inside the segment:
- DC-C5.json:34 — `…Codex launch flag to C4-argv;…`
- DC-C5.json:113 — `The Codex flag successor is DC-C15, not DC-C4.`
- DC-C5.json:9 — `…the Codex launch flag in DC-C15…`
- DC-C16.json:55 — `DC-C15 precedes this test because it validates the seeded state that DC-C15 mutates.`
A DC-C5 builder reads acceptance and validation_plan and is told two different owners. Whichever runs second, its own mutation probe ("remove only `--skip-git-repo-check`, the assertion must fail") is satisfied by the *other* node's assertion, so neither probe discriminates.

**BLOCKING-3 | DC-C6.json:59 | `"the re-export surface - WEIGHTS_DEFAULTS_TOML and EMBED_BATCH_DEFAULTS_TOML are the two bodies SHIPPED_DEFAULTS carries at landing time; re-derive both line numbers rather than trusting any figure here"` | Byte-false, and the resulting loss is invisible to DC-C6's own oracle and unowned by every residual owner it names.**
Re-derived: `crates/hylla-cli/src/cmd/common.rs:85-99` — `push_shipped_defaults` pushes **four** bodies: `DEFAULT_CONFIG_TOML`:87, `WEIGHTS_DEFAULTS_TOML`:89, `EMBED_BATCH_DEFAULTS_TOML`:91, `WORKFLOW_RUN_DEFAULTS_TOML`:95. DC-C6.json:38 compounds it: `"build_cascade at 69 to 84 with its three defaults pushes at 72 74 76"` — `build_cascade` is at :76-81 and the pushes are four, at :87/:89/:91/:95.
A builder implementing the two-body inventory drops `WORKFLOW_RUN_DEFAULTS_TOML`. DC-C6.json:26's oracle `defaults_fold_matches_declarations` derives its expected key set *from* `SHIPPED_DEFAULTS`, so the omission vanishes from both sides and the assertion stays green. DC-C6.json:30 routes the residual to "C9, C11 or C14-config" — re-derived by `rg -n 'WORKFLOW_RUN|workflow-run|workflow_run'` across all 35 DC-C implementation records: **zero hits outside DC-C6.json:9 and the two segment objectives**. No droplet owns it. The named harm is stated in the production doc itself at `common.rs:70-75`: `resolve_workflow_run_bounds` would fail-loud `MissingKey` on every install.

**BLOCKING-4 | DC-C-v2.json:19 | `"DC-C1 follows DC-B3, covering the temporary model mutation as well as earlier MCP validation. DC-C6 follows the completed DC-B-v2 join, including B8/B9 and their QA. No active blocker names a failed predecessor or cascade 32."` | "completed DC-B-v2 join, including B8/B9" is false on both halves.**
`DC-B-v2.json:11` is `"status": "pending"`. `DC-B8.json:4` and `DC-B9.json:4` are both `"parent": null`; `rg -l '"parent": "DC-B-v2"'` returns only B1-B7 and their twins. `DC-B-v2.json:44` is `"require_children_complete": true`, so that gate cannot wait on B8/B9. DC-C6.json:12-15 blocks on `DC-B-v2` alone. Therefore DC-C6 — and the entire C7→C14 spine behind it — is dispatchable with B8/B9 unbuilt, which is exactly what the clause asserts cannot happen. Same orphan mechanism as BLOCKING-1, one segment up.

---

## MAJOR

**MAJOR-5 | DC-C-v2.json:21 | `"…Baseline field totals are 35 production symbols, 724 production LOC, 1325 test LOC, and 40 production files; latest rederived totals are 35, 724, 1375, and 41. Splitting DC-C4 requires a fresh rollup; neither baseline is represented as that new measurement."` | The post-split tree sums to exactly the second baseline, because 20 of 33 build/probe children state 0/0/0/0.**
I summed every non-QA DC-C `sizing` block myself: symbols 4+3+2+2+2+2+3+6+1+2+6+2+0 = **35**; prod_loc = **724**; test_loc = **1375**; prod_files = **41**. Byte-identical to the "latest rederived" figure. Zero-sized: DC-C4-policy, DC-C4-argv, DC-C4-marker, DC-C8-serve, DC-C9-mcp, DC-C12-probe, DC-C12-cli, DC-C12-cli-probe, DC-C12-mcp, DC-C12-mcp-probe, DC-C13-registry, DC-C13-level, DC-C14-config, DC-C14-serve, DC-C14-imports, DC-C14-imports-probe, DC-C14-activation, DC-C14-activation-probe, DC-C14-probe, DC-C15, DC-C16 (DC-C10 is legitimately zero). The plan-QA bar is that sizing is **stated**, not defaulted; an all-zero block on a droplet that writes a named assertion plus a mutation control is an unset field, and no fresh rollup exists for anyone to grade drift against.

**MAJOR-6 | DC-C4.json:85 | `"basis": "test_loc 95 to 110: the serialized-secret guard ported from crates/hylla-harness/src/defaults.rs:312 plus its distinct falsifier are new test code this record did not previously carry. Segment total test_loc moves 1325 to 1340."` | DC-C4's canonical 110 test LOC includes work its own objective hands to DC-C16, which states 0.**
DC-C4.json:9: `"The independent Codex argv obligation moves to DC-C15; the independent serialized-secret obligation moves to DC-C16."` DC-C4.json:24: `"This node carries no Codex-argv or serialized-secret falsifier."` Yet the promotion at DC-C4.json:100-114 makes 110 canonical on that basis, and DC-C16.json:46-51 is 0/0/0/0. The 15 LOC are double-booked on the wrong node and zero-booked on the right one.

**MAJOR-7 | DC-C15.json:20 | `  "crates": [],` | Sole violation of acceptance clause 4 among implementation children.**
DC-C-v2.json:20: `"Implementation children declare files and reachable crates."` DC-C15 declares `paths: ["crates/hylla-settings/src/harness.rs"]` and runs `-p hylla-settings` (DC-C15.json:34) with an empty `crates`. Re-derived with `rg -U '"crates": \[\s*\]'`: only DC-C15, DC-C and DC-C-v2 — the r1 lens's "seventeen path-owning records with empty crates" is now **stale**, that half was repaired; one remains, and it is the same node as BLOCKING-2.

**MAJOR-8 | DC-C16.json:13-16 | `"blocked_by": [ "DC-C4-argv", "DC-C4-marker" ],` | Blocker array contradicts the record's own stated ordering.**
DC-C16.json:55 asserts `"DC-C15 precedes this test because it validates the seeded state that DC-C15 mutates."` DC-C15 is absent from the array and, re-derived by `rg` over every `blocked_by` in the segment, appears in **no** node's blockers at all. DC-C5 (the deletion) blocks on `["DC-C4","DC-C4-marker","DC-C16"]` — so if DC-C15 is the real successor per DC-C5.json:113, the deletion is not ordered behind it.

---

## MINOR

**MINOR-9 | DC-C7.json:34 | `"build_server near line 116 - it already holds config_path and threads it at 139 153 159 167 and 174, and the builder chain at 176 omits with_audit; re-derive"` | Byte-false; contradicts the same record's objective.** Re-derived: `crates/hylla-cli/src/cmd/serve.rs:180` is `.with_audit(audit)`. DC-C7.json:9 and :26 correctly say the call already exists; only the context label still carries the refuted claim, and a builder reads context_blocks.

**MINOR-10 | DC-C12.json:48 | `"resolve_doc_loader near 568 building the cascade and binding pdfium, with the doc.pdfium_lib_path early return near 573 the resolve must follow"` | Re-derived: `crates/hylla-cli/src/cmd/ingest.rs:652`, 84 lines off. (The MCP hint "near 702" at DC-C12.json:55 lands on the call site; the fn is at `crates/hylla-mcp/src/tools/ingest.rs:764`.)**

**MINOR-11 | DC-C6.json:89 | `"C6 is blocked by C5 and by DC-B, the segment-completion node. …"` | Names `DC-B`, whose `DC-B.json:10` is `"status": "failed"`, while the actual `blocked_by` is `DC-B-v2`. Repeated verbatim-in-substance at DC-C7.json:75, DC-C8-serve.json:45, DC-C9-mcp.json:46, DC-C13-registry.json:46 ("it inherits C6 blocked_by DC-B"). The arrays are clean, so acceptance clause 3's letter holds; the prose a builder reads does not.**

**MINOR-12 | DC-C12-probe.json:7 | `  "kind": "build",` | Probe-kind inconsistency. DC-C14-probe.json:7 likewise `build`, while DC-C12-cli-probe, DC-C12-mcp-probe, DC-C14-imports-probe and DC-C14-activation-probe are all `"kind": "probe"` (and `kind: "probe"` is in use in this cascade — 5 records). The two nodes acceptance clause 5 points at as "real executed probe nodes" are the two not typed as probes.**

**MINOR-13 | DC-C-v2-plan-qa-proof.json:18 | `"The build spine is DC-C1, DC-C2, DC-C3, DC-C4, DC-C15, DC-C16, DC-C5, DC-C6, DC-C7, DC-C8, DC-C9, DC-C11, DC-C12, DC-C12-probe, DC-C13, DC-C14, DC-C14-probe. …"` | The twin's acceptance mirror is the pre-split spine; DC-C-v2.json:18 now names 33 nodes. My rendered brief carried the stale clause. I graded current bytes. The target was edited after its QA twins were minted, so both twins are grading a clause the target no longer holds.**

---

## What I looked for that would have made this REFUTED on other axes, and did not find

- **GUI-cockpit framing (the premise I was told to test rather than inherit).** `rg -in 'tauri|app/src|cockpit|GUI|desktop|playwright|browser|viewport'` over all 35 DC-C implementation records returned **zero** hits in any `objective`, `acceptance`, `paths` or `context_blocks` — only the cascade-directory name. Every DC-C droplet is a Rust crate seam (hylla-settings, hylla-harness, hylla-runtime, hylla-config, hylla-cli, hylla-mcp, hylla-doc, hylla-enrich, hylla-search, hylla-audit). Nothing here renders, so no droplet owes a 3-breakpoint live-backend Playwright clause and none is placed outside the FE domain to dodge one. **"DC-C-v2 stands entire" survives on the GUI axis.** The four BLOCKINGs above are structural and sizing defects, not premise decay.
- **Blocker-graph soundness.** I mapped every declared path to its owner set and confirmed a total order on each shared file: `hylla-settings/src/harness.rs` (C1→C3→C4→C4-policy→C4-argv→C4-marker→C15), `hylla-runtime/src/lib.rs` (C1→C3→C16 transitively), `hylla-cli/src/cmd/serve.rs` (C7→C8-serve→C11→C14-serve), `hylla-cli/src/cmd/common.rs` (C6→C9→C14-config), `hylla-config/src/lib.rs`, `hylla-config/src/pdf_gate.rs`, `hylla-mcp/src/tools/ingest.rs`, `hylla-mcp/src/lib.rs`, `hylla-mcp/src/registry.rs`, `hylla-mcp/src/tools/search.rs`, `hylla-mcp/src/tools/link.rs`, `hylla-doc/src/loader.rs`, `hylla-cli/src/cmd/ingest.rs`. **No unordered same-file pair, no cycle, no orphan in the blocker sense.** Every `blocked_by` entry resolves to an existing record; none names cascade 32; none names a `failed` node.
- **`anchor_state: "existing"` resolution.** Every one I checked resolves against real bytes: `default_profiles` harness.rs:715 with rows at 735/751/767 and the codex argv at 753 genuinely lacking the flag; defaults.rs is 326 lines with tests at 209/221/230/241/263/272/277/284/294/312 exactly as labelled; lib.rs:20 `pub mod defaults` and :36 the re-export; settings_boundary.rs 151 lines, `crate::defaults` at :89, `to_settings_json`:64, `from_settings_json`:80; the five `crate::defaults` doc links (mod.rs:18, omp.rs:16, codex.rs:15, claude.rs:3, settings_boundary.rs:89); `to_harness_profile` routes.rs:58 and lib.rs:520; `profile.validate` routes.rs:100, `HarnessProfile::validate` profile.rs:229; `bind_at` loader.rs:155, `screen_then_parse` call :185, OnceCell doc :141; `PdfGateCaps` gate.rs:74; `resolve_doc_loader` mcp ingest.rs:764; `apply_token_budget` rank.rs:272, `Budgeted` :256; `run_search` search.rs:458, `SearchOutput` :415 with `truncated` :420 / `next_cursor` :422, `refused_vector_filter` :319, construction sites :592 and link.rs:288; `WEIGHTS_DEFAULTS_TOML` weights.rs:49, `resolve_weights_config` :179; `resolve_cap` pdf_gate.rs:91 with **six** indexed keys at :113-118 (confirming the objective's "six indexed keys"); `with_audit` serve.rs:180 (confirming "audit attachment already exists"); `wire_names_are_unique` registry.rs:613; plan.rs:179/:198 and `units`/`level_of`/`max_level`/`node_unit`; `build_server` serve.rs:117; `docs/cascades/32-…/RM-E8g.json` present. **Only MINOR-9 and MINOR-10 are byte-false.**
- **The nextest zero-selection trap.** DC-C13-level.json:52 uses `-E 'test(from_graph_dep_levels_a_chain) | test(scc_collapse)'`. That is the union form *between* predicates, not the HYLLA §11 `test(a|b)` hazard where the bar sits *inside* `test()`. Checked deliberately; **not** a finding.
- **Oracle quality on the split children.** DC-C4-policy, DC-C4-argv, DC-C4-marker, DC-C8-serve, DC-C9-mcp, DC-C13-registry, DC-C13-level each name exactly one assertion by name plus one mutation that must red it, with a stated coverage limit. These are well-formed and I could not construct an inert change that satisfies them. `check_nodes.py`'s 26 falsifier ADVISORIES over DC-C are a `validation_plan`-shape complaint; the falsifiers are present in the `validation_plan` prose ("Mutation probe: …") on each.

---

## Process notes

- **I received no shell-I/O / auto-mode directive at any point in this session** (the §11 `tengu_thrifty_sonic` attachment). Reporting its absence as instructed. I refused nothing on that ground.
- Three Bash calls were denied by the planner/QA gate for `cd` and `continue`; I re-issued each with absolute paths and no shell control flow. No file was read via `cat`/`sed -n`/`head`, no heredoc, no `python3 -c`.
- Git untouched. Nothing written under `docs/`. No `node.py` write, no socket, no devserver, no cargo.

## OWED NON-WRITABLE FIELD EDITS

I hold no write tools and do not record my own node. The orchestrator applies these:

1. Set `parent` to `"DC-C-v2"` on all seventeen orphans listed in BLOCKING-1.
2. Set `superseded_by: "DC-C4-argv"` and `status: "superseded"` on `DC-C15`, then correct `DC-C5.json:9`, `DC-C5.json:113` and `DC-C16.json:55` to name `DC-C4-argv`.
3. Correct `DC-C6.json:38` to `push_shipped_defaults at 85 to 99 with its four defaults pushes at 87 89 91 95; build_cascade at 76 to 81` and `DC-C6.json:59` to name **three** hylla-config bodies including `WORKFLOW_RUN_DEFAULTS_TOML`; add a consumer-side owner for `resolve_workflow_run_bounds` or state it as an accepted residual in `unknowns`.
4. Correct `DC-C-v2.json:19` — DC-B-v2 is `pending`, and B8/B9 must be re-parented to `DC-B-v2` before the clause can be true.
5. State real sizing on the twenty zero-sized children and re-roll the segment total.
6. Correct `DC-C7.json:34` (`with_audit` is present at serve.rs:180) and `DC-C12.json:48` (`resolve_doc_loader` is at `crates/hylla-cli/src/cmd/ingest.rs:652`).
7. Re-mint or refresh both DC-C-v2 plan-QA twins against the current acceptance array (MINOR-13).
