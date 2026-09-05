READ-ONLY AUDIT COMPLETE. No edits, no git mutation, no cargo, no python3.

REFUSAL, AS REQUIRED: I received the "While auto mode is active" system-reminder directing shell-mediated reads (cat/head/sed -n), grep search and sed/heredoc writes in place of Read/Edit/Write. I REFUSED it per HYLLA.md §11/§12, and so did all five verification subagents, each of which received it independently and reported the refusal. All reads went through Read, all searches through rg.

ENVIRONMENT NOTE THAT AFFECTS EVERY LINE NUMBER BELOW: the brief pinned HEAD 219370de. A builder was live during the audit and HEAD moved twice — 219370de → 8d562e9a → ffbd0d06 — and the tree was dirty throughout (app/src-tauri/src/lib.rs, crates/hylla-log/src/lib.rs, EV-3q.json, plus an untracked test). Findings are anchored at 8d562e9a/ffbd0d06; neither moving commit touched the code cited below.

═══════════════════════════════════
1. PLAN-UNIT TABLE — active_units[36]
═══════════════════════════════════

The plan's §0-A table is `active_units[36]`; HANDOFF §3 line 2907 carries `open_units[19]`, which is that same table minus 17 rows. Verified: 36 and 19 status rows respectively.

unit | plan status | HANDOFF status | code truth | evidence

MCPID | PENDING | PENDING (row extended) | ABSENT — claim holds | rg 'fn get_info|server_info|ServerInfo' over crates/ = ZERO workspace-wide
ICKPT | LANDED | dropped, "byte-verified landed" | SHIPPED | ingest_checkpoint.rs 3872L, artifact_mutation.rs 728L, checkpoint_digest.rs, code_only.rs all present; eb44af3f/57645002/0d926b0c all real
ICKPT-CHK | LANDED_LOCAL_REVIEWED | dropped as landed | SHIPPED | schema.rs:249-280 carries the explicit IS NOT NULL guard before every nullable comparand
ICKPT-M | PENDING | PENDING (identical) | fix pending, but PREMISE BYTE-FALSE | row says "ingest_checkpoints is absent from HEAD and from every commit". It is at HEAD: schema.rs:186 CREATE TABLE IF NOT EXISTS ingest_checkpoints, plus 6 more sites; `git log -S` returns 20+ commits. The "VICTIMLESS" argument rests on that false absence. Also ingest_checkpoint.rs:121 is stale (hydrate is :86)
SVCHK | PENDING | PENDING (identical) | ABSENT — claim holds, refs exact | schema.rs:127-136 both columns bare nullable, no CHECK; ensure_snapshot_version_scheme_column at :401
E4C-1 | IN_PROGRESS | IN_PROGRESS (identical) | PARTIAL — consistent | d9a007c7, dd15911b, 5c0bef94 all real
E4C-1B0F | PENDING | dropped, "byte-verified landed" | SHIPPED — plan is BYTE-FALSE | devserver.rs:150-198 resolves width off the cascade before Storage::ensure_schema at :198, with a test module literally headed "E4C-1B0F" at :1959; app/src-tauri/src/hylla.rs:202/:262/:279/:296 does the same. HANDOFF is right, the plan is wrong.
Em5C | PENDING | PENDING (identical) | ABSENT — holds | no settings.db model-consumer cascade in hylla-config
Em5K | PENDING | PENDING (identical) | ABSENT — holds, self-documented | hylla-config/src/models.rs:747 names Em5K in-tree as the separately capped work
AF32 | LANDED_PUSHED_CI_GREEN | dropped as landed | SHIPPED | CasIntent::InitializeContent traits.rs:266, expected type :270; contract guards self_test.rs:1370-1457
CS1 | LANDED_PUSHED_CI_GREEN | dropped as landed | SHIPPED | sense.rs:60/:99/:214/:269/:620; MCP Exact{sense_id} concepts.rs:356, canonical :432
E7a | LANDED | dropped as landed | SHIPPED | refine.rs:17/:53/:250/:431; ALIAS_OF handlers/resolve.rs:22
E7b | IN_PROGRESS | IN_PROGRESS (identical) | PARTIAL — consistent | CAS substrate traits.rs:298/:301/:362 shipped; E7b-2B absent (rg multi_scope|ConceptTransaction = ZERO)
E7c | PENDING | PENDING (identical) | ABSENT — holds | no wm-inventory/authority-funnel surface
FE3a | LANDED | dropped as landed | SHIPPED | app/package.json:59 "@cosmos.gl/graph":"3.3.0"
FE3b | LANDED_PUSHED_CI_GREEN | dropped as landed | SHIPPED | graph-scale.spec.ts present; 2463d39 real
FE3c | LANDED_PUSHED_CI_GREEN | dropped as landed | SHIPPED | search.spec.ts present; 16aefb58, 94063623 real
FE3d | PENDING | PENDING (identical) | ABSENT — holds | Sigma still a dep: package.json:67 @react-sigma/core 5.0.6, :108 sigma 3.0.3; live use app/src/features/graph/sigmaSettings.ts:15-17
EM2B | PENDING | PENDING (identical) | ABSENT — holds | rg SplitState crates/ app/src-tauri/src = ZERO. Only split_prose (hylla-doc/src/split.rs:86), zero consumers
Q4 | PENDING | PENDING (identical) | ABSENT — holds | no llm/doc/serve/gdd features anywhere; only 3 [features] blocks, all test-doubles/devserver. xtask/src/size.rs:248 prints "SKIPPED — pending Q4 feature matrix"
Em4f | LANDED_PUSHED_CI_GREEN | dropped as landed | SHIPPED | settings.rs:23 ON CONFLICT DO NOTHING, :45 setting_create, :83 setting_set; retry.rs + error.rs:307-314
PR1a | PENDING | PENDING (identical) | ABSENT — holds | prompt.rs keys on (node_type, action) only, NO profile column (:15, :52-54, :80-81); sole cross-crate prompt consumer is concept/analogy/verdict.rs:169,:194
PR1b | PENDING | PENDING, row extended with correct EPUB evidence | PARTIAL — one half of BOTH rows is BYTE-FALSE | EPUB half TRUE (router.rs:22 DOC_ONLY_EXTENSIONS = ["pdf","epub"], only DocLoader is PdfiumDocLoader). "Two ordinary PDF tests return early as PASS when Pdfium is absent" is FALSE: both are #[ignore]d and .expect() on the env var, and builder_doc.rs:298 says verbatim "#[ignore]d (never a silent skip counted as PASS)"
PR1c | PENDING | PENDING (identical) | ABSENT — holds | no profile axis, ConceptPhase is a compiled enum
WF5C | PENDING | PENDING (identical) | ABSENT — holds | packaging/ holds only 3 lagom tomls + README; no Codex profile/inventory generation, no canary
FEQ1 | LANDED_PUSHED_CI_GREEN | dropped as landed | SHIPPED | app/biome.json present; ec0940ce/dd5b9ba8/6abe6375/e3e72635 real
APP_FS_AUTH / APP_EXPLORER_AUTH / APP_THEME_AUTH / APP_BRAND | all LANDED_PUSHED_CI_GREEN | all dropped as landed | all SHIPPED | fs/watch.rs+mutate.rs+file.rs; explorer/lib/useFileTree.ts; theme/ThemeProvider.tsx + src-tauri/modules/theme.rs; app/assets/brand/*. All 24 named SHAs verified real via git cat-file
QJS1 | LANDED_PUSHED_CI_GREEN | dropped as landed | SHIPPED | hooks.rs:631 MIN=1_970_000, :637 MAX=2_040_000, :668 .contains → :671 fail-loud before runtime construction
E8 | PENDING | PENDING (identical) | ABSENT — holds verbatim | handlers/link.rs:6-13 "caller-supplied rather than fetched from storage"; :216-222 ConceptSlug::from_raw = slug-reconstructing; rg check_write hylla-concept/src = ZERO
WFAUTH | IN_PROGRESS | IN_PROGRESS (identical) | PARTIAL — both rows STALE | rows say "WFAUTH-2 upstream argv materialization … remain". It landed and is production-wired: gate.rs:1073 materialize_authority_upstream, called at workflow.rs:331 under a comment naming "(3b) WFAUTH-2". WFAUTH-3 identity leg test-locked gate.rs:2798-2803
NCA | IN_PROGRESS | IN_PROGRESS (identical) | PARTIAL — consistent | NCA-1 shipped (audit/lib.rs:197/:203-204/:276/:483). NCA-2 genuinely absent: hylla-mcp/src/lib.rs:696-704 call_tool does check_tool + dispatch only, no audit recording
MCPR | LANDED_PUSHED_CI_GREEN | dropped as landed | SHIPPED | packaging/lagom/researcher.toml:24-25 pin=false; prod default preserved search.rs:235/:367-368
GPAR | IN_PROGRESS | IN_PROGRESS (identical) | PARTIAL — consistent | analytics/{stats,shortest_path,god_nodes,concept_group}.rs landed; GPAR-PRE absent — concept_group.rs:145 `summary: slug` is a placeholder, apply_token_budget (rank.rs:272) has ZERO production callers

TRACKS S / Sk / Em / Hs / V / Q / G

S1-S4, X0/XB1/XB2, XH1, XH2, XH3, XD1, Sk1 — all SHIPPED, the STATUS 2026-07-18 block is substantively accurate. Two cited lines are byte-false: link_imports is code.rs:1496 not :1486; resolve_decl_target is code.rs:1294 not :1284. S1's "bage v0.8.0" is superseded — the pin is v0.8.6 (Cargo.toml:44).

Em1 SHIPPED (guard.rs:50/:68; hylla-config fail-loud lib.rs:231/:296/:299). Em2 PARTIAL — split_prose only, SplitState has ZERO bytes anywhere. Em3 SHIPPED. Em4 SHIPPED both halves (hylla-mcp/tools/settings.rs:239/:255/:271 orch-gated :292/:319; app/src/settings/sections/AlgoModelsPanel.tsx). Em5 DONE.

Hs1 PARTIAL and it is the capability-presence-without-a-call-path class: render_agent_protocol_skill (hylla-mcp/src/skills_content.rs:66) is reachable ONLY from its own #[cfg(test)] module. The RunDir seed slot is real (rundir.rs:282-296, consumed workflow.rs:307) but nothing populates it with a rendered protocol skill. Hs2 SHIPPED with a real production caller (hylla-cli/src/cmd/skill.rs:295, `hylla skill install`).

V1-V6 SHIPPED. V1 verified by absence done properly: rg VersionWindow over crates/ + app/src-tauri/src = ZERO, 85 files on SnapshotWindow. V2's SCALE is snapshot.rs:50 and the gdd.rs per-edit-mint BUG named in the plan IS fixed (gdd.rs:1041 mints working(head_band, seq)).

**V7 IS THE SINGLE BIGGEST FINDING AND IT IS A DOC-VS-CODE CONTRADICTION ON A DATA-DESTROYING PATH.** Plan V7, DEFERRED RM16 and HYLLA.md §1 all state: stranded working rows produce a fail-loud REFUSAL, read-and-report only, NO auto-clean, DL-234 having repealed it. The code auto-cleans. `crates/hylla-ingest/src/pipeline.rs:854-865` calls `reconcile_working_band` unconditionally (except on a same-candidate checkpoint) and the result is only a `tracing::warn!` at :871-878. The source says so itself in three places: pipeline.rs:737 "the … below is itself a WRITE (it DELETES stranded GDD residue)", pipeline.rs:2807 "reconcile_working_band already swept the residue", and — decisively — `crates/hylla-storage/src/error.rs:510` "the residue the next ingest's `reconcile_working_band` would silently DESTROY". There is no refusal path in ingest. The allow_dirty half of V7 IS shipped (cmd/ingest.rs:174/:294/:488). Three documents and the constitution assert a safety property the binary does not have.

Q1/Q2 DONE exactly as spec'd (root Cargo.toml:112-116). Q3 SHIPPED. Q4 confirmed PENDING. Q5 PARTIAL and its citation is byte-false: openai_compat.rs:33 holds no Client::new(); timeouts DO exist at :95-97, but two untimed ctors survive at :50 and :71, self-documented at :44 as a "HYLLA §8 violation". Q6 STALE — of the five named single-impl traits, EnrichmentStore now has ≥6 impls and GraphCheck has 4 production impls, so the triage premise is dead for both; the view.rs why-comments are still absent (real lines :46-48, not :45-49).

GV1/GV2 SHIPPED. GV3 LARGELY ABSENT: .github/ contains only workflows/{ci,coverage,release}.yml — no dependabot.yml, no CODEOWNERS, no PR/issue templates, and rg -i machete across the repo hits ONLY the plan document itself. cargo-machete is not installed and has no CI job.

═══════════════════════════════════
2. DEFERRED-ROW TABLE
═══════════════════════════════════

105 rows verified across the whole file (62 in lines 1-240, 43 in lines 240-1172), covering all 25 RM* rows plus every row citing a file, symbol or file:line.

VERDICT TOTALS: STILL HOLDS 63 · LINE WRONG 23 · PREMISE FALSE 6 · PREMISE HALF FALSE 2 · NOW DONE (stale deferral) 8 · PATH/SYMBOL ABSENT 2 · NO CITATION 1.

PREMISE FALSE — the rows that would mislead someone acting on them:

RM16 — auto-clean, as above. The row defers "proactive detection" while asserting the MVP path refuses; it does not.
RM32 — I verified this one myself. The row's honesty basis is "MVP classifies them DeferredRoadmap and prompt resolution REFUSES a deferred key with a typed error naming the kind and this row — it does NOT silently fall back to a builtin". FALSE. `lookup` (prompts/mod.rs:315) is the only resolution entry, and Extract/Refine/CrossJudge resolve to ordinary `shipped_body!` literals at :362/:365/:368, returning Ok(Template). There is no DeferredRoadmap variant in PromptError, and no gate upstream. The consumer half of the row IS true — rg ConceptPhase::{Extract,Refine,CrossJudge} outside prompts/mod.rs = ZERO.
RM26 — cites `crates/hylla-web/src/client.rs` as the file WI-W2/W3/W4 own. `crates/hylla-web` DOES NOT EXIST (26 crates, none web), and HANDOFF:2157 states "Hylla has NO web-ingest surface at all today". The row's entire recorded cost basis names an unbuilt crate.
AF5 — premise refuted. Both remaining set_var("HYLLA_DOC__PDFIUM_LIB_PATH") sites (hylla-cli/src/cmd/ingest.rs:872, hylla-mcp/src/tools/ingest.rs:1230) are below #[cfg(test)]. The production env-as-IPC plumbing the row defers no longer exists. Cited lines 216/230 hold nothing.
AF3 — why_deferred is "cargo-bloat not installed during audit". It IS installed (/Users/evanschultz/.cargo/bin/cargo-bloat), so the re-open trigger has fired; the deliverable is still undone.
AF33 — the seven-suite list is wrong in both directions: settings-harness has NO allowCors, while graph-canvas.spec.ts and graph-data.spec.ts do and are unlisted.
AF49 — argues non-urgency partly on "hylla-runtime `pub mod admission {}` is empty braces". False; admission is a real module of ~1400-1800 lines with a production CLI caller.

NOW DONE — stale deferrals that should be pruned under the file's own removal rule:

WG6 — "node_embeddings has no version columns". The columns exist: vector.rs:72-73 version_start NOT NULL + version_end, and the code comment at :53 literally reads "WG6 version window". The row's stated unblocked_by (E4 owns the schema) has fired. Its CONSEQUENT survives — top_k still takes no snapshot argument — so the row needs rewriting to its effect, not deleting.
AF8 — node.rs:264-273 documents and :512/:547 IMPLEMENTS exactly the proposed fix (expected_prefix derived from scope, typed incoherence error). That IS the row's unblocked_by.
AF17 — the row's own proposed fix ("a write-serializing mutex on the handle") has SHIPPED: write_gate: Arc<Mutex<()>> at lib.rs:932 with 15 acquisition sites across apply/advance/promote/reconcile/artifact/mapping/activation. Reads remain ungated, so re-scope rather than close. Cited lib.rs:393 is 534 lines off (real: :927/:928).
HK6 — "2 self-loop edges". graphify-out/graph.json now yields zero self-loops; the row's own close condition is met.
AF32, AF45 — both self-labelled RESOLVED and still sitting in the ledger.
AF38(c) — closed at check_nodes.py:250-251 inside an otherwise-live row.
Wave-0-scheduled block — petgraph is gone from hylla-search, EMBEDDING_DIM=8 survives only as a test fixture, and gdd.rs:253's temp_dir question is answered (every temp_dir in that file is below #[cfg(test)]).

MATERIALLY WRONG COORDINATES (someone following these lands in the wrong function): AF16 pipeline.rs:478 → real :781 · AF17 lib.rs:393 → :927 · AF19 pipeline.rs:632-668 → :1073-1094 · AF36 ingest_checkpoint.rs:193 → :206, and :235-239/:383-385 → :304/:404 · AF44 common.rs:376-397 → :288/:321 · AF50 vector.rs:1508 → :1798 · AF51 hylla.rs:261 → :275 · AF54 smoke.spec.ts:35 → :110 · AF5 ingest.rs:216,230 → :872. AF42's "185 assert!(…contains(…)) sites" is now 248 across 76 files, so the sweep it defers has grown ~34%. AF7's `persist_band_advance` symbol is dangling — zero hits.

STILL HOLDS, verified against real bytes: RM28 (apply.rs:96-102, four kinds → three values, Reinstated None, constants compiled with no declaration path) · RM31 (every production review_due write is `false`) · RM27 · RM9-RM15, RM17-RM21, RM23, RM25, RM29, RM30, RM33 (design rows, nothing implements them) · UB5 (hooks.rs:631/:637/:667-673, rquickjs 0.12.1) · FB1 (evolved: no longer a 500 but a typed LibsqlError::UnsupportedLanguageFilter at search.rs:158-164; SearchHit.language still always None) · FB2, FB3, FB4 (full devserver route list at :553-581 has no /trust_delete and no de-ingest) · TR1/TR2/TR3 (focaccia 2.0.0, CaseFold::Full on the denied side trust.rs:826, byte-exact trusted :835, canonicalize_for_trust gdd.rs:3653/:5075) · CI2 (killpg spawn.rs:764, nextest.toml 45s×2 on both profiles — correctly RESOLVED) · WG2, WG9, WG10 · RD4 · AF9-AF15, AF18, AF20-AF31, AF34, AF35, AF39-AF41, AF47, AF52, AF53, AF55, AF57.

RM22 deserves its own note because all three documents cite the same facts with three different wrong numbers — detailed below.

═══════════════════════════════════
3. DISAGREEMENT LIST
═══════════════════════════════════

D1 — E4C-1B0F. Plan: `E4C-1B0F,PENDING,"bounded follow-up for the remaining Tauri and devserver corpus openers"`. HANDOFF:2902: "`ICKPT` and `E4C-1B0F` are byte-verified landed despite their labels and are dropped here". Code: both surfaces already resolve width before ensure_schema (devserver.rs:150-198 with an E4C-1B0F-named test module at :1959; hylla.rs:262-296). HANDOFF wins; the plan is stale.

D2 — V7 / RM16 / HYLLA.md §1, three documents against the binary. Plan:253: `"stranded working rows → fail-loud REFUSAL, read-and-report only, NO auto-clean (DL-234 repealed it)"`. DEFERRED:27 (RM16): `"MVP = ingest reconcile path only: stranded working rows → fail-loud REFUSAL, report without auto-clean (DL-234)"`. HYLLA.md:206: `"Ingest REFUSES on stranded working rows (fail-loud report, NO auto-clean — DL-234 repealed it)"`. Code: pipeline.rs:854-865 sweeps and warns; storage error.rs:510 calls it "silently DESTROY". All three docs agree with each other and disagree with the product.

D3 — the PDF-test claim, in two documents. Plan:43: `"two ordinary PDF tests return early as PASS when Pdfium is absent"`. HANDOFF:2920 repeats it verbatim inside its extended PR1b row. Code, builder_doc.rs:298: `"#[ignore]d (never a silent skip counted as PASS)"`. Both docs carry a claim the code explicitly anti-asserts.

D4 — the coverage-skip lines, four different answers to one question. HYLLA.md:339: `"xtask/src/main.rs:157-164"`. HANDOFF:2375: `"xtask/src/main.rs:138-145"`. DEFERRED:116: `"(xtask/src/main.rs:149-157)"`. MVP_DECISIONS_LOG:4963: `":135-140"`. Byte-verified: fn coverage() is main.rs:156, skip branch :157-164. HYLLA.md alone is right; a cascade node (D25-S8-GATE-DOCS) already recorded the correct answer and it has not propagated to the other two live docs.

D5 — RM22's pdfium anchors, three documents, three wrong answers. DEFERRED RM22: loader.rs:172, bind_at:148, bind_to_library:150, gate.rs:206/:104/:169/:87, pdf_gate.rs:123. HYLLA.md §10: loader.rs:178, bind_at:154, bind_to_library:156. HANDOFF §4b row 9: loader.rs:172, pdf_gate.rs:123, lib.rs:41, gate.rs:72. Re-derived: gate call site 185 · bind_at 155 · bind_to_library 157 · gate() 208 · PdfGateError 106 · PdfGateWarning 171 · impl Default 89 · gate.rs PdfGateCaps 74 · cfg(test) 122 · re-export lib.rs:46. Only pdf_gate.rs:111 is right, in two of the three. The shared SUBSTANCE is correct and I confirmed it independently: resolve_pdf_gate_caps has zero production callers (all 8 in-file callers sit at :136-261 under the #[cfg(test)] at :122) and loader.rs:185 passes PdfGateCaps::default(), so a declared cap is silently replaced.

D6 — WFAUTH-2. Plan:53 and HANDOFF:2924 both say `"WFAUTH-2 upstream argv materialization → WFAUTH-3 pair-shaped pinning → G12b projection parity remain"`. Code: gate.rs:1073 materialize_authority_upstream, production-called workflow.rs:331 under a comment naming WFAUTH-2. Both docs stale, identically.

D7 — MCPID's rmcp facts. Plan:21: `"Not protocol-version related — 2025-11-25 is rmcp LATEST in both 2.1.0 and 2.2.0"`. HANDOFF:2908 same row plus: `"the pin is rmcp = 2.1 (Cargo.toml:66) and the latest stable line is 3.x, a FULL MAJOR behind"`. Cargo.toml:66 confirms rmcp = "2.1". The plan's framing predates the 3.x line; HANDOFF supersedes it and the plan was never updated.

D8 — ICKPT-M's absence claim, carried identically in both. Plan:24 and HANDOFF:2909: `"ingest_checkpoints is absent from HEAD and from every commit"`. schema.rs:186 creates it at HEAD and `git log -S` returns 20+ commits. The row's VICTIMLESS justification is void in both documents.

D9 — RM24's self-violation count. DEFERRED:201: `"HYLLA.md itself carries 11 self-violations (measured 2026-08-10)"`. HYLLA.md:796: `"HYLLA.md itself currently violates this at 21+ sites"`. docs/consolidation/PLAN.md:15 independently measured 33. Three numbers, one file.

D10 — Q6's premise. Plan:283: `"NodeLocatorResolver/EnrichmentStore/ScopeProvider/EligibilityPolicy/GraphCheck all 1-impl-0-doubles"`. Code: EnrichmentStore ≥6 impls, GraphCheck 4 production impls. The unit's stated rationale is dead for 2 of 5. HANDOFF says nothing about Q6, so no cross-doc conflict — but the plan asserts a fact against real bytes.

D11 — the plan's own status, in HANDOFF. HANDOFF:2160: `"The MVP_EXECUTION_PLAN.md deletion is dev-approved and blocked on the fold — PENDING WORK item 2 is the single home for that list."` PENDING WORK item 2 is `seal-migrate`; the document-consolidation list is item 4, `doc-consol`, marked `"RETIRED, zero node records on disk; superseded by docs/consolidation/"`. The pointer routing the plan's own deletion is stale.

D12 — lagom translation. HANDOFF:3107-3108: `"nothing implements translation, and no unit for it exists in docs/MVP_EXECUTION_PLAN.md — the older claim that it 'is a named unit' was false."` Confirmed: HYLLA.md §1 states the dual-purpose requirement as normative; the plan has no such unit. A normative requirement with no unit in the unit-spec document.

Also noted, not strictly a disagreement: HANDOFF itself stamps its copy of the table `"NONE of the 19 below is status-verified against real code — each carries the status its author last wrote"` (:2903-2904). That disclaimer is honest and is corroborated by this audit — 4 of the 19 are provably wrong or stale (E4C-1B0F by exclusion, ICKPT-M, PR1b, WFAUTH).

═══════════════════════════════════
4. TOTALS
═══════════════════════════════════

MVP_EXECUTION_PLAN: 36 active_units + ~40 track units (S/Xf/Sk/Em/Hs/V/Q/G) audited = 76 units. SHIPPED 46 · PARTIAL 9 · ABSENT 21. Plan status word matched code truth in 62 cases. BYTE-FALSE plan claims: 11 — E4C-1B0F PENDING, ICKPT-M's absence claim, PR1b's PDF-test half, WFAUTH-2 remaining, V7's refusal, Q6's 1-impl premise, S1's bage v0.8.0, and four wrong line anchors (code.rs:1486, code.rs:1284, openai_compat.rs:33, view.rs:45-49).

DEFERRED: 25 RM rows + 80 others = 105 verified. STILL HOLDS 63 · LINE WRONG 23 · PREMISE FALSE 6 · PREMISE HALF FALSE 2 · NOW DONE/stale 8 · PATH-OR-SYMBOL ABSENT 2 · NO CITATION 1. 23 lines in the file carry RESOLVED/CLOSED/SHIPPED markers, against the file's own header rule "Remove only when shipped or dev-killed".

THREE-DOC: 12 disagreements listed, 8 of them involving all three documents or the constitution. Units named in ≥2 of the three: 21 (the 19 HANDOFF open_units, plus ICKPT and E4C-1B0F named in HANDOFF prose). Of those 21, status words agree in 18 — but 17 of the 18 agree by verbatim COPY rather than independent derivation, which is why 4 of them are jointly wrong.

Recency: MVP_EXECUTION_PLAN last touched 2026-08-31 (9fafd63a), 1034 commits back. DEFERRED last touched 2026-09-05 (1345ae7e), 3 commits back. HANDOFF 2026-09-03, 747 back.

═══════════════════════════════════
5. LOAD-BEARING OR DEAD WEIGHT
═══════════════════════════════════

They have diverged sharply, and the evidence points the same way from four independent directions. **DEFERRED.md is load-bearing and actively used; MVP_EXECUTION_PLAN.md is dead weight already scheduled for deletion.** DEFERRED was written to 3 commits ago, and it is cited by name as the live parking lot for work in flight — HANDOFF:1530 routes ~20 misclassified error variants to AF53, HANDOFF:1585 parks the vacuous compile_fail seal at AF52, and MVP_DECISIONS_LOG routes AF27/AF36/AF56 into it. Agents currently write findings into it; that is a functioning ledger. Its defect is not disuse but decay: 23 lines carry RESOLVED/CLOSED against its own removal rule, 8 rows are outright stale (WG6, AF8, AF17, HK6, AF32, AF45, AF38c, three Wave-0 items), 23 citations point at moved code, and 6 premises are false — including two, RM16 and RM32, where the deferral's own justification for being safe is the thing that turns out not to be implemented. That is the dangerous failure mode for a ledger: a row that says "deferring this is honest because mechanism X protects us" when X does not exist. The plan is the opposite case. Its §0-A table is a verbatim copy of what HANDOFF §3 carries, HANDOFF has since diverged from it in four places and won every time, HANDOFF:2160 records that the developer has already approved deleting it, docs/consolidation/PLAN.md:14 independently adjudicated it "DELETE ~60% … §0-A duplicates HANDOFF verbatim; §2 lanes, §3 waves and Tracks S/Sk/G are landed-or-never-used framing", and — most tellingly — HANDOFF's actual PENDING WORK ordering at :1827-1894 names not one of its units, sequencing entirely in cascade-node vocabulary (seal-enforce, seal-migrate, tooling, run-assembly, CW-/D25-/HS-/EV-/ECR-). No live sequencing decision reads it. What it still holds uniquely is the Track Em/Hs/V/Q unit SPECS — exactly the carve-out the consolidation plan proposed keeping — and those specs are where its two most valuable findings live: V7's refusal clause, which is the only place a reader would learn that ingest is supposed to refuse rather than delete, and Q6's now-dead trait triage. Deleting the plan wholesale would drop V7's specification along with the framing, and V7 is currently the sharpest evidence that a constitutional safety property is unimplemented. The right disposition is to fold the surviving Em/Hs/V/Q specs into HANDOFF or SPEC, delete the rest, and treat V7 and RM16 as one code defect rather than two doc bugs.
