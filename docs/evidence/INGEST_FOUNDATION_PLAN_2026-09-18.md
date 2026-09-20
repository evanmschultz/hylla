# Ingest foundation plan (DL-348 items 1-10, DL-345, DL-346)

Planner output (Opus, read-only), 2026-09-18. Every file:line was read by the planner; items marked INFERENCE were not verified. Orchestrator rulings added at the end.

Credit: the developer's 2023 fenec/python_parser work and 2025 PLAN.md (`d726cd0f`) came first; Code-Craft / HCGS (Sounthiraraj et al., Cisco, arXiv:2504.08975) gave it its vocabulary.

## Units (one seam, one oracle each)

| Unit | What | Oracle (red today) | Blocked by |
|---|---|---|---|
| F0a | `crates/hylla-foundation` + `fixtures/foundation/` (Rust, Python, TS, JS, Go; cross-file calls; runtime gix repo); every foundation test, red | `xtask foundation` lists all red for their stated reason | — |
| F0b | `xtask foundation` known-red check (list only shrinks); CI installs the four servers | `listed_test_passing_fails_the_check` | F0a |
| U1a | declared per-language unit/container/graph-only classes | `every_bage_kind_in_foundation_fixture_classifies_once` | F0a |
| U1b | declared servers per language + install hints | `each_code_language_declares_command_and_install_hint` | F0a |
| U4 / U4r / U4g | root-relative ids (cascade 53 NI-ROOTREL-INGEST/-REFUSE/-GDD) | `ids_identical_across_two_checkout_directories`, `no_id_or_path_contains_checkout_root`, `ni_gdd_root_relative` | F0b; U4g also Q8 |
| U2 | detect servers, typed `LanguageServerMissing` before any write | `ingest_refuses_when_server_absent_names_server_and_install_hint`, `refused_ingest_leaves_store_untouched` | U1b, U4 |
| U3 | error reaches CLI/MCP/fe-api with install hint | `cli_ingest_missing_server_error_reaches_user_with_install_hint` | U2 |
| U5 | branch guard | `ingest_refuses_when_checked_out_branch_differs` | U2 |
| U6 | read declared branch from git objects | `ingest_reads_declared_branch_objects_not_worktree` | U5 |
| U7 | LSP session per (root, language), readiness refusal | `ingest_refuses_when_server_never_ready` | U6 |
| U8 | `calls` edges from call hierarchy (Rust) | `calls_edge_cross_file_rust` | U7 |
| U8p/t/j/g | Python, TS, JS, Go adapters | `calls_edge_cross_file_{python,typescript,javascript,go}` | U8 |
| U9 | import/reference edges from definition; static cross-file stops | `no_cross_file_edge_has_static_provenance` | U8 |
| U9b / U9c | bage `implementation` + type hierarchy upstream; `implements` edges | bage test; `implements_edge_from_server_rust` | U9b: —; U9c: U9, U9b |
| U10 | containers above the file, no `code.File` nodes, one artifact node | `container_tier_node_contains_units`, `no_code_file_nodes` | U1a, U9 |
| U14 / U14g | re-summarise every dependant up to the artifact; same on GDD | `callee_change_marks_callers_containers_and_artifact_for_resummary`, `unrelated_function_keeps_summary`, `gdd_edit_to_callee_marks_callers_stale` | U10; U14 |
| U11 | levels from dependency edges | `level_zero_is_function_with_no_internal_deps`, `caller_level_exceeds_callee_level`, `artifact_node_is_highest_level` | U1a, U8, U10 |
| U11b | container level rule | `container_level_follows_ruled_rule` | Q1, U11 |
| U12 | callee summaries in enrichment context | `caller_enrichment_context_contains_callee_summary` | U11 |
| U13 | eligibility from declared rule | `statement_node_is_never_summarized` | U1a |
| U20 | pairing checks group by enclosing function | `pairing_not_false_positive_across_statement_node` | U13 |
| U15 | content + summary vector per node (facet column) | `function_node_holds_content_and_summary_vectors_independently` | — |
| U16 | content vectors only for function-level units | `statement_node_has_no_vector`, `embedding_rule_traceable_to_language_declaration` | U1a, U15, U10 |
| U17 | summary vectors on submit | `function_unit_has_content_and_summary_vectors`, `container_has_summary_vector_only` | U16, U12 |
| U19 / U19b | exact search default; declared approximate mode | `exact_vector_search_returns_true_top_k_beyond_search_l`, `ann_mode_reports_itself_approximate` | U15; U19 |
| U18c | FTS5 external content | `keyword_index_holds_no_second_copy` | U15 |
| U18a / U18b | ordered span edges; content once, reproducible | `span_edges_round_trip_order_and_offsets`, `file_bytes_reproduce_exactly_from_graph`, `content_stored_once` | Q2, U18c; U18a, U10, U6 |
| B1-B4 | benchmark harness, graphify head-to-head, CoIR/BEIR baselines, speed/size at matched recall | named per unit in the planner report | B1: — |
| U-DOC | SPEC/HYLLA/plan text matches DL-348, founders credited | `doc-foundation` check | — |

Serializers: `hylla-ingest/src/pipeline.rs` (U4, U2, U5, U6, U7, U8, U9, U10, U14), `builder/code.rs` (U4, U9, U10, U18b), `hylla-enrich` ready/context (U11, U11b, U12), `storage-libsql` vector.rs (U15, U19, U19b) and schema.rs (U15, U18c, U18a), `hylla-mcp/src/tools/enrich.rs` (U12, U17), `KNOWN_RED.txt`, workspace `Cargo.toml` (F0a, B1, U9c).

## Open questions for the developer (planner recommendations)

- Q1 (DL-348 item 2): container level. RULED by the developer (DL-351): every container — package, directory, branch, artifact/repo/project — has level 1 + the highest level below it. Levels never schedule work: a node is summarised the moment its dependencies and children are done, so nodes at different levels (e.g. 4 and 15) summarise in parallel; summaries run through harness agents; OpenAI-compatible endpoints are used for embeddings only.
- Q2 (DL-348 item 7): bytes between units. RULED by the developer as recommended (DL-351 item 4): every byte in exactly one leaf segment (unit or interstitial); containers hold ordered (ordinal, start, end) edges and no copy of the text. Unblocks U18a.
- Q3: servers read disk, ingest reads git objects. Rec: refuse unless checked-out branch = declared and tracked files equal their blobs.
- Q4: Python server. Rec: basedpyright, then pyright.
- Q6: servers execute repo code (build scripts, proc macros). DL-250 says ingest assumes trusted input; planner suggests a trust binding (would narrow DL-250, so it is the developer's call).
- Q7: legacy absolute-id corpora. Rec: one-time re-key migration.
- Q8: GDD legs after root-relative ids. Rec: explicit `repo_path` per leg.
- Q9: one foundation crate with several test targets. Rec: accept.
- Q10: callees outside the artifact. Rec: no edge, counted in the report.
- Q11: node with content + summary vector in search. Rec: returned once, min distance, report which matched.
- Q12: summary embedded at submit. Rec: yes, same model and dimension as ingest.

## Orchestrator rulings (DL-337 item 10; scope unchanged, per DL-348 item 11)

- Q5 (registry "ships NO defaults" vs detection): the server table (U1b) and the unit rules (U1a) ship as seeded, user-editable DEFINITIONS read from settings, never compiled tables (HYLLA §1 first rule). A missing or unregistered server is still the loud typed error with install hints. No DL supersession needed.
- Q9: accepted as recommended.
- U20 scope: "enclosing function" is defined only by the declared unit rules (U1a), so the pairing check takes them: `ResourceLeakCheck` gets a declared constructor (nearest ancestor classed `unit`; an undeclared kind fails loud), the MCP skill registry passes the loaded rules as enrich does, and the oracle builds the check from the declared rules. The oracle's assertion is unchanged; only its construction moves. Rejected: ingest stamping a class on every node (collides with the U4/U9/U10/U18b `builder/code.rs` edits and needs rules ingest does not receive).
- LSP sessions are per BRANCH (developer, 2026-09-19: "isn't this supposed to be by branch? Worktrees/branches should have different lsp instances so they can run in parallel"): a session is keyed by (artifact, branch, checkout root, language); the server runs against a checkout of the declared branch (its own worktree, never another branch's), so two branches ingest in parallel with separate servers and a branch never reads another's files; a second ingest of the same branch reuses its session. Unit U7b after U7.
- Q3, superseded by the per-branch ruling above: servers run against a checkout of the DECLARED branch materialised from its git objects, and ingest reads the same objects, so a differing live worktree is not a reason to refuse. U5's tracked-file-divergence refusal is replaced once U7b lands; the U6 oracle (read from objects) is the target behaviour.
- Q4: basedpyright (CI already installs it); pyright is the fallback only if basedpyright is absent. Q7: one-time re-key migration. Q8: explicit `repo_path` per GDD leg. Q10: no edge for callees outside the artifact, counted in the report. Q11: a node matching on both vectors is returned once at its minimum distance, reporting which facet matched. Q12: summaries are embedded at submit with the ingest's declared model and dimension.
- Benchmark route: B2-B4 declare the dev evidence embedding route (OpenRouter `openai/text-embedding-3-small`, HYLLA §8) in a per-run TOML naming the key variable only; that is a declaration, not a hardcode.
