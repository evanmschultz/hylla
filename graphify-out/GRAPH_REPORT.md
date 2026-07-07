# Graph Report - .  (2026-07-07)

## Corpus Check
- 47 files · ~151,977 words
- Verdict: corpus is large enough that graph structure adds value.

## Summary
- 302 nodes · 643 edges · 14 communities (13 shown, 1 thin omitted)
- Extraction: 95% EXTRACTED · 5% INFERRED · 0% AMBIGUOUS · INFERRED: 31 edges (avg confidence: 0.82)
- Token cost: 667,000 input · 30,000 output

## Community Hubs (Navigation)
- [[_COMMUNITY_Rust Builder & QA Personas|Rust Builder & QA Personas]]
- [[_COMMUNITY_FE & Closeout Personas|FE & Closeout Personas]]
- [[_COMMUNITY_Dependency Rulings & Storage Pins|Dependency Rulings & Storage Pins]]
- [[_COMMUNITY_SPEC Invariants & Debrief Design|SPEC Invariants & Debrief Design]]
- [[_COMMUNITY_bage Parsing & Region Anchors|bage Parsing & Region Anchors]]
- [[_COMMUNITY_Governance & Merge Gates|Governance & Merge Gates]]
- [[_COMMUNITY_Legacy GDD Design Notes|Legacy GDD Design Notes]]
- [[_COMMUNITY_Release & Desktop Packaging|Release & Desktop Packaging]]
- [[_COMMUNITY_MCP Tool Surface|MCP Tool Surface]]
- [[_COMMUNITY_xtask Gate Runner|xtask Gate Runner]]
- [[_COMMUNITY_MCP Server Config|MCP Server Config]]
- [[_COMMUNITY_CI Tiers|CI Tiers]]
- [[_COMMUNITY_Concept Groups & Slug Registry|Concept Groups & Slug Registry]]
- [[_COMMUNITY_Devcontainer Bootstrap|Devcontainer Bootstrap]]

## God Nodes (most connected - your core abstractions)
1. `SPEC.md — Hylla Foundational Specification` - 43 edges
2. `CLAUDE.md — Project Constitution (Rust rewrite)` - 31 edges
3. `AGENTS.md — Agent Harness Guidance` - 21 edges
4. `README.md — Hylla Overview` - 19 edges
5. `ta-fe-planning Agent Persona` - 18 edges
6. `ta-rs-planning Agent Persona` - 18 edges
7. `docs/RUST_REWRITE_EVALUATION.md` - 18 edges
8. `ta-fe-build-qa-proof Agent Persona` - 17 edges
9. `ta-go-planning Agent Persona` - 17 edges
10. `Section 0 Semi-Formal Reasoning (5-pass certificate)` - 17 edges

## Surprising Connections (you probably didn't know these)
- `§1.1.23 SEARCH-FIRST invariant (keyword + vector indexes day one)` --semantically_similar_to--> `Measurably-beat-Grep search target (token-cost-per-useful-result)`  [INFERRED] [semantically similar]
  CLAUDE.md → SPEC.md
- `§1.1.26 GENERATED TOOL DOCS invariant (docs from registered tool table)` --semantically_similar_to--> `§1.1.7 Schema-rewriting token efficiency (bound params stripped from tools/list)`  [INFERRED] [semantically similar]
  CLAUDE.md → SPEC.md
- `§1.1.13 No SQLite anywhere invariant (Go-era; superseded tension with turso adapter)` --conceptually_related_to--> `flyta embedded storage adapter (Graph+Keyword+Vector+GraphRAG on Turso)`  [AMBIGUOUS]
  SPEC.md → README.md
- `CI Integration Tier (opt-in real DGraph)` --conceptually_related_to--> `Real testcontainers / no behavioral mocks test policy`  [INFERRED]
  .github/workflows/ci.yml → CLAUDE.md
- `LLM seam: Embedder + AnalogyJudge/ChatModel traits (OpenAI-compat → Ollama)` --shares_data_with--> `LLM pairwise analogy judge + embeddings prefilter (analogous-to edges)`  [INFERRED]
  CLAUDE.md → SPEC.md

## Import Cycles
- None detected.

## Hyperedges (group relationships)
- **Adversarial QA Twin Pattern (proof plus falsification, both must pass)** — claude_agents_ta_fe_build_qa_proof, claude_agents_ta_fe_build_qa_falsification, claude_agents_ta_fe_plan_qa_proof, claude_agents_ta_fe_plan_qa_falsification, claude_agents_ta_go_build_qa_proof, claude_agents_ta_go_build_qa_falsification, claude_agents_ta_go_plan_qa_proof, claude_agents_ta_go_plan_qa_falsification, claude_agents_ta_rs_qa_proof, claude_agents_ta_rs_qa_falsification [EXTRACTED 1.00]
- **Rust-Rewrite Build Pipeline (plan to build to adversarial QA)** — claude_agents_ta_rs_planning, claude_agents_ta_rs_builder, claude_agents_ta_rs_qa_proof, claude_agents_ta_rs_qa_falsification [EXTRACTED 1.00]
- **Tillsyn Cascade Lifecycle (planning, build, build-QA twins, closeout)** — claude_agents_ta_go_planning, claude_agents_ta_go_builder, claude_agents_ta_go_build_qa_proof, claude_agents_ta_go_build_qa_falsification, claude_agents_ta_closeout [EXTRACTED 1.00]
- **Enforced bottom-up summaries feed cross-domain concept groups** — spec_enrichment_gate, spec_enrichment_tool_pair, spec_cross_domain_concept_groups, spec_analogy_judge, spec_concept_slug_registry [EXTRACTED 1.00]
- **GDD dual-write edit flow (locator contract + shadow workspace + bage file leg)** — spec_gdd_dual_write_coordinator, spec_tier1_locator_contract, spec_region_hash_occ, spec_shadow_graph, readme_bage, spec_node_rename_transition [EXTRACTED 1.00]
- **Rust merge gate (xtask ci = fmt + clippy + nextest + coverage floor)** — github_workflows_ci_workflow, claude_xtask_ci_gate, github_workflows_ci_cargo_nextest, github_workflows_ci_cargo_llvm_cov, claude_coverage_floor [EXTRACTED 1.00]
- **No-silent-caps discipline: bug harvest to invariant to trait shape** — docs_rust_rewrite_lessons_silent_default_limits, docs_rust_rewrite_evaluation_stream_page_reads, docs_rust_rewrite_evaluation_five_new_invariants, docs_legacy_reference_readme_notes_mcp_guardrails [INFERRED 0.85]
- **Agent-driven enrichment protocol (default write path)** — docs_rust_rewrite_lessons_agent_tool_trio, docs_rust_rewrite_lessons_mcp_sampling_unavailable, docs_rust_rewrite_evaluation_enrichment_ready_tool, docs_rust_rewrite_evaluation_eligibility_policy, docs_rust_rewrite_evaluation_one_gated_write_path [EXTRACTED 1.00]
- **xxHash64 region-anchor round-trip edit contract (Hylla-bage cross-system)** — docs_dep_digests_bage_region_anchor_contract, docs_dep_digests_bage_session_two_phase, docs_legacy_reference_hylla_node_contract_two_hash_drift_gate, docs_legacy_reference_hylla_node_contract_normalization_rule, docs_rust_rewrite_evaluation_gdd_coordinator [EXTRACTED 1.00]

## Communities (14 total, 1 thin omitted)

### Community 0 - "Rust Builder & QA Personas"
Cohesion: 0.06
Nodes (54): HYLLA_NODE_CONTRACT.md (bage repo), TDD-First Development, ta-rs-builder Agent Persona, cargo xtask ci Aggregate Merge Gate, Real Testcontainers / No Behavioral Mocks Test Rule, rust-analyzer LSP, ta-rs-planning Agent Persona, bage (Rust tree-sitter parse/edit crate) (+46 more)

### Community 1 - "FE & Closeout Personas"
Cohesion: 0.23
Nodes (41): ta-closeout Agent Persona, Sibling-Context Note (tillsyn persona sync), Tillsyn Workflow System of Record, ta-fe-build-qa-falsification Agent Persona, ta-fe-build-qa-proof Agent Persona, Visible-Error Verification (role=alert beyond console), ta-fe-builder Agent Persona, Playwright MCP (+33 more)

### Community 2 - "Dependency Rulings & Storage Pins"
Cohesion: 0.06
Nodes (39): flyta Status Digest (docs-only, pre-alpha), flyta designed GraphRagStore port (capabilities/upsert/khop/search/retrieve; 9 gaps vs Hylla), flyta is docs-only pre-alpha (3 LOC, empty crates) - do not depend, turso 0.6.1 engine matrix: no recursive CTEs, BM25 FTS via Tantivy, brute-force vector, single-writer WAL, docs/DEPENDENCIES.md (verified dependency pins), Hand-rolled tonic 0.14 + prost DGraph client over stale dgraph-tonic, libsql 0.9.30 as embedded storage adapter (flyta 404 ruling), Latest-STABLE-only pre-release exclusion policy (+31 more)

### Community 3 - "SPEC Invariants & Debrief Design"
Cohesion: 0.10
Nodes (30): §1.1.26 GENERATED TOOL DOCS invariant (docs from registered tool table), Pluggable algorithm registry (algo_provenance-tracked edge computation), ArtifactRef (artifact_id, branch) foundation key, Measurably-beat-Grep search target (token-cost-per-useful-result), §6.12 Heuristic check pipeline (explainable graph checks: dead-code, leak-pairing, source→sink), §1.1.17 Concurrent-by-construction invariant, 7-layer configuration cascade (L0 compile-time → L6 per-spawn tuple), Debrief — deterministic token-aware graph pull (never a verdict) (+22 more)

### Community 4 - "bage Parsing & Region Anchors"
Cohesion: 0.08
Nodes (29): bage v0.7.0 API Consumption Digest, Lang::for_path TOTAL with lossless Text fallback (21 variants), bage inspect outline Blocks with region_hash (empty for data grammars; edges are Hylla's to build), bage ParserPort: parse / parse_incremental / changed_ranges over 20 grammars, bage region-anchor xxHash64 %016x contract + normalization + parity vectors, bage resolve/check_drift: Exact/Shifted/Conflict/Ambiguous + Valid/WhitespaceOnly/Real, bage Session/Editor two-phase edit (prepare WAL / atomic commit / rollback / recover), bage git dependency pin (hylla-io/bage, tree-sitter 0.26.10) (+21 more)

### Community 5 - "Governance & Merge Gates"
Cohesion: 0.19
Nodes (23): Proof ∥ falsification adversarial review pair, AGENTS.md — Agent Harness Guidance, Reusable storage contract test suite (adapter parity by construction), §1.1.24 AGENT-DRIVEN ENRICHMENT default write path invariant, 70% coverage floor (hard failure), CLAUDE.md — Project Constitution (Rust rewrite), Git is orchestrator-only (hard rule), Always-latest-stable dependency policy (+15 more)

### Community 6 - "Legacy GDD Design Notes"
Cohesion: 0.11
Nodes (19): Polyglot + GDD Design Notes, Algorithm registry pluggability: algo_provenance name@semver, per-domain algorithms, trust-tier filtering, Hybrid concept registry: deterministic slug + alias table + optional external-ontology refs, Content-duplication invariant: child text also remains in parent content, Three GDD file-write modes (read-only-graph / shadow-metadata / hylla-applied deferred), LSP shipping tiers A/B/C (distribution-bundled / fetcher-installed / system fallback), Hard invariant: Hylla never runs tests, Stable-slug-on-first-encounter + section-rename alias edges (+11 more)

### Community 7 - "Release & Desktop Packaging"
Cohesion: 0.19
Nodes (15): Tauri v2 + SolidJS + TypeScript frontend (no stil), docs/RUST_REWRITE_LESSONS.md — Locked Decisions + Experience Report, cargo-dist CLI release builder, Per-platform pdfium native library bundling, tauri-apps/tauri-action desktop bundler, Release Workflow (release.yml), bage — Rust tree-sitter parsing crate (hylla-io/bage), Lossless ingestion (content-addressed bytes + per-page renders) (+7 more)

### Community 8 - "MCP Tool Surface"
Cohesion: 0.17
Nodes (12): rmcp 2.1.0 official Rust MCP SDK pin, Legacy MCP Tool Reference (HTTP era), Legacy hylla.search hybrid keyword+vector tool family with dedupe metadata, Legacy hylla.ingest async task model (task record + progress stream), Legacy Streamable HTTP transport + hylla.task.progress notifications, Tool registry with per-spawn dynamic schema generation (1.1.7), Graphify-parity analytics tier: graph_path, graph_stats, hotspots, concept_groups, mcp-surface subsystem verdict (write side KEEP; read side search-first CHANGE) (+4 more)

### Community 9 - "xtask Gate Runner"
Cohesion: 0.48
Nodes (11): FnOnce, Result, ci(), coverage(), fmt(), have_cargo_subcommand(), lint(), main() (+3 more)

### Community 10 - "MCP Server Config"
Cohesion: 0.20
Nodes (9): HYLLA_DEBRIEFS_DIR, HYLLA_DGRAPH_ENDPOINT, HYLLA_EMBED_BASE_URL, HYLLA_EMBED_MODEL, HYLLA_EMBED_THRESHOLD, /Users/evanschultz/Documents/Code/hylla/hylla/main/bin/hylla, uv, graphify (+1 more)

### Community 11 - "CI Tiers"
Cohesion: 0.22
Nodes (9): docs/DEPENDENCIES.md — Verified Dependency Pins, cargo-llvm-cov coverage tool, cargo-nextest test runner, DGraph standalone v25.3.5 container, CI Fast Tier (Docker-free fmt/clippy/test/coverage), CI Integration Tier (opt-in real DGraph), CI Workflow (ci.yml), flyta embedded storage adapter (Graph+Keyword+Vector+GraphRAG on Turso) (+1 more)

### Community 12 - "Concept Groups & Slug Registry"
Cohesion: 0.40
Nodes (5): Concept/category nodes (slug, external_refs, domain, aliases, provenance), Persistent slug registry — stable-slug-on-first-encounter + rename alias edges, Cross-graph concept join — ONE physical concept node per slug at corpus scope, Docs ↔ code edges (documents/documented-by/cites/implements) + LLM concept extraction, §6.9 Hierarchical-ID generation (ta-inspired, artifact/file/section-slug-chain)

## Ambiguous Edges - Review These
- `flyta embedded storage adapter (Graph+Keyword+Vector+GraphRAG on Turso)` → `§1.1.13 No SQLite anywhere invariant (Go-era; superseded tension with turso adapter)`  [AMBIGUOUS]
  SPEC.md · relation: conceptually_related_to

## Knowledge Gaps
- **64 isolated node(s):** `post-create.sh script`, `PATH`, `/Users/evanschultz/Documents/Code/hylla/hylla/main/bin/hylla`, `HYLLA_DGRAPH_ENDPOINT`, `HYLLA_DEBRIEFS_DIR` (+59 more)
  These have ≤1 connection - possible missing edges or undocumented components.
- **1 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **What is the exact relationship between `flyta embedded storage adapter (Graph+Keyword+Vector+GraphRAG on Turso)` and `§1.1.13 No SQLite anywhere invariant (Go-era; superseded tension with turso adapter)`?**
  _Edge tagged AMBIGUOUS (relation: conceptually_related_to) - confidence is low._
- **Why does `docs/RUST_REWRITE_EVALUATION.md` connect `Rust Builder & QA Personas` to `MCP Tool Surface`, `Dependency Rulings & Storage Pins`, `bage Parsing & Region Anchors`, `Legacy GDD Design Notes`?**
  _High betweenness centrality (0.252) - this node is a cross-community bridge._
- **Why does `ta-rs-planning Agent Persona` connect `Rust Builder & QA Personas` to `FE & Closeout Personas`, `Dependency Rulings & Storage Pins`?**
  _High betweenness centrality (0.112) - this node is a cross-community bridge._
- **Why does `docs/RUST_REWRITE_LESSONS.md` connect `Rust Builder & QA Personas` to `MCP Tool Surface`, `Dependency Rulings & Storage Pins`, `bage Parsing & Region Anchors`, `Legacy GDD Design Notes`?**
  _High betweenness centrality (0.101) - this node is a cross-community bridge._
- **What connects `post-create.sh script`, `PATH`, `/Users/evanschultz/Documents/Code/hylla/hylla/main/bin/hylla` to the rest of the system?**
  _70 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `Rust Builder & QA Personas` be split into smaller, more focused modules?**
  _Cohesion score 0.055904961565338925 - nodes in this community are weakly interconnected._
- **Should `Dependency Rulings & Storage Pins` be split into smaller, more focused modules?**
  _Cohesion score 0.0553306342780027 - nodes in this community are weakly interconnected._