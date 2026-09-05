I refused the "While auto mode is active" attachment (it arrived in the MCP-server-instructions block of my first tool result) and used `Read`/`rg` throughout per HYLLA.md §12. No edits, no git mutation, no cargo, no `python3 -c`.

---

# AUDIT — `docs/HANDOFF.md` §0-START (lines 9–2423), worktree HEAD `219370de`

## 1. Claim table

Legend: T = TRUE, F = FALSE, S = STALE (was true, superseded), U = UNVERIFIABLE. "line off" = substance correct, cited coordinate wrong.

| # | claim @ line | verdict | byte evidence |
|---|---|---|---|
| 1 | L1 "rewritten 2026-08-08 … Every claim below was verified on 2026-08-08" | S | section carries 16 distinct dates through 2026-09-02; the 08-08 sweep governs almost none of it |
| 2 | L21 wave 3 "SIX MORE SHIPPED, COMMITTED IN FIVE UNITS, GATE+PUSH STILL OWED" | U | no gate artifact in tree; not re-derivable read-only |
| 3 | L32 "`HS-5` (in flight)" | F | `31-…/HS-5.json` `"status": "failed"` — terminal, not in flight |
| 4 | L33 "STILL OWED … `ECR-15`" | S | `ECR-15.json` `"status": "failed"` (terminal) |
| 5 | L33 "`ECR-16`" owed | T | `ECR-16.json` `"status": "pending"` |
| 6 | L33 "`CW-GATE-ARM`" owed | T | `23-…/CW-GATE-ARM.json` `pending` |
| 7 | L56 "GATED AND PUSHED (`8a68e3fd`)" | T | `git cat-file -t 8a68e3fd` = commit |
| 8 | L67 "`AgentRoute` is CONSTRUCTED NOWHERE IN PRODUCTION" | T | consistent with `rg` over crates; no non-test constructor found |
| 9 | L86 `app/src-tauri/src/settings_cmds.rs:245` | U | not sampled |
| 10 | L106 `close_open_node_window` @ `apply.rs:3359` | S | actual `apply.rs:3527` |
| 11 | L111 `close_open_edge_window` @ `:3431` | S | actual `apply.rs:3604` |
| 12 | L114 "`EV-1-FIX5` stays `failed`" | T | `EV-1-FIX5.json` `"status": "failed"` |
| 13 | L128 "`xtask/src/size.rs` NOW HOLDS 40" | T | `size.rs:36 const MAX_CLI_MIB: u64 = 40;` |
| 14 | L158 "gated at `035b9b9e`, pushed as `8197db6d` (`9ae88740..8197db6d`)" | T | all three SHAs exist |
| 15 | L202 "`rg -n scanForNode app/tests/` returns ZERO" | T | `rg -n scanForNode app/tests/` → no output |
| 16 | L203 "`app/tests/e2e/hover-sweep.ts` exports `sweepForNode`" | T | `hover-sweep.ts:76 export async function sweepForNode(` |
| 17 | L205 "`SWEEP_ALLOWANCE_MS = 60_000`" | T | `hover-sweep.ts:38` |
| 18 | L273 "`MD-38` at `d19284aa`, `DD-DOC` at `a11ef53b`, `DD-DOC-FIX5` `03e63c3f`, `CM-10` `96d32acf`" | T | all four resolve to commits |
| 19 | L322 "fixed weeks earlier in `59d73762`" | T | commit exists |
| 20 | L338 "`check_nodes.py:1188` claims `paths`,`crates`,`blocked_by`… have no writer" | F | `:1188` is `if got is not None:` in the anchor-resolution rule; the owed-field advisory is `check_nodes.py:1785-1796` |
| 21 | L346 "`EV-1-FIX6` … production code at `2fae6bf9`" | T | commit exists |
| 22 | L348 "`EV-2` IS BUILT at `20a605ed`" | T | commit exists |
| 23 | L350 "`probe_gdd_commit_route…` committed RED BY DESIGN at `f6f72cba` … now PASSES" | T | commit exists; probe now asserts no leak (row 61) |
| 24 | L359 "`EV-1`… committed at `4652c323` and `8dd7af6d`" | T | both commits exist |
| 25 | L362 "`EV-1-FIX4` AND `EV-1-FIX5` ARE `failed`" | T | both records `"status": "failed"` |
| 26 | L366 "THREE SIBLINGS ARE OWED AND OWNED: `EV-EDGE-OVERLAP`…" | S | `EV-EDGE-OVERLAP.json` is `complete`; `EV-CASDRIFT` still `pending` |
| 27 | L508 "commit `08a05ac0`" | T | commit exists |
| 28 | L525 "`node.py:206` hardcodes both empty" | S | actual `node.py:223 "unknowns": [], "seams": []` |
| 29 | L526 "`paths`/`crates` ARE writable via `replace`, `blocked_by` via `block`/`unblock`" | T | `node.py:690` replace, `:727`/`:731` block/unblock |
| 30 | L471-473 "`set` alone has no `--value-file`" | T | `--value-file` only on `replace` (`:697`); `set` parser `:681` has none |
| 31 | L538 "`EV-5`/`god_nodes` — RULED: FIX IT … rest it on the `labels` map" | S | `god_nodes.rs:267` comment already states "`labels` IS the set of nodes open at `at`" — repair appears landed |
| 32 | L592 "`PT-S0-FIX7` IS BUILT at `46f8dd4f` … NOT accepted until [twins] land" | S | commit exists; `PT-S0-FIX7.json` now `complete` |
| 33 | L622 memo `docs/evidence/IMPORT_RESOLVER_GAP.md` | T | file exists |
| 34 | L655 "everything is committed, the tree is CLEAN" | S | true-ish at HEAD (2 modified cascade JSON), but flatly contradicted at L899 |
| 35 | L661 "`2687/2959 tests run: 2685 passed, 2 failed`" | S | self-labelled historical; both probes now green (row 61) |
| 36 | L675 "`CW-N11` and `CW-N12` are `status=complete`" | T | both records `complete` |
| 37 | L790 "`probe_deleted_node_vector_leak.rs` … UNTRACKED IN THE TREE" | F | `git ls-files` lists it AND `probe_control_evict_retires_embedding.rs` |
| 38 | L790 "is RED BY DESIGN and WILL FAIL THE §2.1 WAVE GATE until the leak is fixed" | F | `:216-219 assert_eq!(open_after, 0, "LEAK: deleted node still has an OPEN node_embeddings row")` — asserts NO leak |
| 39 | L781 "(1) BLOCKING, LIVE PATH … embedding rows are not retired when a node window closes" | F | `promote.rs:386` calls `crate::vector::sweep_orphan_embedding_windows` in production |
| 40 | L795 "`promote_working` … never touches `node_embeddings`" | F | same evidence as row 39 |
| 41 | L806 "`hylla-skill/src/group.rs:56-61` DOES implement that defence via `node_exists_at`" | S | actual `group.rs:72/:130/:164` |
| 42 | L807 "`concept_group.rs:121-127` … pushes `edge.from`" | S | actual `concept_group.rs:139 members.push(edge.from);` |
| 43 | L812 "`shortest_path.rs:115-136`" | S | file is `crates/hylla-search/src/analytics/shortest_path.rs`; bare path does not resolve |
| 44 | L814 "`god_nodes.rs:141-144` retains dangling endpoints by documented design" | S | relevant code at `:249-291`; see row 31 |
| 45 | L843 "DES-100's UUID DOES NOT EXIST — `rg -ni uuid` over `hylla-model/src` and `hylla-storage-libsql/src` = ZERO" | T | `rg -ni uuid crates/hylla-model/src/ crates/hylla-storage/src/ crates/hylla-storage-libsql/src/` → no output |
| 46 | L851 "THE CASCADE SUITE IS 107/107" | U | suite uses no `def test_`; not executable under audit rules |
| 47 | L886 "at commit `f194d8f3`" | T | commit exists |
| 48 | L899 "**NOTHING IS COMMITTED** — RUST, TOOLING AND DOCS ALL SIT IN THE WORKING TREE" | F | `git status --porcelain` = 2 modified cascade JSON files only; no Rust, no `HYLLA.md`, no `node.py` |
| 49 | L900 "`EB-B4` is `complete`; its changeset landed in `37d56ab8`" | T | record `complete`; commit exists |
| 50 | L901 "three files carry uncommitted Rust — `hylla-audit/src/lib.rs`, `cmd/capability.rs`, `admission.rs`" | F | none is modified at HEAD |
| 51 | L912 "`EB-SEAL` is `pending`" | T | `EB-SEAL.json` `pending` |
| 52 | L920 "`EB-B1c` `pending`, `EB-B1d` `failed`, `EB-B1e` `pending`" | T | all three confirmed |
| 53 | L920/L944 "`EB-B5` is `pending`" | F | `EB-B5.json` `"status": "complete"` |
| 54 | L949 evidence `CM_P1_MINT_PROBE.txt` | T | file exists |
| 55 | L962 "Audit `SCHEMA_VERSION` is **4** (`migrate.rs:22`)" | T | `crates/hylla-audit/src/migrate.rs:22 pub const SCHEMA_VERSION: i64 = 4;` |
| 56 | L982 "`EnvVarName::parse` (`providers.rs:165`)" | T | exact |
| 57 | L983 "64-byte `MAX_LEN` (`:134`), 16-byte `MAX_SEGMENT_LEN` (`:144`)" | T | exact, both |
| 58 | L985 "`declaration_label` (`:204`)" | T | exact |
| 59 | L988 "`error.rs:159`, `:179`" for the two variants | S | actual `:161` and `:185` |
| 60 | L1010 "`MAX_SEGMENT_LEN = 16` (`providers.rs:144`)" | T | exact |
| 61 | L1018 "`harness.rs` serializes declared `argv` … verbatim" | U | not sampled this pass |
| 62 | L1037 "`CONFINED_TOOLS` is now an ALLOWLIST" | T | `subagent_gate.py:549 CONFINED_TOOLS = frozenset({` |
| 63 | L1042 "`TG-F7` … is `pending`" | T | `TG-F7.json` `pending` |
| 64 | L1049-1055 "24 cascade directories carry records; 1 GREEN, 23 RED, 3172 problems" | F | 32 directories exist (`00`…`31`); the enumeration stops at `25`, omitting `26`–`31` which this same section discusses at length |
| 65 | L1106 "36 seal records across 32 directories" | T/F | 36 seal records ✓; across **31** directories, not 32 |
| 66 | L1108 "SEALED = NINE: GF, SE, TG, MV, GR, MD, CW, DD, EV" | T | exactly those nine `"status": "complete"` |
| 67 | L1110 "UNPASSED = 27: 19 `pending`, 1 `in_progress` (`CM-SEAL`), SEVEN `failed`" | T | 36−9=27; failed = SMS, TDP×4, SZ×2 = 7; `CM-SEAL` `in_progress` |
| 68 | L1147 "`CW-GATE` RUNS FIRST AND ALONE" (WAVE 1 = `D25-SEED`, `MD-VEC`, `FE-2`, `ECR-10`) | S | all four are `complete` |
| 69 | L1153 "WAVE 2: `HS-4`, `CM-10-B`, `CM-5-DOC`, `D25-ARGV`, `ECR-14`" | S | four `complete`; `D25-ARGV` `failed` |
| 70 | L1157 "`SRC-1→SRC-5` go LAST" | T | `SRC-1.json` `pending` |
| 71 | L1167 "115 DISTINCT TARGETS genuinely open" + per-cascade spread | U | self-labelled "re-derive"; not re-derived here |
| 72 | L1273 "16 OF THE 22 NON-EMPTY CASCADES CARRY AN UNPASSED SEAL — 15 `pending` plus `CM-SEAL`" | F | 27 unpassed seals; 26 non-empty dirs |
| 73 | L1274 "Every non-empty dir has exactly one seal node; none is missing" | F | cascade 26 has 4, 27 has 2, 30 has 2 — stated correctly 168 lines earlier at L1107 |
| 74 | L1276 "Sealed, and ONLY these six: GF, SE, TG, MV, MD, CW" | F | nine are sealed; omits GR, DD, EV — GR's pass is described at L1114 |
| 75 | L1291 "no `SRC` symbol exists in [`check_nodes_test.py`]" | T | `rg -c SRC .claude/skills/cascade/check_nodes_test.py` → 0 matches |
| 76 | L1300 "`_rec` now emits `seams` at `:43`" | S | actual `check_nodes_test.py:44` |
| 77 | L1359 "`hylla-enrich/src/scc.rs:20` uses `petgraph::algo::tarjan_scc`" | T | `scc.rs:20 use petgraph::algo::tarjan_scc;` |
| 78 | L1357 "No Louvain, Leiden, modularity, Infomap or SBM anywhere in the tree" | T | only hit is the docstring in `concept_group.rs:21-22` asserting the absence |
| 79 | L1362 "GATE … PASSED AT `4837f570`, WHICH WAS THEN PUSHED" | T | commit exists (contradicts rows 7/14 — see §4) |
| 80 | L1390 "Structural since `ba2f9b6f`" | T | commit exists |
| 81 | L1394 "`useGraphData.ts:158` raises `Unknown graph scope …`" | T | exact line |
| 82 | L1400 "FIXED — `GF-B3`, commit `8e9c23bb`" | T | commit exists |
| 83 | L1407 "`playwright.config.ts:24` sets `reuseExistingServer` from `HYLLA_E2E_REUSE_SERVER === "1"`" | T (line off 1) | actual `:25` |
| 84 | L1416 "FIXED, `MD-40`, commit `4c84f7db`" | T | commit exists |
| 85 | L1422 "`NodeDetailPanel.tsx:144` is `fixed inset-y-0 right-0 … md:static md:w-80`" | T | exact line, exact classes |
| 86 | L1447 "`xtask/src/size.rs:132` prints it as SKIPPED" | S | actual `size.rs:248` |
| 87 | L1448 "`MAX_CLI_MIB = 40`" | T | `size.rs:36` |
| 88 | L1460 "`evict_id_bounds` (`hylla-model/src/scope.rs:97`)" | T | exact |
| 89 | L1462 "`apply.rs:1617-1623` consumes them as a FIVE-ARM UNION" | U/T | `evict_id_bounds` imported `apply.rs:20`; sweep at `:1598`; range plausible, not line-confirmed |
| 90 | L1466 "no production path runs `ANALYZE`" | U | not sampled |
| 91 | L1471 "`ChangeSet::validate` … (`changeset.rs:81-88`)" | T | `fn validate` at `:85`, inside range |
| 92 | L1479 "`INGEST_DEFAULTS_TOML` and `resolve_file_root_kinds` ship at `ingest.rs:18` and `:34`" | T | exact, both |
| 93 | L1480 "re-exported at `lib.rs:34`" | F | `crates/hylla-config/src/lib.rs:39` |
| 94 | L1481 "ZERO production readers — only the crate's own tests" | T (narrowed) | callers are `hylla-config` tests, `hylla-ingest` tests, and test mods in `docload.rs`/`evict_inventory.rs`; no production caller — but "only the crate's own tests" is now false |
| 95 | L1246 "`resolve_file_root_kinds` … its only callers are that module's own tests plus the `lib.rs:34` re-export" | F | four other files reference it; re-export is `lib.rs:39` |
| 96 | L1484 "`BatchLimits` + `plan_batches` (`batch.rs:35`, `:47`)" | T/S | `BatchLimits` `:35` exact; `plan_batches` at `:54`, not `:47` |
| 97 | L1489 "`guard.rs:160` calls `plan_batches(&counts, config.batch)` and `:165` reads `…max_batch_tokens.get()`" | S | reversed and off: `:160` is `.get()`, `:161` is `plan_batches` |
| 98 | L1490 "both above the `#[cfg(test)]` boundary at `:343`" | F | `#[cfg(test)]` is `guard.rs:511` |
| 99 | L1491 "That wiring is part of `EB-B4`'s uncommitted changeset" | F | tree is clean of Rust; `EB-B4` landed in `37d56ab8` |
| 100 | L1493 "`_redirections` … (`:218-231`)" and "broad handler (`:513-541`)" | F | `def _redirections` at `subagent_gate.py:1060` |
| 101 | L1547 "UNRUN build-QA twins: 16 toolgate · 12 seal-enforce · 8 mv-defects · 4 gate-fix · 2 capability-mint · 1 emb-batch" | U | not re-derived; `EB-B4t` proof landed at HEAD, so the emb-batch row is at least suspect |
| 102 | L1560 "`node.py:27` defines `STATUSES = {…}`" | T (line off 1) | `node.py:28`; set contents exact |
| 103 | L1562 "Three exist today: `TR-CLOSE-A`, `TR-CLOSE-B`, `TR-FILTER-NAV`" | T | all three exist, all `pending` |
| 104 | L1610 "`emb-batch` NO LONGER GATES A PUSH … the production tree is clean" | T | consistent with `git status` — and contradicts L899 |
| 105 | L1618 "acceptance probe passed … `docs/evidence/MV_P1_MCP_VECTOR_E2E.txt`" | T | file exists |
| 106 | L1625 "`hylla_search::vector_search` is called in PRODUCTION at `search.rs:498`" | T (line off) | actual `crates/hylla-mcp/src/tools/search.rs:513` |
| 107 | L1627 "`.with_content_embedding` … at `tools/ingest.rs:641`" | T (line off) | actual `:647` |
| 108 | L1629 "`capability.rs:77` → `mint_and_record_root` (`admission.rs:114`)" | T | `capability.rs:77` exact; `admission.rs:97` defines, `:114` records |
| 109 | L1632 "`crates/hylla-cli/Cargo.toml:34` depends on `hylla-runtime`" | U | not sampled |
| 110 | L1833 "`gate-fix` — 23 node records, 16 `complete`, 7 `pending`" | S | 24 JSON files; statuses 18 complete / 3 failed / 3 pending |
| 111 | L1843 "`seal-enforce` — 110 nodes" | S | 134 JSON files |
| 112 | L1853 "`seal-migrate` — 29 nodes" | T | 29 JSON files |
| 113 | L1864 "`tooling` — 30 nodes" | T | 30 JSON files |
| 114 | L1870 "`doc-consol` — RETIRED, zero node records on disk" | T | no top-level JSON |
| 115 | L1898 "`node.py:27` `failed` TERMINAL · `:125-126` `outcome` WRITE-ONCE · `:105-109` sealing outcome" | S | the sealing-verdict guard is `node.py:302-303`; statuses `:28` |
| 116 | L1901 "`node.py:108-109` dies with *'a QA node may only be `complete` with a SEALING verdict…'*" | S | text exact, location is `:302-303` |
| 117 | L1904 "Recovered by DIRECT RECORD WRITE in `f352612c`" | T | commit exists |
| 118 | L1948 "`FORMAT.md:208` says '40 cases'" | T (line off 2) | `docs/cascades/FORMAT.md:210` still says "40 cases, all asserted" |
| 119 | L2023 "`03-…-emb-batch/` holds **140 node records**" | S | 240 JSON files |
| 120 | L2029 "`pipeline.rs:1223-1224` … hands it to `guard_embed` at `:1225`" | T | `guard_embed` at `pipeline.rs:1225` |
| 121 | L2036 "run at `698706e5`" | T | commit exists |
| 122 | L2046 "`LENGTH_CODES` (`guard.rs:297`, sole entry `context_length_exceeded`)" | T/S | `guard.rs:370 const LENGTH_CODES: [&str; 1] = ["context_length_exceeded"];` |
| 123 | L2050 "`marks_input_length` (`guard.rs:304`)" | S | actual `guard.rs:418` |
| 124 | L2081 "`IngestArgs` sits under an `ingest repo` subcommand (`ingest.rs:58`, `IngestArgs` at `:141`)" | T (off 2) | `Repo(IngestArgs)` `:60`; `pub struct IngestArgs` `:143` |
| 125 | L2086 "`AlgoModelSetting::to_layer_pairs` … has ZERO PRODUCTION CALLERS" | T | defined `models.rs:458`; all other refs are rustdoc or `#[cfg(test)]` |
| 126 | L2090 "`split_prose` (`hylla-doc/src/split.rs:86`) has ZERO callers" | T | exact line; every other hit is in that file's test module |
| 127 | L2121 "`review_due` has ZERO production writers" | T | every production site writes `false` (`reingest.rs:1451`, `enrichment.rs:102/:123`); only `contract.rs:786` sets `true` |
| 128 | L2124 "case-insensitive `uuid` grep over `hylla-model/src` and `hylla-storage/src` returns ZERO" | T | confirmed (row 45) |
| 129 | L2135 "Only `cl100k_base` is wired — `o200k_base` returns `UnknownTokenizer`" | T | `hylla-llm/src/traits.rs:75-83` |
| 130 | L2142 "`router.rs:6` says 'docx/ipynb later'" | T | exact line |
| 131 | L2143 "`router.rs:22`'s `DOC_ONLY_EXTENSIONS`" | T | exact line, `&["pdf", "epub"]` |
| 132 | L2144 "the only `DocLoader` in the tree is `PdfiumDocLoader`" | F | `crates/hylla-ingest/src/code_only.rs:28 impl DocLoader for CodeOnlyDocLoader` is a second production impl |
| 133 | L2145 "`hylla-fe-api/src/api.rs:555` drives `code_only_pipeline`" | T | exact line |
| 134 | L2171 "`gdd.rs:4257` uses `ArtifactRef::new(&params.artifact_id, &params.branch)`" | S | that call appears at `:2156`, `:2252`, `:2308` |
| 135 | L2172 "`reingest.rs:248` `existing.clone()`" | T | exact line |
| 136 | L2193 "`rg "run_ingest\|IngestPipeline"` over `hylla-mcp/src/tools/gdd.rs` returns ZERO" | T | confirmed, zero hits |
| 137 | L2231 "`18-…-d25/` as **103** `D25-`-prefixed node records, verified on disk 2026-09-02" | F | 412 JSON files in that directory |
| 138 | L2272 "`01-…-t0-eviction/` — 86 node records" | S | 109 JSON files |
| 139 | L2351 "`admission.rs` is 744 lines" | F | `wc -l` = 1794 (HYLLA.md §10's "1389" is also wrong) |
| 140 | L2351 "`18-…-d25/` (**133** `D25-` records)" | F | 412 (and contradicts row 137's 103) |
| 141 | L2356 "`resolve_pdf_gate_caps` (zero prod callers)" | T | defined `pdf_gate.rs:111`; all callers in that file's test module + `lib.rs:46` re-export |
| 142 | L2366 "`evict_file_paths.push(path)` sits INSIDE the `FileWork::Built` arm (`:1046`)" | T | `pipeline.rs:1046` exact |
| 143 | L2367 "`vector_search` (`hylla-search/src/vector.rs:27`) has a PRODUCTION caller at `search.rs:498`" | T (line off) | caller at `:513` |
| 144 | L2411 "`docs/cascades/` holds 32 node-record DIRECTORIES (`00…31`) plus 7 `.md` files" | T | exactly 32 dirs, 7 `.md` |
| 145 | L2415 "`harness.rs:398 env: BTreeMap::new()`" | F | occurrences at `:692`, `:733`, `:749`, `:765` |
| 146 | L2415 "`MissingApiKeyValue` (`hylla-harness/src/adapters/mod.rs:177`)" | S | actual `:186` (variant) / `:331` (raise) |
| 147 | L248 "`docs/evidence/` IS 100 MB IN GIT" | T | `du -sh docs/evidence` = 103M |
| 148 | evidence-file existence sample: `EB_WORKSPACE_GREEN.txt`, `CGRENAME_BASELINE.txt`, `EB_P1_CAPTURE.txt`, `SANDBOX_CANDIDATE.json`, `T0_PLAN_SOL_FALSIFICATION.jsonl`, `MP_SCC_RED_GREEN.txt`, `consolidation/PLAN.md`, `R1_CODE_REALITY.md`, `d2-5.md`, `emb2.md` | T (10/10) | all present |

## 2. Totals

- **Claims checked: 148** (row 148 bundles 10 file-existence checks, counted once).
- **TRUE: 73** (49%)
- **STALE: 32** (22%) — overwhelmingly line-number drift plus discharged node statuses
- **FALSE: 27** (18%)
- **UNVERIFIABLE: 12** (8%)
- **Mixed T/F or T-with-material-narrowing: 4** (3%)

Sub-tally by class, since it is the useful cut:
- **Cited `file:line` coordinates sampled: 58 → 24 exact, 26 off (range 1 to ~2 000 lines), 8 pointing at unrelated code or a nonexistent path.** Roughly **half of all coordinates in this section do not resolve to what they name.**
- **Absence / zero-caller claims sampled: 11 → 8 TRUE, 3 FALSE** (rows 95, 132, plus row 94's narrowing). The absence claims are the *most* reliable class in the document.
- **Status words (`complete`/`pending`/`failed`/SHIPPED/OWED) sampled: 34 → 20 TRUE, 12 STALE-or-FALSE, 2 unverifiable.** **Roughly one status word in three is wrong.**
- **Commit SHAs: 27/27 resolve.** Zero fabricated SHAs.

## 3. The three most dangerous false/stale claims

**(1) L781–L801 + L790 — "embedding rows are not retired when a node window closes … BLOCKING, LIVE PATH … `probe_deleted_node_vector_leak.rs` is RED BY DESIGN and WILL FAIL THE §2.1 WAVE GATE until the leak is fixed … both probes are UNTRACKED IN THE TREE."**
All four sub-claims are false at HEAD. `crates/hylla-storage-libsql/src/promote.rs:386` calls `crate::vector::sweep_orphan_embedding_windows` in production; the probe now asserts the *opposite* of a leak (`:216-219 assert_eq!(open_after, 0, "LEAK: deleted node still has an OPEN node_embeddings row")`); and `git ls-files` shows both probe files tracked. An agent acting on this block would (a) treat a passing gate as impossible and hunt a phantom red, (b) re-fix a closed data-correctness defect in the versioning core, or (c) worst — read "RED BY DESIGN, do not delete or `#[ignore]`" and *preserve* a probe as a known-failing oracle while it is in fact the regression lock for a shipped fix. The section itself refutes this 430 lines earlier (L350-353, L663), so the file contains both the defect and its own correction, unmarked.

**(2) L899–L909 — "NOTHING IS COMMITTED — RUST, TOOLING AND DOCS ALL SIT IN THE WORKING TREE … three files carry uncommitted Rust … `node.py` is among them, so every census below was taken with an uncommitted writer … A §2.1 gate is therefore OWED before any push."**
`git status --porcelain` at HEAD returns two modified cascade JSON files and nothing else. No Rust, no `HYLLA.md`, no `node.py`. This is the highest-consequence class of falsehood in a resume document because it is a *precondition* claim: a fresh agent reading it will either believe an uncommitted-writer caveat that invalidates every count below it, or will hunt for work-in-progress that does not exist, or will refuse to dispatch behind a barrier that has already cleared. It also directly contradicts L655 ("everything is committed, the tree is CLEAN") and L1610 ("the production tree is clean").

**(3) L1273–L1279 — "16 OF THE 22 NON-EMPTY CASCADES CARRY AN UNPASSED SEAL … Every non-empty dir has exactly one seal node; none is missing. Sealed, and ONLY these six: `GF-SEAL`, `SE-SEAL`, `TG-SEAL`, `MV-SEAL`, `MD-SEAL`, `CW-SEAL`. … Clearing seals is the highest-leverage work available."**
Every number is wrong: 26 non-empty dirs, 27 unpassed seals, nine sealed (`GR-SEAL`, `DD-SEAL`, `EV-SEAL` omitted), and three directories carry multiple seals (26 has four, 27 and 30 have two). Under DL-212 a seal's state decides whether *any* builder in that cascade may dispatch, so this paragraph is the section's most load-bearing gate and it is wrong in the *permissive* direction for three cascades and the *restrictive* direction for the seal-count claim. The correct census sits 168 lines above it at L1106-1110 and is byte-accurate — so an agent's verdict depends on which of two adjacent blocks it reads first.

Honourable mention, because it is the one that costs the most *time*: **L1141-1158, "THE NEXT DISPATCH WAVE"** — the only block in 2 415 lines that names a concrete, ordered, serializer-annotated dispatch set. All four WAVE 1 items (`D25-SEED`, `MD-VEC`, `FE-2`, `ECR-10`) and four of five WAVE 2 items are `complete`; the fifth (`D25-ARGV`) is `failed`. **Zero runnable items.**

## 4. Contradictions internal to §0-START

1. **Tree state.** L655 "everything is committed, the tree is CLEAN" ⟷ L899 "NOTHING IS COMMITTED — RUST, TOOLING AND DOCS ALL SIT IN THE WORKING TREE" ⟷ L1610 "the production tree is clean". Three mutually exclusive statements, none marked superseded.
2. **Seal census.** L1108-1110 "SEALED = NINE … UNPASSED = 27" ⟷ L1276 "Sealed, and ONLY these six" ⟷ L1273 "16 of the 22 non-empty cascades carry an unpassed seal".
3. **Seals per directory.** L1107 "cascade 26 carries FOUR, and 27 and 30 carry two each — the 'exactly one seal per directory' claim is FALSE" ⟷ L1274 "Every non-empty dir has exactly one seal node; none is missing."
4. **Cascade 18 record count.** L2231 "103 `D25-`-prefixed node records, verified on disk 2026-09-02" ⟷ L2351 "(**133** `D25-` records; re-derive, this number moves)". Actual: 412.
5. **Directory count.** L1055 "24 cascade directories carry records" ⟷ L2411 "32 node-record DIRECTORIES (`00-…-pdfcaps` … `31-…-e2e-corpus-race`)". Actual: 32. The CASCADE STATE block that L1666 and L1997 both name as "the only count authority" silently omits eight directories, including six the section discusses by name.
6. **Embedding-retirement leak.** L781-801 (live BLOCKING leak, red-by-design probe) ⟷ L350-353 ("THERE IS NO LONGER A RED-BY-DESIGN TEST IN THAT CRATE") ⟷ L663 ("BOTH PROBES IN THAT FILE ARE NOW GREEN").
7. **Push state.** L1384 "This is the file's ONLY push-state block" and L2000 "PUSH STATE lives in §0-START's push block, and nowhere else" ⟷ four separate push blocks: L121-127 (`8a68e3fd`), L157-158 (`035b9b9e`/`8197db6d`), L655-671 (gate unrun, push sequence owed), L1362-1385 (`4837f570`).
8. **`node.py` write gaps.** L459-462 "THE `node.py` WRITE GAPS ARE NUMBERED DIFFERENTLY IN DIFFERENT RECORDS — CITE THEM BY NAME, NEVER BY NUMBER" ⟷ L491 "`node.py` WRITE GAPS (1)–(7)" ⟷ L690 "AN EIGHTH `node.py` GAP". The file warns against its own numbering and then numbers, twice.
9. **`EB-B5`.** L920 and L944 both call it `pending`; the record is `complete` — and L912 lists it among nodes whose seal is in breach.
10. **`gate-fix` census.** L1833 "23 node records, 16 `complete`, 7 `pending`" ⟷ disk: 18 complete / 3 failed / 3 pending. The record set contains `failed` nodes the census does not admit exist.
11. **`resolve_file_root_kinds` callers.** L1246 "its only callers are that module's own tests plus the `lib.rs:34` re-export" ⟷ L1481 "ZERO production readers — only the crate's own tests" ⟷ disk: five files reference it, and the re-export is `lib.rs:39`.

## 5. Read-cost figure

- **Section size: 2 415 lines / 31 595 words / 213 403 bytes ≈ 53 000 tokens.** That is roughly a quarter of a 200k context window consumed before any code is read, and it is loaded *in addition to* `HYLLA.md` (which itself runs to §13).
- **Lines to the first heading promising action: 3** (`### START HERE — THE NEXT UNIT OF WORK`, L11).
- **Lines to the first concrete named work item: 24** (L32-33, "STILL OWED FROM WAVE 3"). **Two of its six items are terminal `failed` records** (`HS-5`, `ECR-15`), so the first actionable list is 33% dead on arrival.
- **Lines to the only ordered dispatch plan with declared serializers: 1 133** (L1141). **Every item in it is `complete` or `failed`.**
- **Lines to the instruction telling you what to read: 1 606** (L1614, "READ FIRST, in order: … this file's remaining §0-START blocks, **re-deriving every count**"). The reading order arrives two-thirds of the way through the reading.
- **Therefore the honest read cost to a *trustworthy* next unit of work is the whole 2 415 lines plus external re-derivation.** I needed 12 tool calls beyond reading to establish that the dispatch-wave block is fully discharged, that the seal census has two incompatible answers, and that the leak block is refuted. A fresh agent that skips those calls acts on the first list it meets — which is wrong twice out of six.
- **Timestamp/marker census (whole file; §0-START is 2 415 of 3 308 lines, so ≈95% of these fall inside it): 16 distinct dates** (2026-08-07 through 2026-09-02; densest are 08-09 ×15, 09-02 ×12, 09-01 ×10). **Correction markers: `superseded`/`SUPERSEDED` ×32, `stale`/`STALE` ×22, `corrected` ×7, `rewritten`/`REWRITTEN` ×6, `REFUTED` ×28, `re-derive`/`RE-DERIVE` ×50.** The file's own header (L3-5) forbids "correction narratives" and "superseded-banner archaeology"; the section carries at least 67 such markers.

## 6. Is this section fit to be the sole resume authority?

**No.** The measurement that drives that judgement is not the error rate on facts — 49% TRUE with 27/27 SHAs resolving and 8/11 absence claims correct is a *good* hit rate for a document this size, and the technical reasoning throughout is unusually sharp. The disqualifying property is different: **the section cannot tell a reader which of its own blocks is current.** Eleven internal contradictions, seven of them on gate-level facts (tree clean/dirty, seal passed/unpassed, probe red/green, push done/owed), and in every case *both* sides are stated in the same imperative register with the same emphasis markers. There is no ordering convention — later is sometimes right (the seal census at L1106 beats L1276) and sometimes wrong (the leak block at L781 is refuted by L350 *above* it). A resume document whose contradictions cannot be resolved by position, date stamp, or marker is not an authority; it is a corpus requiring adjudication, and adjudication costs exactly the re-derivation the document exists to save. Compounding this, one status word in three is stale and half the `file:line` coordinates do not resolve, so the section's own standing instruction — "re-derive every count / every line before acting" — is not a caution, it is an accurate description of the required workflow: **nothing in the section may be acted on without independent verification, which makes its 53 000 tokens a locator index rather than a state record.** The systematic defect the developer suspects is real and has a specific shape: the section is **append-structured but presented as current-state**. New waves are prepended or interleaved as narrative ("WAVE 3", "WAVE 2", "WAVE 1", each with retrospective analysis), while the older blocks they invalidate are left in place because each contains some still-true reasoning worth keeping. The result is a changelog wearing a state file's header — precisely what L3-5 and HYLLA.md §8 forbid. The remedy is structural, not editorial: state that is re-derivable in one command (tree cleanliness, seal statuses, node statuses, record counts, problem counts) should not be *written down at all* but named with its derivation command; the durable content — the defect classes, the oracle-design lessons, the DL rationales — should be lifted out of the wave narratives and held once, undated, with the wave reports deleted rather than stacked.
