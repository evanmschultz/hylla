# Doc linking plan (DL-476, DL-479, DL-484, DL-485, DL-493)

**APPROVED FOR BUILD — remaining oracle completeness is enforced per lane by each lane's independent check (orchestrator ruling, revision 10).**

Plan for building all of doc linking, and the doc drift check, as lanes. Each lane has one seam,
one oracle, and one named mutation that turns the oracle red.
It is grounded in the tree at `3b7e8852b`. A `file:line` below is a hint to re-derive (HYLLA §12),
not a fact.
Since revision 7's grounding (`0640b4405`) the code that changed is board, card and phone-link code
(`git diff --stat 0640b4405..HEAD -- crates SPEC.md HYLLA.md Cargo.toml`: `hylla-fe-api` work board,
`hylla-mcp` `card.rs` and `board_channel.rs`, `hylla-work` `head.rs`, `hylla-settings` phone link).
None of it is cited below.
Revision 12: DL-493 is built in. The link judge and the drift check may batch several pairs per
request, the way summaries do: each pair keeps its own fenced context and gets its own result, and
a bad item fails only itself. The shipped OpenRouter provider allow-list is US-hosted providers only.
Revision 11: the developer's answers DL-484 and DL-485 are built in. Doc → code links, LLM doc → doc
links and the drift check are built together; only switching the LLM pass ON waits (graphify parity
plus his approval). An ingest with no spend cap is refused. A removed doc closes its windows and
its drift records' windows; nothing is deleted. Q3-Q12 are answered (Q9 by DL-485 item 2).
Revision 10: the last three settings get reader oracles (`initialization_options`, `workspace_symbol_cap`
in L5a; graph reads for the drift-check model in R-L8); L5d's call-scope reader cases move to L7a;
F24 is RULED (a). Approved for build.
Revision 9: a scope is proved where the setting is READ, not only where it is set (2e, L5a, L5d).
S-SC and R-AP are owned by the DL-483 board card and land before L5a; F20 is RULED. L2d owns a
check that no byte embeds twice across a section and its sub-sections (DL-377).
Revision 8: two orchestrator rulings. B1: `doc.File` is a container that embeds only its summary,
and Markdown bytes outside every heading section get their own untitled section node (lanes L2c,
L2d). B2: every setting this plan adds has DL-483's scopes, and every change to it requested over
MCP waits for the user's approval in the app (2e).
Revision 6: the fifth review's four blocking findings are fixed, one orchestrator ruling is
recorded (target without a locator, F16), and DL-480 is built in.
Revision 7: Markdown bytes outside every section now count toward `doc.File`'s own-change hash
(new lane L2c); L8b's manifest declares a model per kind of work; the MCP-approval fork is RULED;
section 9 lists what differs from the board card. The changelog is at the end.

**Rulings it builds on**
- DL-476: deterministic links and the LLM pass; doc to code and doc to doc; every doc format in a repo; tied to concepts; benchmarked against graphify.
- DL-479: a code change runs a **drift check** on every linked doc. A matching doc is re-summarised only if its summary went stale; a drifted doc is flagged with the change named, never rewritten, and listed in the ingest report. Doc-to-doc checks are opt-in. Supersedes DL-475 item 2.
- DL-475 item 1: LLM doc-to-doc links are `Inferred` and switchable per project. Item 2 is superseded by DL-479. **Item 3 ("built only after the doc-link benchmark") is superseded by DL-485 item 2.**
- DL-484 (answers Q3, Q4, Q5, Q7, Q12):
  - item 1: an out-of-repo link is kept as data on the doc node; a standard-library or third-party target carries the id Hylla would mint ingesting it, taken from the language server;
  - item 2: after the benchmark, a full report with all numbers; then he reads every prompt as its template before it ships;
  - item 3: the LLM link pass turns ON by default, with his approval, once it is at parity with graphify;
  - item 4: test fixtures are their own repos, one per MVP language plus a mixed one, several commits each, proving windows and incremental re-ingest before dogfood;
  - item 5: community weight is separate from a found connection's weight; LLM-found links may weigh 0 for communities.
- DL-485 (answers Q6, Q8, Q10, Q11):
  - item 1: the orchestrator's agents propose and grade the answer key; he spot-checks; fixtures are small and fast, including docs-only and PDF fixtures;
  - item 2: doc → code links, LLM doc → doc links and the drift checker are built together; only switching the LLM pass ON waits (DL-484 item 3);
  - item 3: an ingest with no declared spend cap is refused before it starts; a hit cap raised with his approval finishes without redoing completed work;
  - item 4: a removal deletes nothing; a removed doc's node and edges close their window at the removing version, git hash and snapshot; an open drift record closes with them and stays in history;
  - item 5: re-ingest is always incremental; history is never thrown away.
- DL-478: summaries, concept work AND doc-link edge work run on the direct OpenAI-compatible route, with Hylla's graph tools in-process; no other tool by default; proof is "each kind of work run at least twice through the developer's OpenRouter key" (item 5).
- DL-480 (the direct route's rules, answering DL-478's questions):
  - item 1: a summary model gets ONLY the submit tool; reading other nodes is for concept and doc-link work only;
  - item 2: the route's tools are Hylla's own, called in-process; not the lagom-gated MCP server unless that is measured trivial and better, and reported before it is chosen; MVP flexibility is prompts and on/off settings;
  - item 3: full request and response bodies go to audit.db, compacted after a declared age (default 7 days) and deleted after a second (default 30 days);
  - item 4: a shipped route carries no model until the user chooses one;
  - item 5: a route change, or a different run, requested over MCP needs the user's approval in the app first;
  - item 6: every approval prompt in Hylla follows ONE pattern: approve, or deny with details that go back to the calling agent;
  - item 7: **a declared spend cap is required per ingest**; at the cap the user is prompted to raise it and finish the run; nothing completed is lost, and enrichment resumes where it stopped.
- DL-483: every setting can be set globally, per project, or temporarily (for a stated period, then it reverts by itself), with the same power in the app and over MCP; **any setting change requested over MCP prompts the user, who approves or denies**, a denial's details going back to the caller. The one exception is the board channel shape (DL-482); this plan adds no such setting.
- DL-481: work starts the moment it is ready; no waves; nothing waits for the slowest sibling (item 3).
- DL-493: summary requests batch several ready nodes per request, sized by a declared budget; each node keeps its own fenced context and its own result; a bad result fails only that node, which is retried (item 2). Shipped defaults route OpenRouter only to US-based providers hosting on US servers; the allow-list is a user setting (item 3). This plan applies the same batching to judge and drift requests (2b, 2d).
- DL-377: a container embeds ONLY its summary, never its content; before its summary it embeds nothing (item 1). Broken if the same bytes are embedded at two levels. DL-348 item 6: non-code embeds content plus summary. HYLLA §1: "No eligible byte may be absent from every node."
- DL-390: every setting in settings.db, no TOML. DL-423 item 5: he reviews every shipped prompt. DL-471: every question put to him is explained.
- DL-360 items 2, 4, 5, 6 · DL-356 · DL-261 · DL-245 · DL-402 (item 4 refined by DL-403 item 7) · DL-348 items 1, 2, 3, 6, 9, 11 · DL-357 · DL-384 items 3, 4 · DL-423 item 4 · DL-421 item 4 · DL-474 · DL-431.
- SPEC INV-063 (now names the DL-479 drift check, `SPEC.md:181`), INV-064, INV-080, INV-094, INV-116, INV-121, INV-122, INV-125, INV-126, INV-127, INV-141, DES-115.
- DL-217: two ids on every node and edge, a path id plus a per-version UUID. Not built: `nodes` has no UUID column today (`hylla-storage-sqlite/src/schema.rs:144-166`; a version is keyed by `version_start`, `:153`).

**Answered since revision 3**
- Q1 ("does a code change re-summarise the docs about it?", card `c98dca80`) is superseded by DL-479 (card `edee35e4`, answered yes). Section 4 builds his answer.
- Q2 (doc-to-doc sure links) is answered by DL-479 item 2: the same check, only when the user turns it on.
- Q3, Q4, Q5, Q7, Q12: DL-484 (card `c698d68e`). Q6, Q8, Q10, Q11: DL-485 (card `defbfc5f`). Section 9 records each answer.
- **Q9 is answered by DL-485 item 2:** the drift checker is built with the links, so no gap; owed-and-reported (a) stays as the safety net.

**The direct route is DL-478's plan, not this one**
- The board card "Direct API route (DL-478)" (`4ed80513`) holds a 9-lane plan: R-L1 client tools, R-L2 `api` route kind, R-L3 thresholds into settings.db, R-L4 `model_calls` audit, R-L5 the model loop (`ApiSpawner`), R-L6 shipped routes, R-L7 app view, **R-L8 the doc-link judge on this route**, R-L9 proof runs.
- This plan builds NO route code. In this file that plan's lanes are written **R-L1 … R-L9**.
- **RULED by the orchestrator:** R-L8 carries the drift-check feed too, beside the doc-link judge (section 8).
- **RULED by the orchestrator:** the DL-478 plan owns the declared ingest spend. This plan's former L5e moves there; here it is a dependency, written **R-SP** until that plan names its lane (section 8). DL-480 item 7 now makes that cap required per ingest, with raise-and-resume at the cap.
- The in-app approval of an MCP request (DL-480 items 5, 6; DL-483 item 3) is ONE shared component, written **R-AP** here. Every setter in this plan goes through it; no lane here builds its own prompt or pending store (2e). L5a and L5d need it.
- **The three setting scopes of DL-483 item 2** (global, per project, temporary with its self-revert) are one shared settings mechanism, written **S-SC** here: the one scope resolver, temporary overrides, and R-AP. No lane here builds its own scope, expiry or resolver. L5a and L5d need it.
- **RULED by the orchestrator (revision 9): S-SC, with R-AP, is owned by the board card "Build DL-483: every setting gets global / per-project / temporary scopes…" (`3836e5c2`), and lands before L5a.** Not read: `hylla_card_get` on `3836e5c2` was refused ("this serve is not pinned to a card"; DL-455, reported, not worked around).

---

## 0. What exists today (measured)

| Fact | Where |
|---|---|
| Markdown builds `doc.File` + nested `doc.Section` nodes, `contains` and `renamed-to` edges only. No link edges. | `crates/hylla-ingest/src/builder/doc.rs:78-87`, `:440-471` |
| A renamed section KEEPS its prior slug in its id; the section node's `name` holds the CURRENT title. | `doc.rs:192-195`, `:235`, `:426` |
| bage parses Markdown with the BLOCK grammar only. Heading text is an opaque `inline` node, so link destinations and code spans are not in the tree. | bage v0.14.0 (`Cargo.toml:52`, locked `dead6142a`) `src/parser.rs:313-321`; `doc.rs:354-361` |
| The pinned `tree-sitter-md` 0.5.3 has two grammars. BLOCK: `link_reference_definition`, `link_label`, `link_destination`. INLINE: `inline_link`, `full_reference_link`, `collapsed_reference_link`, `shortcut_link`, `uri_autolink`, `email_autolink`, `code_span`, `image`. | `tree-sitter-md-0.5.3/tree-sitter-markdown{,-inline}/src/node-types.json` |
| bage pins `tree-sitter-md = "0.5.3"`: a caret RANGE, not a pin (DL-357). A bage fix. | bage `Cargo.toml:26` |
| bage's language names are CANONICAL only: `Lang::from_name` matches `rust`, `go`, `python`, `typescript`, `tsx`, `javascript` exactly. No alias (`rs`, `py`, `ts`, `js`, `golang`). | bage `src/parser.rs:76-105` |
| bage's LSP client has `definition`, `implementation`, call and type hierarchy. It has NO `workspace/symbol`. It sends declared `initializationOptions`; it does not answer `workspace/configuration`. | bage `src/lsp.rs:2433`, `:3120` |
| Server definitions are declared data (seed `crates/hylla-settings/seed/lsp_servers.json` → settings.db). | `hylla-settings/src/lsp.rs:283-285` |
| `initialization_options` is a per-candidate member (`LspCandidate`, `#[serde(deny_unknown_fields)]`) with its own column since v29. **No seeded server sets one today.** | `lsp.rs:71-92`; `migrate.rs:1064-1074`; seed file (no key) |
| **How a changed shipped server declaration reaches an install** (`conffile_verdict`). A row WITH a seed record is replaced when its current hash equals the recorded `seeded_hash`. `previously_shipped` decides only for a row with NO recorded hash (no `shipped_seed_rows` row, or a NULL `seeded_hash`). An edited row is kept. | `hylla-settings/src/seed.rs:205-246` (record match `:240-243`; no-record path `:221-231`); `lsp.rs:489-528`; `migrate.rs:924-940` (v23 record table) |
| `go` and `rust` have `previously_shipped` entries; `javascript`, `typescript`, `tsx`, `python` have none. | seed file |
| MVP servers in the seed: `rust-analyzer`, `gopls`, `basedpyright-langserver` then `pyright-langserver`, `tsc --lsp --stdio` (TypeScript 7) for `javascript`, `typescript`, `tsx`. | seed file |
| A code file has a holder node `file.Source`, summarised (prompt key `code.file`). | `builder/code.rs:757-794`, `:1133`; `hylla-config/src/prompts.rs:78` |
| `doc.File` ids and `file.Source` ids share one derivation: artifact plus root-relative path. | `doc.rs:162-164`; `code.rs:1133-1135` |
| **A `file.Source` holder carries a WHOLE-FILE locator**, so its `region_hash` covers every byte of its file. | `code.rs:764-766`, `:783` |
| **Markdown bytes outside every heading section are in no `doc.Section`.** tree-sitter-md wraps preamble text (before the first heading) and a file with no headings in a synthetic section with no heading; the builder mints nothing for it and recurses under the same parent. | `doc.rs:315-324`, `:341` |
| **So those bytes are in no node's own-change hash.** The ingest-built `doc.File` has `locator: None` and `content: None`, so its fingerprint is kind and name only. The builder already computes the whole file's `file_raw_hash` and `file_norm_hash`, but stores them only on the sections' locators; a file with no headings has none. | `doc.rs:155-158`, `:223-224`, `:381-382` |
| **GDD already mints `doc.File` with a whole-file locator** (create leg). Ingest does not. | `hylla-mcp/src/tools/gdd.rs:2861`, `:2917`, `:2924`, `:6204-6210` |
| GDD's `doc.File` `region_hash` is bage's edit result (`new_region_hash`); ingest's section hash is `bage::region::hash_region`. Whether the two agree on one whole file is not measured. | `gdd.rs:6257-6270`; `doc.rs:211-213` |
| **No declared unit rule covers a `doc.*` kind.** The embedding plan routes only `file.Source` and `code.*` kinds to a language's declaration. Every other kind falls to structural eligibility: a node with a non-empty locator span embeds its content. | `ingest/src/embedding.rs:1162-1173`, `:1265-1280`; `hylla-model/src/node.rs:584-600` |
| The seeded `markdown` declaration names `file.Source` a unit. The Markdown builder never mints `file.Source`: it plans `doc.File`, plus `doc.Section` only when the file has a heading. | `hylla-settings/seed/unit_kind_rules.json:190-205`; `ingest/src/plan.rs:375-384`; `doc.rs:247-262` |
| **So a `doc.File` given a whole-file locator becomes content-eligible**: its whole file would embed beside its sections. That is DL-377's duplicate. GDD's create leg already mints such a `doc.File`; whether it reaches the embedding path today is not measured. | rows above |
| A new `(language, kind)` row in the unit-rule seed reaches every install: the seeder inserts rows never seeded before and keeps rows the user edited or removed. | `hylla-settings/src/unit_rules.rs:588-596` |
| A node with an empty `name` is refused at validation. | `hylla-model/src/node.rs:612-616` |
| **No in-app approval of an MCP setting change was found**, and no temporary setting scope. `rg -l -i "approval\|approve" crates/hylla-mcp/src crates/hylla-settings/src` → no file. The approval UI in `app/src` is terax's AI tool approval (`AiToolApproval.tsx`), not read. The `expires_at` hits in `hylla-settings/src` are enrichment-claim leases. These are searches, not proven absences (HYLLA §12). | `app/src/modules/ai/components/AiToolApproval.tsx`; `hylla-settings/src/enrich_claim.rs:81` |
| An out-of-graph target already has a typed home: `NodeCore.external_calls: Vec<ExternalCall>`. There is no metadata bag on `NodeCore`. | `hylla-model/src/node.rs:407-463` |
| **`external_calls` is its own corpus column**, `nodes.external_calls_json TEXT`, added by an additive migration. A NULL reads back as an empty list. Every SELECT and the upsert name it. | `hylla-storage-sqlite/src/schema.rs:162`, `:451`, `:700-709`; `reads.rs:50`, `:1276`, `:1300-1303`, `:3311-3315`; `apply.rs:2786-2797`, `:4246-4293` |
| Corpus side tables already exist beside `nodes`/`edges`: `activation`, `external_facts`, `doi_nodes`. | `schema.rs:217`, `:229`, `:240` |
| `relation_kind` is allowed ONLY on family `depends_on`, and required there. Every verb is therefore a `depends_on` edge. | `hylla-model/src/edge.rs:83-100`, `:428-431` |
| PDF builds `doc.Doc → doc.Page → doc.Chunk`. Nothing reads links or bookmarks. | `builder/docload.rs`, `builder/chunk.rs`; `crates/hylla-doc/src` |
| The pinned `pdfium-render` 0.9.4 exposes `page.links()`, `link.action()`, `document.bookmarks()`. Checked by signature only, not run. | `pdf/document/page.rs:413`, `pdf/link.rs:51`, `pdf/document.rs:260` |
| Doc formats with a route: Markdown (bage), PDF (DocLoader), opt-in plain text, `.jsonl`. EPUB has none. | `ingest/src/router.rs:18`, `:67-104` |
| `is_dependency_ordering` checks family + verb, never tier. Its TWO production readers: the enrich frontier and ingest carry-over. | `edge.rs:371-377`, `:408-414`; `enrich/src/handlers/context.rs:141`; `ingest/src/carryover.rs:61` |
| **Carry-over invalidates a summary when the node's own fingerprint changed OR anything it depends on changed**, walking `contains` plus every ordering edge, up to the artifact. A verb in `DEPENDENCY_VERBS` would therefore invalidate a doc's summary on every code change, before any check could run. | `carryover.rs:39-102` |
| **`content_fingerprint` is NOT a node's own change.** It folds in kind, name, content and the locator's `file_path`, `region_hash`, `file_raw_hash`, `file_norm_hash`, `start_byte` and `end_byte`. So any edit anywhere in a file, or a shift of byte offsets, drifts every node in that file. Carry-over says so. | `hylla-model/src/node.rs:60-110` (locator fold `:97-102`); `carryover.rs:8-9` |
| **`Locator.region_hash` is the node's own bytes**: "per-node normalized content fingerprint" over its span only, computed by `bage::region::hash_region`. A sibling's edit leaves it unchanged. A container's span holds its children, so a child's edit changes the container's hash; a `file.Source` holder spans its whole file. | `hylla-model/src/locator.rs:111-113`; `ingest/src/parser.rs:24`, `:444-454`, `:676-677` |
| A node's version is keyed by `version_start`; no per-version UUID exists yet (DL-217 unbuilt). | `schema.rs:144-166` (`:153`) |
| **Every re-ingest opens EVERY node at the new snapshot**, changed or not, and `apply_node` closes the identity's prior open window every time. So "its old version closed" is true of every node on every re-ingest, and a new `version_start` says nothing about change. A carried summary rides onto the new generation. | `builder/code.rs:791`, `builder/doc.rs:389` (`SnapshotWindow::open(version)`); `hylla-storage-sqlite/src/apply.rs:4175-4209`; `carryover.rs:104-106` |
| **Doc nodes with no locator:** `doc.File` (Markdown), `doc.Doc` and `doc.Page` (PDF) carry `locator: None` AND `content: None`; `doc.Chunk` carries `locator: None` with content. `doc.Section` has a locator. With no locator, `content_fingerprint` folds only kind, name and content. | `builder/doc.rs:381-382`, `:427`; `builder/docload.rs:270-271`, `:293-294`; `builder/chunk.rs:116`; `node.rs:72-80`, `:104` |
| `communities.rs:299` and `refutation.rs:384-389` read `DEPENDENCY_VERBS` only inside `#[cfg(test)]` modules. | same files |
| Every production dependency edge is minted `Extracted` (all six LSP passes). Production `Inferred` mints are `renamed-to`, SARIF `flags` and concept edges. | `ingest/src/lsp/{calls,imports,implements,re_exports,bodies,symbols}.rs` |
| GDD mode-2 `add_edge` defaults a missing tier to `Inferred`, and ACCEPTS `EXTRACTED` from the agent. | `hylla-mcp/src/tools/gdd.rs:1518-1531`, `:3468` |
| **Edge test helpers named `import_edge`/`imports_edge` live in eight places across six crates.** Two build `Inferred` dependency edges: `hylla-enrich/src/handlers/ready.rs:283` (tier `:292`) and `hylla-mcp/src/tools/enrich.rs:2586` (tier `:2595`). The rest are `Extracted`: `hylla-skill/src/lib.rs:434` (via `edge_opened_at`, tier `:460`), `hylla-mcp/src/tools/skill.rs:1134` (via `imports_edge_at`, tier `:1179`), `hylla-search/src/imports.rs:302`, `hylla-enrich/src/handlers/context.rs:689`, `hylla-cli/src/cmd/skill.rs:420`; `hylla-ingest/src/lsp/imports.rs:403` is production. 19 files under `crates/` name `ConfidenceTier::Inferred`. | `rg -n "fn imports?_edge"`; `rg -c "ConfidenceTier::Inferred" crates/` |
| Re-ingest closes a re-stated node's OUTBOUND edges only for kinds in `INGEST_OWNED_OUTBOUND_KINDS`, keyed on `(family, verb)`. A byte-identical mirror lives in the test-support self-test. | `hylla-storage-sqlite/src/apply.rs:2501`; `hylla-test-support/tests/self_test.rs:688-718` |
| Community detection weights every edge label from a shipped definition and FAILS LOUD on an unweighted label. Weights are per label, never per tier. Six labels already weigh 0.0: `renamed-to`, `expresses`, `alias-of`, `analogous-to`, `analogous-to-candidate`, `flags`. | `hylla-search/definitions/community_edge_weights.json:17-22`; `analytics/community_projection.rs:78-80` |
| Seeding a shipped workflow that names a prompt no shipped template supplies fails loud (`UnseededPrompt`). | `hylla-workflow/src/defaults.rs:153-161` |
| `mark_refuted` raises `review_due` AND clamps reached dependants' `veracity` down; its walk follows INCOMING declared verbs only. | `ingest/src/refutation.rs:159-240`, `:254-324` |
| Cycles already batch as one SCC unit for summaries. | `hylla-enrich/src/plan.rs:7-38`, `src/scc.rs` |
| Concept verdict queue: prefilter writes a scored candidate edge; a spawned agent writes one verdict per pair; rejects are kept. | `hylla-concept/src/handlers/verdict.rs:1-14`, `:35-62` |
| The same flow as a shipped workflow with a `for_each` feed and a reported budget cut (`pairs_cut`). | `hylla-workflow/definitions/workflows/concepts.json`; `hylla-mcp/src/tools/concept_flow.rs:88-91` |
| `doc.File` and `doc.Doc` are already concept-extract containers. | `hylla-enrich/src/policy.rs:209-219` |
| `top_k_in` has a scope and a mode, NO kind filter. Each hit carries its node's `kind`. Vector search is exact by default (HYLLA §1 foundation item 8). | `hylla-storage/src/traits.rs:2728-2766` |
| The ingest report type. | `hylla-ingest/src/report.rs:1345` (`IngestReport`) |
| **No declared ingest spend exists.** `spend` appears in `hylla-ingest` only in comments ("re-spends", "spends no tokens"); no spend-limit name exists anywhere in `crates`, `xtask` or `app/src-tauri/src`. The one token budget is the embedding batch budget (`content_runtime.rs:144`), not money. DL-479 item 5 needs one; R-SP builds it. | `rg -n -i -w "spend\|spends\|spending\|budget" crates/hylla-ingest/src crates/hylla-workflow/src/def.rs` (whole words, so `suspend` cannot match); `rg -l -i "spend_limit\|max_spend\|spend_cap\|cost_limit\|max_cost\|declared spend" crates xtask app/src-tauri/src` → no file |
| Head-to-head harness: projects each system's ANSWERS to repo-relative files and scores them against a question key (`queries`, `qrels`). The Hylla arms call `hylla_search` in keyword and vector mode. It scores no edge set. | `hylla-bench/src/headtohead.rs:1-6`; `headtohead/exec.rs:700-769` |
| The harness hands Hylla its embedding route as a TOML file it writes (`hylla.toml`, `--config`). | `headtohead/exec.rs:82-84`, `:489-534` |
| **The CLI still loads a `--config` TOML file as a settings layer**, above settings.db rows and env. DL-390 broken-if: "any Hylla host reading a setting from a TOML or other config file". A conformance defect. | `hylla-cli/src/cmd/common.rs:180-196` (`push_operator_overrides`, `Layer::from_file` at `:192`) |
| `sweep.rs` sweeps FUSION weights. It sweeps no judge threshold. | `hylla-bench/src/sweep.rs:1-12` |
| **Hylla's head-to-head has never produced a score.** The three recorded runs blocked both Hylla arms for THREE DIFFERENT reasons (below). | `docs/evidence/benchmarks/graphify-h2h/runs/2026-09-19-*/` at commit 54510fe6e |
| graphify's graph is UNDIRECTED (`"directed": false`). Every node and every edge carries a `source_file`. | `graphify-out/graph.json` |

**Why each recorded head-to-head run blocked** (read from each run's bytes):

| Run | Hylla arms blocked because | Source |
|---|---|---|
| `2026-09-19-39972155` | "no embedding route declared: pass --hylla-embed-config <toml> …" — Hylla never ran | `results.json:587`, `:594` |
| `2026-09-19-8b3fb8ce` | ingest ran and failed validation: "changeset node invalid: node name must not be empty" | `raw/hylla/ingest.stdout:3` |
| `2026-09-19-c4b3091f` | language server: `typescript-language-server` did not complete `initialize` ("Could not find a valid TypeScript installation") | `raw/hylla/ingest.stdout:3` |

- Only one of three was a language server, and it was `typescript-language-server`, which today's seed no longer ships (`tsc --lsp`).
- So none of the three says what blocks Hylla on current main. Only a fresh run does (L8z).

**This repo, measured by the first pass** (104 tracked `.md` files outside the archive folder, deleted under DL-540; not re-measured):
- 37 relative Markdown links: 4 doc-to-doc, 14 to other existing paths, 19 that resolve to nothing.
- One link cycle: `docs/BOARD_CHANNEL.md` ↔ `docs/BOARD_SETUP.md`.
- 2,650 code spans that are a code-file path; 917 exist from the repo root.
- 1,681 code spans shaped like an identifier (`a::b`, `Name`, `fn()`).
- So here, code spans are the main way docs point at code. Markdown links are rare.
- graphify's current graph: 250 `md → code` edges, all `references INFERRED`; 3 `md → md references EXTRACTED`. From an OLD LLM extraction. NOT a baseline.

**Found while reading, outside this plan** (for the orchestrator)
- `hylla_link_corpus` calls `ChatAnalogyJudge` over a `hylla_llm::ChatModel` in production (`hylla-mcp/src/tools/concepts.rs:1579`). The DL-478 card says it still takes TOML. R-L3's to fix.
- **DL-390 defect: the CLI's `--config` TOML layer** (`common.rs:180-196`). The h2h harness depends on it (`exec.rs:523-534`), so removing it and moving the harness onto settings.db rows land together. If L8z finds it a blocker, that blocker lane owns both.
- **Preamble and headless Markdown bytes are in no node** (section 0), against HYLLA §1's "no eligible byte may be absent from every node". **Closed by B1 (RULED, revision 8):** L2d mints an untitled section node for them.
- **A defect owned by L10: GDD's and ingest's `doc.File` differ in `name`.** GDD uses the final path component (`gdd.rs:6246-6251`), ingest the whole root-relative path (`doc.rs:380`). A name change is a drift trigger (2d), so a GDD-built and an ingest-built `doc.File` for one file would owe a check against each other. L10 fixes it to one name and tests it.
- **Also L10's to test:** whether GDD's whole-file `region_hash` (bage's `new_region_hash`, `gdd.rs:6267`) equals ingest's `hash_region` over the same bytes (L2c). If not, every GDD merge would read as an own-change of every linked `doc.File`.
- **Nested `doc.Section` spans overlap, by reading, not run.** A section's span holds its sub-sections (`doc.rs:281-286`). No language declares `doc.Section`, so it embeds when structurally eligible (`embedding.rs:1162-1172`), and structural eligibility embeds the EXACT locator-range bytes (`node.rs:575-578`, `:594-595`). So a sub-section's bytes may embed in its own vector and its parent's: DL-377's broken-if, "the same bytes embedded at two levels". **Owned by L2d (revision 9):** an oracle that no byte embeds twice across a section and its sub-sections, and a mutation. How a parent section stops embedding its children's bytes is F24, **RULED (a)**: a parent embeds only its own bytes.
- The DL-478 card said each node gets "the same pinned Hylla tool server a Claude Code agent gets"; DL-478 item 2 said "in-process". **DL-480 item 2 settles it: in-process**, not the lagom-gated MCP server unless measured trivial and better and reported first. The card text is R-L5's to align.

---

## 1. Deterministic links

**The rule for every one of them**
- One target, proved, or no edge (INV-064, DL-356).
- Every miss is counted and named in the ingest report: unresolved, ambiguous, out of artifact, cap reached, cap unknown.
- A target outside the artifact is kept as data on the node, never as a stub node (DL-261).
- Tier `Extracted`, confidence 1.0, `algo_provenance` names the pass and version.
- **Every ingest re-resolves every doc's links, changed or not** (L2b, L3). A doc whose bytes did not change can still point at code that moved or was renamed.
  - The target moved and is still exactly one node → the edge re-points: the old edge closes, a new one opens on the node at its new path id. **The old path id has no open node at the new snapshot, so a drift check is owed for that doc** (section 2d, F16), naming the move.
  - The target is gone or now ambiguous → no edge; the report names the doc, the link text and the reason. Its path id has no open node at the new snapshot, so a drift check is owed for that doc (section 2d).
  - "Closed" here never means "its old window closed": every re-ingest closes every node's old window (section 0). It means **the linked path id has no open node at the new snapshot**.

**Where an edge starts**
- From the narrowest `doc.Section` whose byte span holds the link.
- From the untitled section node (L2d) when the link sits before the first heading, or in a file with no headings. Never from `doc.File`.
- PDF: from the `doc.Page` the link sits on.

**Where an out-of-artifact target is stored**
- A typed field on `NodeCore`, `external_links: Vec<ExternalLink>`, built like `external_calls`.
- `ExternalLink`: the form (URL, path outside the artifact, DOI, **code outside the artifact**), the target text as written, the link's byte span, and **`as_ingested_id: Option<NodeId>`**.
- **`as_ingested_id` (DL-484 item 1, lane L3x):** for a standard-library or third-party code target, the id Hylla would mint if it ingested that package itself.
  - Taken from the language server's answer: its location gives the package root and the root-relative path; the symbol gives the name chain.
  - Built by the SAME id code the code builder uses (`hylla-model/src/ids.rs`: `NodeIdBuilder`, `escape_name_segment`), never a copy of it.
  - The `<artifact_id>@<branch>` prefix for a package is fork **F25** (section 8).
  - A URL, a path outside the artifact and a DOI carry none: no language server names them.
  - Why: cross-artifact and cross-repo mapping later becomes an exact id match, not a search.
- **Its own corpus column**, `nodes.external_links_json TEXT`, added by an additive migration like `external_calls_json` (`schema.rs:700-709`). A NULL column reads as an empty list. Every SELECT and the upsert that name `external_calls_json` name the new column too (section 0 row).
- Never a free-form metadata bag, never through `hylla_graph_edit_update_metadata`.
- Sorted and distinct, `#[serde(default, skip_serializing_if = "Vec::is_empty")]`.

### 1a. Markdown links

Source forms and where each comes from:
- Inline link and autolink: INLINE grammar (`inline_link`, `uri_autolink`).
- Reference links: both grammars. Definition = BLOCK `link_reference_definition`. Use = INLINE `full_reference_link`, `collapsed_reference_link`, `shortcut_link`. Labels match case-insensitively after whitespace folding (CommonMark 0.31.2, https://spec.commonmark.org/0.31.2/).
- Images are not links. `email_autolink` gives no edge.

| Destination | Lands on | Verb |
|---|---|---|
| `other.md` | that `doc.File` | `links-to` |
| `other.md#heading` | the one `doc.Section` whose anchor matches | `links-to` |
| `other.md#missing` | the `doc.File`; the anchor miss is reported | `links-to` |
| `src/lib.rs`, `../x/main.go` | that file's `file.Source` holder | `documents` |
| `src/lib.rs#L10-L20` | the `file.Source` holder (line ranges go stale; F4) | `documents` |
| a directory | its declared container, if one exists; else no edge, reported | `documents` |
| `http(s)://…`, a path outside the artifact | no edge; kept in `external_links` | — |

**Anchors come from the CURRENT heading text** (the section node's `name`), never from the id's slug. A renamed section keeps its OLD slug in its id.
The untitled section node (L2d) has no heading, so no anchor ever matches it.

**The resolution rule is a declared definition (fork F7).**
- CommonMark defines link syntax, not what a destination resolves to.
- Path and anchor rules are one RENDERER's convention. GitHub's: https://docs.github.com/en/get-started/writing-on-github/getting-started-with-writing-and-formatting-on-github/basic-writing-and-formatting-syntax#section-links
  - letters lower-cased; spaces to `-`; other punctuation removed; markup removed; a repeat gets `-1`, `-2`, … in document order.
- Obsidian, MkDocs and GitLab resolve differently (Obsidian: https://obsidian.md/help/links).
- Shipped default: paths relative to the doc's own directory, a leading `/` from the artifact root, GitHub anchors.
- Ships as a seeded rule set in settings.db, like `unit_kind_rules.json`. Type-checked and enforced; never a required user setting.

### 1b. Code names in docs (through the language server)

**What is a candidate (extraction rule)**
- A `code_span` whose whole text is one name: `Name`, `a::b`, `a.b`, `pkg.Name`, `name()`. A trailing `()` is dropped. Anything else in a span is not a candidate, and is counted.
- A fenced block whose info string maps to a language with a declared server:
  - parse it with that language's tree-sitter grammar (bage has all five MVP grammars);
  - take identifiers in REFERENCE positions only: a call target, a type name, a path expression, a field or method access;
  - drop names the block itself declares; drop identifiers inside an `ERROR` subtree, counted; dedupe per block.
- A fenced block with no info string, or one that maps to no language with a server: no candidates; counted per info string.
- Plain prose is never scanned.

**Info string → language is declared data (fork F19)**
- CommonMark: the info string's first word names the language, and the spec leaves the vocabulary open (0.31.2, "Fenced code blocks").
- bage's `Lang::from_name` knows canonical names only (section 0). Docs write `rs`, `py`, `ts`, `js`, `golang`, `sh` as often.
- So the map is a seeded rule set in settings.db (`fence_languages`), word → Hylla language key (the key `lsp_servers` uses), owned by L3s.
  - Seeded from GitHub Linguist's `aliases` for the five MVP languages, with its URL beside the seed: https://github.com/github-linguist/linguist/blob/main/lib/linguist/languages.yml
  - Plus each canonical bage name as an identity entry.
- Matching lower-cases the first word only. An unmapped word is counted and named in the report, never guessed.
- Nothing in code holds an alias.

**How it is asked**
- `workspace/symbol` with the name as written. A qualified span is sent AS the qualified query where the server answers one (rust-analyzer does); elsewhere a declared per-language rule derives the module or package from the file (section 8, "Ruled by the orchestrator (fixtures)", R1).
- A code span asks every server of this ingest. A fenced block asks only its language's server.
- Keep only results whose name, and container when the span has a qualifier, match EXACTLY, in the name format that server's definition declares (below). This filter is the exactness.
- Map each location to a node the way the existing LSP passes do (`ingest/src/lsp/symbols.rs`).
- Exactly one node → `documents`, `Extracted`. Zero or several → no edge, counted; several go to the LLM pass as candidates (2a).
- Runs inside ingest while the LSP sessions are alive (`ingest/src/pipeline.rs:2106-2243`).
- A code span that IS a path (`crates/x/src/y.rs`, optional `:N` or `:N-M`) resolves like a Markdown link to a file (F4).

**Server behaviour, from each server's own docs and source** (Context7 not reachable; unauthenticated here)

| Server | Default that breaks an exact lookup | What its declared definition must set |
|---|---|---|
| rust-analyzer | `workspace.symbol.search.kind` = `only_types` (functions missing); `scope` = `workspace`; `limit` = 128 (https://rust-analyzer.github.io/book/configuration.html) | `initialization_options`: `kind: all_symbols`, `scope: workspace`, a `limit`; `workspace_symbol_cap` = that same limit |
| gopls | `symbolScope` = `all` (dependencies too); `symbolMatcher` = `FastFuzzy`; **`symbolStyle` = `Dynamic`: "uses whichever qualifier results in the highest scoring match"**, so the returned name's form changes per query (https://go.dev/gopls/settings). Hard cap `const maxSymbols = 100`, not a setting (https://github.com/golang/tools/blob/master/gopls/internal/golang/workspace_symbol.go). | `initialization_options`: `symbolScope: workspace`, `symbolMatcher: CaseSensitive`, **`symbolStyle: Package`** (`pkg.Foo.Field`); `workspace_symbol_cap` = 100, with that URL beside it |
| basedpyright / pyright | Pattern match; user code only; no cap in pyright's provider (https://github.com/microsoft/pyright/blob/main/packages/pyright-internal/src/languageService/workspaceSymbolProvider.ts). basedpyright not checked. | `workspace_symbol_cap` = uncapped, only once L0b's probe agrees |
| `tsc --lsp` (TypeScript 7) | NOT CHECKED. | set from L0b's probe |

**Why `symbolStyle: Package`, not `Full`** (fork F13)
- `Dynamic` gives no fixed name format, so no exact compare is possible.
- `Package` returns `pkg.Name`, the form Go docs write. `Full` returns the import path (`path/to/pkg.Name`), which docs rarely write.

**The result cap is declared per server (fork F14)**
- A new member on each server candidate: `workspace_symbol_cap`, either a number or `uncapped`.
- Its value is DATA in the seed, with its source cited beside it. Nothing in code holds 100 or 128.
- A result count equal to the declared cap is UNDECIDABLE: the cut may have dropped the one true match. No edge; reported as `cap_reached` (INV-064, no silent caps).
- **A server whose cap is not declared is never assumed uncapped.** Every lookup on it returns no edge, reported as `cap_unknown`, with the server named.
- L0b's probe CHECKS each declared cap against the real server.

**How a changed shipped definition reaches an install** (`conffile_verdict`, `seed.rs:205-246`)
- An install WITH a seed record: its unedited row is replaced because the row's hash equals the recorded `seeded_hash` (`seed.rs:240-243`). No list is needed.
- An install with NO recorded hash (it predates the record, or its record holds NULL): the row is replaced only when its hash is in `previously_shipped` (`seed.rs:221-231`). Without that, it keeps the old body for ever, reported as `edited_kept`.
- So every language whose shipped body changes still gets its CURRENT body's hash added to `previously_shipped` in the same change, for the no-record installs.
  - `go`, `rust`: append to their existing list.
  - `javascript`, `typescript`, `tsx`, `python`: the list starts with the current body.
- The cap member needs a settings migration, as v29 did for `initialization_options` (`migrate.rs:1064-1074`).

Rules that follow:
- A name in a dependency never makes an edge: it is outside the artifact. It is NOT invisible: a qualified query reaches it (measured: rust-analyzer answers `itoa::Buffer` with exactly one result under workspace scope), and it becomes an `ExternalLink` (below; "Ruled by the orchestrator (fixtures)", section 8).
- **External lookup (DL-484 item 1, lane L3x):** a name with ZERO workspace matches is asked once more with dependency symbols in scope.
  - Exactly one exact match outside the artifact → an `ExternalLink` with its `as_ingested_id`; no edge.
  - Zero → unresolved; several → ambiguous; at the cap → `cap_reached`. Each counted and named, as today.
  - How each server is asked for dependency symbols (a second session with dependency scope, or a per-query form) is measured by L0b's probe and declared in the server definition, never in code.
- Server settings live only in the declared definitions, never in code.

### 1c. PDF in a repo

- Internal GoTo link → `links-to`, page to destination page.
- URI link to a repo-relative path → same resolver as 1a.
- Bookmarks are outline, not links. No edge here.
- Citations and bibliography → NOT deterministic (GROBID: 0.76-0.91 F1 for callout to reference, https://grobid.readthedocs.io/en/latest/Introduction/). LLM pass.
- A DOI is an exact identifier. It becomes `cites` only when an in-corpus node carries that DOI. None does today, so it goes to `external_links`.
- The hostile-PDF gate and the trust prompt are unchanged (`hylla-doc/src/gate.rs`, DL-420).

### 1d. Other doc formats

- Opt-in plain text and `.jsonl` carry no link syntax. LLM pass only, and the report says so.
- EPUB has no route today. When it gets one, its `href`s use the 1a resolver.

### 1e. Verbs

**Every new verb is family `depends_on`.** `relation_kind` is allowed only on that family (`edge.rs:83-100`).
**No new verb joins `DEPENDENCY_VERBS`.** That list drives carry-over invalidation (section 0), and DL-479 says a doc is re-summarised only after its check (section 4).

**Why the two tiers need different verbs**
- Re-ingest closes a re-stated node's outbound edges by `(family, verb)` only.
  - If an LLM link shared `documents` with a sure link, every re-ingest of the doc would CLOSE the LLM link.
  - If `documents` were left out of that list, a sure link removed from a doc would stay OPEN for ever.
- Community weights are per label. A sure link is a relation the artifact states (weight > 0). An LLM link is an overlay (0.0). One label cannot carry both.
- So the tier lives in the verb (fork F9).

| Verb | Family | From → to | Who mints | Re-ingest class | Community weight | First summary waits? | Drift-checked when the linked (non-doc) end changes |
|---|---|---|---|---|---|---|---|
| `documents` | `depends_on` | doc → code | ingest (1a, 1b) | IN | 1.0 | yes (F15, L11) | always |
| `links-to` | `depends_on` | doc → doc | ingest (1a, 1c) | IN | 1.0 | no | when doc→doc checks are on |
| `cites` | `depends_on` | doc → doc (DOI proved in corpus) | ingest (1c) | IN once an emitter exists | 1.0 (already) | no | when doc→doc checks are on |
| `judged-documents` | `depends_on` | doc → code | LLM judge | EXCLUDED | 0.0 | never | always; reported "inferred link" |
| `judged-links-to` | `depends_on` | doc → doc | LLM judge | EXCLUDED | 0.0 | never | when on; "inferred link" |
| `judged-cites` | `depends_on` | doc → doc | LLM judge | EXCLUDED | 0.0 | never | when on; "inferred link" |
| `realizes` | `depends_on` | code → doc | LLM judge | EXCLUDED | 0.0 | never | always: the DOC end is checked when the code end changes; "inferred link" |
| `doc-link-candidate` | `depends_on` | either | prefilter (2a) | EXCLUDED | 0.0 | never | never |

- Each verb is registered by the lane that FIRST EMITS it, in one change: the constant, its re-ingest class with its reason, the self-test mirror, its weight, and the community test guards.
- An agent may never mint `Extracted` on `documents`, `links-to` or `cites`: an agent proves no target (INV-064). L1b refuses it by verb name, before any lane registers the constants.
- An LLM link still closes when either END is evicted (`apply.rs` evicted-node probe).
- **RULED by the orchestrator:** DES-115's doc-side `implements` becomes `realizes` (already in this table). `implements` already means type → trait (`edge.rs:358-360`). A SPEC DES-115 edit is owed: the rename and the `judged-*` verbs (`SPEC.md:260-262`). The orchestrator writes it.
- `references` is not reused: it is a dependency verb.
- **DL-360 item 4 and the 0.0 weights: RULED by DL-484 item 5 (Q12).** Community-detection weight is separate from a found connection's weight, so LLM-found links weigh 0.0 for communities. Their connection weight is never zero (DL-360 item 4). The weights stay declared data in `community_edge_weights.json` (DL-402 item 4, DL-403 item 7).

---

## 2. The LLM pass

**What it is:** a judged design. Embeddings prefilter, then one pairwise verdict per candidate.
- It matches HYLLA §1's concept rule: prefilter plus verdict, never slug match (INV-122).
- LiSSA (ICSE 2025) is the published doc-to-code design with a separate judging step: retrieve top-k by embedding, then ask an LLM per pair.
  Paper: https://fuchss.org/assets/pdf/2025/icse-25.pdf · DOI 10.1109/ICSE55347.2025.00186 · replication package (MIT): https://github.com/ArDoCo/Replication-Package-ICSE25_LiSSA-Toward-Generic-Traceability-Link-Recovery-through-RAG
- Extract-per-chunk designs have no judging step: GraphRAG (https://arxiv.org/abs/2404.16130), LightRAG (https://arxiv.org/abs/2410.05779), graphify.

**What LiSSA measured on documentation to code** (§IV-F-2, Table VI; TransArC; Java; sentence → code file; GPT-4o mini; top-20 retrieval):
- Best configuration: chain-of-thought "Prompt 2", no code preprocessing.
- Three smaller projects: average F1 0.217, weighted average F1 0.249.
- With the two large projects: weighted average F1 0.081.
- Retrieval alone fails there: top-40 retrieval-only recall 0.027 (JabRef) and 0.061 (TEAMMATES).
- So: expect low precision, and expect retrieval, not judging, to cap recall on large repos. The benchmark scores retrieval alone as its own arm (5d).

### 2a. Candidates

Three sources, each recorded on the candidate:
1. **Embedding nearest neighbours.**
   - Per doc node: exact `top_k_in` over the SAME artifact.
   - Query with the node's content vector and its summary vector; union the hits.
   - `top_k_in` has no kind filter. Filter hits by `kind`.
   - **If fewer than k remain and the search returned a full k, ask ONCE more at the declared ceiling.** No growth factor: exact search scans every vector whatever k is (HYLLA §1 foundation item 8), so stepping k up in stages buys no saving and only adds calls. The shortfall at the ceiling is REPORTED per node.
   - Kept only at or above the per-model cosine threshold (INV-116).
2. **Shared concept.** Both ends' containers express the same exact concept sense (INV-121: by `NodeId`).
3. **Ambiguous LSP mentions** from 1b: the server proved several, so the judge picks.

Rules:
- Pairs already joined by an `Extracted` link are skipped. `contains` neighbours are skipped.
- The candidate is a `doc-link-candidate` edge carrying its scores and the embedding model. Never closed by a verdict.
- A declared total budget caps the queue. The cut is counted and reported, like `pairs_cut`.
- Same artifact only (DL-475 item 1; INV-127).
- Waits until every summary in the artifact is done (INV-125, beside DL-481 item 3).
  - **This is a real data dependency, not a wave.** Source 1 is an exact top-k over summary vectors. Run before every summary exists, it would silently miss every node whose summary vector is not yet written, and exact search must never silently under-return (HYLLA §1 foundation item 8). Source 2 needs concept extraction, which INV-125 orders after summaries.
  - **The developer's open Q3 on the fast-ingest plan** ("Should concept extraction start before the whole artifact is summarised?", per subtree, `docs/evidence/FAST_INGEST_PLAN_2026-10-04.md` at commit 54510fe6e, §5.3) may change INV-125. If it does, this wait is re-read against his answer, not kept by habit.
- **Doc-to-doc candidates are built beside doc-to-code ones (DL-485 item 2, superseding DL-475 item 3).** L5c waits for no benchmark lane. Only switching the pass ON by default waits: graphify parity and his approval (DL-484 item 3).

### 2b. Judging

- **Route (DL-478):** the direct OpenAI-compatible route, built by the DL-478 plan (R-L1, R-L2, R-L5). Running this judge on it is R-L8.
  - The model gets Hylla's own graph tools, called in-process (DL-480 item 2): read the pair's nodes, neighbours and summaries; submit one verdict. Nothing else by default (DL-478 items 2, 3). Reading other nodes is allowed here because this is doc-link work (DL-480 item 1); a summary model never gets it.
  - Not the lagom-gated MCP server, unless R-L5 measures it trivial and better and reports that before it is chosen (DL-480 item 2).
  - The Claude Code route stays available through the same feed and the same submit tool.
- Feed `hylla_doclink_ready`, context `hylla_doclink_context`, write `hylla_submit_doclink_verdict`. Tool docs generated (INV-141). Built here, in L6a.
- Prompt coordinates `{ group: workflow, node_type: doc_link, action: judge }`.
- Ceiling: read the pair's context; write ONE verdict for that pair.
- **Batching (DL-493, same rule as summaries):** one request may carry several ready pairs, sized by a declared judge batch budget.
  - Each pair is its own fenced ⟪HYLLA_DATA⟫ section with its candidate id, and gets its own structured verdict keyed by that id. A pair's verdict never uses another pair's content.
  - A missing, malformed or failed verdict fails only its pair: it stays owed and is retried. Every other verdict in the request is written at once.
  - The batched and one-pair modes are compared on D1 in L8b before the shipped budget is fixed; one pair stays a declarable budget of 1.
- The verdict is yes/no, a confidence 0-1 (DL-393 item 4), and one verb from 1e.
- **The draft prompt starts from LiSSA's chain-of-thought "Prompt 2"** (reason, then yes or no inside `<trace></trace>`), plus confidence and verb.
- **The draft and the workflow live ONLY in the benchmark declaration until his prompt review (DL-484 item 2, DL-423 item 5).**
  - The order: the benchmark runs; L8r gives him a full report with all numbers; then he reads every prompt as its template.
  - A shipped `doc-links.json` cannot exist without a shipped prompt body: seeding refuses it (`UnseededPrompt`).
  - So the shipped definition and its prompt land together, in L6c, after his read.
- Untrusted content is fenced ⟪HYLLA_DATA⟫; rendering fails loud without the fence.

### 2c. Tiers and provenance

| Outcome | Stored as |
|---|---|
| yes, confidence ≥ per-model judge threshold | the `judged-*` or `realizes` edge, `Inferred`, confidence = judge confidence |
| yes, below threshold | rejected, reason `BelowThreshold`, kept |
| no | rejected, reason `NotRelated`, kept |

- Rejects are kept: precision tuning needs the near misses.
- `algo_provenance`: route, judge model id, prompt version.
- A verdict node records candidate sources, scores, and shared concept senses.
- `Ambiguous` is not stored. INV-064: an undecidable case emits nothing and says so.
- A "no" verdict deletes nothing: the candidate stays, with its scores. DL-360 item 4's "never zero" binds the connection weight, and no lane here writes one. It does not bind community weights (DL-484 item 5; 1e).

### 2d. Drift checks (DL-479)

**What it is:** when a linked node changes, the doc on the other side is checked against the change, the way a docstring is checked against its function. A model answers one question per pair: does the doc still say what the code now does?

**What triggers a check** (fork F16)
- The linked end (1e table) changed in this ingest, compared with its open version at the base snapshot. One of:
  - **its own bytes changed**: `Locator.region_hash` differs (`locator.rs:111-113`);
  - **its name or path changed** (`name`, `locator.file_path`);
  - **it closed**: the linked path id has **no open node at the new snapshot** (removed, or moved or renamed to another path id; section 1).
- **A closed window is NOT a closure.** Every re-ingest opens every node at the new snapshot and `apply_node` closes the prior window every time (section 0: `builder/code.rs:791`, `builder/doc.rs:389`, `apply.rs:4175-4209`, `carryover.rs:104-106`). A trigger on "its old window closed", or on a new `version_start`, would owe a check on every linked doc on every re-ingest.
- **NOT `content_fingerprint`** for a located node. It folds in the whole file's hashes and the byte offsets (`node.rs:97-102`; `carryover.rs:8-9`). Any edit elsewhere in the file, even a blank line above, would drift it and owe a check on every doc linked into that file.
- What this means per target:
  - a function: only its own span; a sibling's edit in the same file owes nothing;
  - a container: its span holds its children, so a child's edit owes a check on a doc linked to the container;
  - a `file.Source` holder: its span is the whole file, so any edit to the file owes a check on a doc linked to the file.
- **A Markdown `doc.File` gets a whole-file locator (lane L2c), like a `file.Source` holder.**
  - Why: bytes before the first heading, and every byte of a file with no headings, are in no `doc.Section` (`doc.rs:315-324`, `:341`). A `doc.File` with no locator and no content (`doc.rs:381-382`) has a fingerprint of kind and name only. Walking its sections alone would miss an edit to those bytes.
  - So L2c sets `doc.File`'s locator to span `0..len`, with `region_hash` over the whole file and the `file_raw_hash` and `file_norm_hash` the builder already computes (`doc.rs:155-158`). GDD's create leg already mints `doc.File` this way (`gdd.rs:2917`, `:2924`).
  - Its own-change hash is then its `region_hash`, as for any located node. It covers the preamble, a headless file and every section.
  - **The locator is for change detection only (B1, RULED).** `doc.File` is a container: it embeds only its summary (DL-377), never its locator span. Without a declared rule, the locator alone would make it content-eligible (section 0), so L2c declares it a `container` in the same change.
  - **The bytes themselves live in a node too (B1, RULED; L2d).** Preamble text, and the whole of a heading-less file, become their own untitled section node: content stored once, embedded and summarised like any section.
  - Carry-over is unchanged for a file with headings: every section's fingerprint already folds the whole file's hashes (`node.rs:97-102`), so any edit already invalidates every section and, through `contains`, the file. A headless file's summary is now invalidated by its own edit, which today it is not.
- **A target with no locator (RULED by the orchestrator, F16).** Its "own-change hash":
  - **a node with content** (`doc.Chunk`, `builder/chunk.rs:116`): its `content_fingerprint`. With no locator that folds only kind, name and content (`node.rs:72-80`, `:104`), so no file hash or offset is in it;
  - **a container with no locator** (`doc.Doc`, `doc.Page`; `builder/docload.rs:270`, `:293`; and `doc.File` until L2c lands): it changed when its own fingerprint changed (kind and name: they carry no content) OR any descendant's own-change hash changed, found by walking `contains`;
  - **any other kind with no locator**: a typed error at the trigger naming the kind, never a silent skip.
  - So a Markdown file linked by `links-to` owes a check when ANY byte of it changes (L2c's locator); a PDF page owes one when any of its chunks changes. Whether a page's chunks hold every byte of its text is not measured (see "What this pass did not cover").
- The doc checked is always the doc end: the FROM end of `documents`, `links-to`, `cites`, `judged-*`; the TO end of `realizes`.
- Doc → code links: always checked (DL-479 item 1). Sure and LLM links alike; LLM ones are reported "inferred link" (item 3).
- Doc → doc links: checked only when the user turned it on (item 2, section 2e).
- Every open link counts, including judged links hidden because the LLM pass is switched off (F21). The ruling says "every doc linked to it".
- A change that only reaches the linked node through ITS dependencies does not trigger a check: the linked node's own bytes did not change.

**What happens before the check runs**
- The doc's summary is CARRIED: carry-over does not invalidate it through a drift-checked link (section 4).
- One **owed check** is recorded, durably, naming the doc, the link (verb, tier) and the change.
- An owed check survives a crash and is re-offered on restart, like an unsummarised node (HYLLA §1 crash recovery).

**The check**
- A declared task tier on the direct route (DL-478), with a declared prompt (DL-479 item 4).
  - Tools: the submit tool, called in-process (DL-480 item 2). Its context is fed (below). Graph reads are permitted for doc-link work (DL-480 item 1) but are a declared on/off setting, off by default; nothing needs them.
  - Feed `hylla_drift_ready`, context `hylla_drift_context`, write `hylla_submit_drift_verdict`. Tool docs generated (INV-141). Built in L7b.
  - Ready once the changed node carries its new summary, or at once when the node closed.
  - Context: the doc's content and current summary; the linked node's old and new content and summaries.
  - Prompt coordinates `{ group: workflow, node_type: doc_link, action: drift_check }`. Untrusted content fenced ⟪HYLLA_DATA⟫.
  - **The draft prompt lives only in a declaration until he reviews it (DL-423 item 5, DL-479 item 4; DL-484 item 2).** It ships with its reviewed body in L7e, after L8r's full report.
- **Batching (DL-493, as in 2b):** one request may carry several owed checks, sized by a declared drift batch budget. Each check is its own fenced section with its owed-check id and gets its own typed verdict keyed by that id; a bad item stays owed and is retried alone, and the rest are written at once.
- One typed verdict per owed check:
  - `Matches { summary_stale }`: the doc still holds. `summary_stale` says whether the change made its summary wrong (F17).
  - `Drifted { what }`: the doc no longer matches; `what` says how, in one or two sentences.

**Outcomes**
| Verdict | What happens |
|---|---|
| `Matches`, `summary_stale = false` | the check closes; the carried summary stays |
| `Matches`, `summary_stale = true` | the doc's summary is invalidated and re-offered on the ready feed; containment carries it up to the artifact (DL-348 item 3) |
| `Drifted` | a **drift record** opens on the doc, naming the change; the doc is NOT rewritten and its summary is NOT redone; the doc is listed in the report |

**The drift record is a real table, not a metadata bag** (fork F18)
- A corpus side table `doc_drift` in `hylla.db`, beside `activation` and `external_facts` (`schema.rs:217-240`). Written by narrow typed storage ops, never `apply()`.
- One row per owed check. Every row carries a UUID (DL-321).
- **Every row has a window, like a node (DL-485 item 4):** the snapshot that opened it, and, once closed, the snapshot, version and commit (when git-backed) that closed it. A row is never deleted.
- Columns, built now: artifact and branch; the doc's path id; the link's verb and tier (`inferred_link` = tier is `Inferred`); the linked node's path id; **its OLD and NEW `version_start`** (the snapshot that opened each version, `schema.rs:153`; DL-219 calls it `snapshot_start`) **and its OLD and NEW own-change hash** (`region_hash`, or the locator-less hash above), NEW being `closed` when it closed; the NEW `version_start` is a RECORD of which version was checked, never a trigger (every re-ingest mints one, section 0); the snapshot that found the change, and the commit when git-backed; the check's model id and prompt version; the verdict; the state.
- **Columns owed to DL-217:** the linked node's OLD and NEW per-version UUIDs. No such UUID exists yet (section 0). They are added by an additive migration in the lane that lands DL-217 on nodes, not here. That is a named dependency, not a gap: `version_start` plus the path id already names one version exactly.
- States: `owed` → `matched` | `drifted`; `drifted` → `accepted` | `fixed`. No other move. A typed error refuses any other.
- **Never cleared silently** (DL-479 item 6). Only two ways out of `drifted`:
  - `fixed`: the doc's own bytes changed, a re-check ran on the new doc, and it returned `Matches`. The record names the doc change that fixed it.
  - `accepted`: the user marked it, through the app or MCP with the same power. The record names who (their @id, DL-414) and when.
- **A removed doc (DL-485 item 4, Q11): nothing is deleted.**
  - The doc's nodes and edges close their window at the removing version, git hash and snapshot, as every removal does. They stay queryable in history.
  - Every `doc_drift` row on that doc closes its window at the SAME point, in the same transaction as the doc's window close (the way a deleted node's embedding window closes with it, HYLLA §1; L7s names the seam), keeping its state (`owed`, `drifted`, or any other).
  - So a query with no version, snapshot or git information (open windows only, HYLLA §1) no longer shows the doc or its drift. A query at an older snapshot still shows both, the drift still open there.
  - A closed `owed` row is never re-offered: its doc is gone at the head.
  - The removing ingest's report names each record its removal closed. Later reports do not: a closed row is not open drift.
  - No `removed` state, and no storage op that deletes a row.
- Re-ingesting an unchanged doc changes nothing on an open record.

**Open drift is visible on the doc itself, not only in the report**
- `hylla_node_full` on the doc node returns its open drift records: state, the linked node, the change, "inferred link" when so (L7c).
- Node navigation (`hylla_graph_nav`) marks a doc node with open drift and its count (L7c).
- The app's node view shows the same, with the accept action (L9).
- A read that hides it fails its test: L7c's and L9's mutation is exactly that.

**The ingest report** (`IngestReport`, `report.rs:1345`) gains a drift section:
- checks owed by this ingest; checks run; matched; drifted (each doc, the change, "inferred link" when so);
- every drift record still open in the artifact, not only this ingest's (item 6);
- records whose window this ingest closed because their doc was removed (DL-485 item 4);
- checks not run, and why (no declared tier, spend cap reached, owed before the prompt ships). "No spend declared" cannot appear: such an ingest is refused before it starts (DL-485 item 3);
- model calls and spend for the checks, counted toward the ingest's declared spend (item 5).
- Checks finish after `hylla_ingest` returns, as summaries do. So the drift section is re-readable by the ingest's snapshot and fills in as checks complete (F22).

**Spend** (DL-479 item 5)
- Checks count toward the ingest's declared spend, read from R-L4's `model_calls` rows.
- No declared spend exists today (section 0). **R-SP builds it, in the DL-478 plan (RULED by the orchestrator).**
- **At the cap (DL-480 item 7, DL-485 item 3):** the remaining checks stay `owed`, the report names them, and the user is prompted to raise the cap and finish the run. On a raise, approved by him (an MCP-requested raise waits on R-AP), they run from where they stopped; no completed verdict, judge call or summary is redone or lost.
- **No cap declared → the WHOLE ingest is refused before it starts (DL-485 item 3, Q10).** Zero mutation, zero model calls, a typed error naming the missing cap. This covers summaries, judge calls and drift checks alike. It replaces the revision-10 Rec (owed and reported).
- Both are R-SP's to build and prove, in the DL-478 plan. This plan's lanes only depend on them.
- **Every ingest a test or the gate runs must now declare a cap**, the deterministic tier included (5e). Moving the existing ingest tests onto a declared cap is R-SP's.

### 2e. Switches and every other setting this plan adds

**The rule for every one of them (DL-483; B2, RULED by the orchestrator, revision 8)**
- **Scopes:** global, per project, and temporary (for a stated period; it reverts by itself when the period ends). A setting that already had a per-ingest (call) scope here keeps it: the doc → doc drift switch and the spend.
- **The same power in the app and over MCP** (DL-483 item 2, DL-360 item 2).
- **Every change requested over MCP waits for the user's approval in the app.** Any direction: on or off, up or down, at any scope, the call scope included. It applies nothing until approved; a denial goes back to the calling agent with its details (DL-483 item 3, DL-480 item 6).
- **Through the ONE shared approval component** (DL-480 item 6, "one pattern"), R-AP. No lane here builds its own prompt or pending store.
- **The scopes are one shared mechanism**, S-SC. No lane here builds its own scope or expiry.
- The same change made in the app needs no approval: the user is the one acting.
- The board channel shape (DL-482) is DL-483's one exception. This plan adds no such setting.
- **Precedence (F20, RULED by the orchestrator, revision 9):** per call, then project, then global. At each level, a live temporary value beats that level's permanent one. It is S-SC's rule, for every setting.

**Every reader resolves through the one scope resolver (revision 9)**
- A setter that stores a project or temporary value proves nothing if the code that USES the setting still reads the global row. So **a scope is proved where the setting is read.**
- Once S-SC lands, every reader of a setting this plan adds gets its value from S-SC's one resolver. No reader reads a settings row itself, and none applies precedence or expiry itself.
- **Readers that land before S-SC move onto it in L5a.** L2b (sure-link switch, F7 rule set), L3 (sure-link switch, `fence_languages`, `workspace_symbol_cap`) and L4 (sure-link switch) first read their setting's global row, and so do the two existing readers of `initialization_options` (below); L5a moves each onto the resolver.
- Readers that land after S-SC (L5b, L7a, R-L8) read through the resolver from the start.

| Reader lane | Settings it reads |
|---|---|
| L2b | sure-link minting switch; F7 rule set |
| L3 | sure-link minting switch; `fence_languages`; **`workspace_symbol_cap`, read at lookup time by the `cap_reached` / `cap_unknown` rule (1b)** |
| L4 | sure-link minting switch |
| existing, moved in L5a | **`initialization_options`**: `declared_language_servers` (`crates/hylla-mcp/src/tools/ingest.rs:251-301`, the MCP ingest's server list) and `language_servers` (`crates/hylla-fe-api/src/api.rs:753-851`, the app's). Both build the server list for each ingest |
| L5b | LLM-pass switch (doc → code); k; its ceiling; cosine threshold; judge threshold; total budget |
| L7a | doc → doc drift switch, including its call value |
| R-L8 (DL-478 plan) | graph reads for the drift-check model |

**What each reader must show** (the oracles in L5a, L5b, L7a and R-L8)
- **Project beats global, at the reader:** global OFF (or global value A) + project ON (or project value B) → the next D1 ingest under that project behaves by the project value: it mints, checks, or uses B.
- **An expired temporary value stops, at the reader:** a temporary ON (or temporary value) whose period has ended → the next D1 ingest behaves by the permanent value: it does not mint or check, or uses the permanent number.
- **Mutation, one per reader:** make that reader read the global row instead of the resolver → its project case behaves by the global value → red.
- Each expiry falls between two ingests. What a run does when a temporary value ends DURING an ingest is S-SC's to define, not this plan's.
- A reader that lands after its setting lane closes these oracles in its own lane (L5b, L7a, R-L8), and lists them there.

**What that covers, every setting this plan adds:**
- the link resolution rule set (F7) and `fence_languages` (F19);
- each server's `initialization_options` and `workspace_symbol_cap` (L3s);
- the sure-link minting switch;
- the LLM-pass switch, per direction;
- the cosine threshold per embedding model, the judge threshold per judge model, k, its ceiling, the total budget;
- the doc → doc drift switch;
- graph reads for the drift-check model;
- the ingest spend (R-SP, the DL-478 plan's).
- The judge route and the drift-check tier, with their models, are the DL-478 plan's settings (R-L2, R-L6); DL-483 binds them there the same way.
- The judge and drift batch budgets (2b, 2d) are settings of the route's batching, owned with it by the DL-478 plan (R-L5).
- **The OpenRouter provider allow-list (DL-493 item 3) is the route's setting too (R-L6).** Shipped: US-based providers hosting the model on US servers only (e.g. Together AI); the model's origin does not matter. Users may choose any provider. Judge and drift calls inherit it; this plan adds no allow-list of its own.
- Community weights for the new verbs are entries in an existing shipped definition (`community_edge_weights.json`), not a setting this plan adds.

**The switches**
- **The sure-link minting switch** (section 4): one declared setting gates L2b's Markdown pass, L3's code-name pass and L4's PDF pass together. Seeded OFF (global) until L7a; L7a's seed turns it ON.
- **The LLM link pass** (DL-475 item 1): per direction (doc → code, doc → doc), at every scope above.
  - Off: no new candidates or verdicts. Existing judged links are kept, hidden from default serving, and the report says so. Their drift checks still run (F21).
  - **Its default (DL-484 item 3, Q5):** shipped OFF. It turns ON by default, per direction, only once L8r shows that direction at parity with graphify AND the developer approves. Beating graphify is not required. The flip is L6c's seed change.
- **Doc → doc drift checks** (DL-479 item 2): off unless turned on, at any scope above or per ingest call.
  - The call value is an `hylla_ingest` argument, a CLI flag and a Tauri command argument. Over MCP, an `hylla_ingest` call carrying it is "a different run" (DL-480 item 5): the run waits for approval before any doc → doc check, whatever the value.
  - Precedence: F20 (RULED): call, then project, then global; at each level a live temporary value beats the permanent one.
- **Doc → code drift checks have no switch.** DL-479 item 1 says always on.

---

## 3. Concept nodes (DL-476 item 5)

- Doc files are already concept-extract containers (`policy.rs:209-219`).
- Ties built by this plan:
  1. A shared concept sense is a candidate source (2a, source 2).
  2. Each accepted link records the senses both ends share.
  3. Concept refine (INV-126) reads accepted links between its members as read-only evidence. It never mints from them.
  4. Across artifacts, docs relate only through concepts (INV-127).
- **Order inside one artifact:** summaries → concept extract → concept refine (INV-125, beside DL-481; the fast-ingest plan's open Q3 may change it, 2a).
  - The doc-link judge runs after extract, beside refine.
  - **Refine never waits for it.** A switched-off pass must not stall phase 2.

---

## 4. Effect on summary order and re-summarising (DL-479)

**`documents` does NOT join `DEPENDENCY_VERBS`.** That list drives two readers (section 0):
- the enrich frontier (`context.rs:141`): who waits for whom on a FIRST summary;
- carry-over (`carryover.rs:61`): whose summary is thrown away when something it depends on changes.
- Joining it would make every code change throw away the linked doc's summary before any check runs. DL-479 says the opposite: re-summarise only a doc that still matches and went stale; never redo a drifted one.

**So the two readers split (fork F15, lane L11)**
- New predicate `waits_for_first_summary`: `is_dependency_ordering`, OR a `documents` edge with tier `Extracted`.
  - The frontier reads it. A doc section's FIRST summary waits for the code it documents, and uses those summaries as context (DL-348 item 2).
  - Doc → doc links never wait: they loop (`BOARD_CHANNEL.md` ↔ `BOARD_SETUP.md`).
- Carry-over keeps reading `is_dependency_ordering` only. A doc's summary is carried across a code change, and the drift check decides (2d).
- **SPEC INV-094 needs a carve-out (RULED by the orchestrator; SPEC edit owed, the orchestrator writes it).** INV-094 says "a change re-summarises every dependant, all the way up" (`SPEC.md:332`). For a doc linked to code, DL-479 replaces that: the doc is checked, and re-summarised only when it matches and its summary went stale. The carve-out names DL-479 and covers docs only.
- An `Inferred` link never orders: `judged-*` and `realizes` are not in either predicate, and L1a makes the old one require `Extracted` too. DL-475's broken-if ("an `Inferred` doc-to-doc link changes summary order") holds.

**What L1a changes today, named:**
- GDD mode-2 `add_edge` with no tier mints `Inferred`. Today such a `calls` edge orders; after L1a it does not. F8 decides what GDD does.
- Test helpers `import_edge` (`ready.rs:283`) and `imports_edge` (`hylla-mcp/src/tools/enrich.rs:2586`) build `Inferred` dependency edges. L1a changes them to `Extracted` and adds a test that an `Inferred` one does not order.
- No production dependency edge is `Inferred` today, so ingest order does not change.
- Same-named helpers sit in six crates (section 0), and 19 files name `ConfidenceTier::Inferred`. So L1a runs the WHOLE workspace's tests, never one crate's.

**The window between lanes**
- L2b, L3 and L4 mint sure links before L7a can check them. A code change in that window would leave a linked doc unchecked (DL-479 broken-if).
- So all three mint behind ONE declared setting, the sure-link minting switch, seeded OFF. L2b adds it; L3 and L4 read the same setting, never their own. L5a moves all three readers onto S-SC's resolver (2e).
- **L2b creates it as its own seed set, with a per-set seeder that calls `conffile_verdict`.** That rule runs only inside per-set seeders today (`composite.rs:125`, `harness.rs:381`, `artifact_type.rs:597`, `lsp.rs:509`, `routes.rs:245`); a plain settings row would never be reseeded.
- Their tests turn it ON inside the test. Shipped defaults stay OFF.
- L7a seeds it ON in the same change that adds the trigger. The seed change reaches an install through `conffile_verdict` (`seed.rs:205-246`): the OFF row L2b's seeder wrote carries a seed record, so an unedited OFF row is replaced on reseed (`seed.rs:240-243`).
- **No `previously_shipped` entry is needed.** The set is born after the v23 record table, so every install that holds the OFF row got a record when it was written. The only no-record row is one the user wrote BEFORE the seeder first ran; `conffile_verdict` keeps it as edited (`seed.rs:229-231`), which is right.
- **L11's first-summary half lands before L7a turns links ON.** Otherwise a doc's first summary is written before the code it documents is summarised.

---

## 5. Benchmark (DL-348 item 9; DL-484 items 2, 3; DL-485 item 1)

The benchmark gates only two things: switching the LLM pass ON by default (DL-484 item 3) and shipping a prompt (DL-484 item 2). It gates no building (DL-485 item 2).

**Why build our own gold set:** no published dataset measures doc-to-doc linking inside a code repo.
- The doc-to-code sets (CoEST, ArDoCo / TransArC) are Java. Java is not an MVP language.
- GraphRAG-family results are mostly QA wins judged by an LLM, and those judgments are biased (Zeng et al., https://arxiv.org/abs/2506.06331; Han et al., https://arxiv.org/abs/2502.11371; abstracts read). So no pairwise LLM judge of systems here.

### 5a. First, a head-to-head where Hylla's rows score (lane L8z)

- The three recorded runs blocked Hylla for three different reasons (section 0). None is evidence about current main.
- L8z: **re-run the head-to-head on current main, then fix each blocker found, one seam each.**
- The oracle stays: a recorded run where Hylla's rows SCORE.
- Owner: the board card "MVP MEDIUM-14: Graphify head-to-head where Hylla's side runs" (`4ca2f8c9`, backlog).
- Known candidate blocker: the harness's `--config` TOML (DL-390 defect, section 0).

### 5b. Datasets

| Set | What | Gold |
|---|---|---|
| D1 doc-link fixture (lane LD1) | small repo: Markdown, one PDF, Rust + Go + Python + TS code, every link form in section 1; **a second commit with planted drift cases** (below) | sure links and drift outcomes: exact by construction. LLM-tier links: agent-proposed and agent-graded, spot-checked by him (DL-485 item 1) |
| D1d docs-only fixture (lane LD1) | small repo: Markdown and one PDF, no code; doc → doc links of every 1a and 1c form; a second commit with planted doc → doc drift and a removed doc with open drift | as D1 |
| D1p PDF fixture (lane LD1) | small repo: PDFs only; internal GoTo links, a URI link to a repo path, a DOI; a second commit changing text on a linked page | as D1 |
| D2 this repo at one pinned commit | real docs, mostly code-span links | pooled judgments on a stratified sample of ~60 doc sections, agent-graded and spot-checked (DL-485 item 1; L8l) |
| D3 one public Python / Go / TS repo with docs (lane L8d) | generalisation | same pooling and labelling; pin and licence recorded and validated |

**D1's first commit also holds** a Markdown file with sections nested at least two deep, each level with text of its own (L2d's no-double-embed check), a fenced block tagged ` ```rs ` (L5a's `fence_languages` reader case), and a link that resolves only under a project rule set whose path base differs from the shipped one (L5a's F7 reader case). **For L3x (DL-484 item 1):** a code span naming a standard-library item and one naming an item of a small third-party package the Rust fixture depends on, each matching nothing in the artifact.

**D1's second commit plants one of each:** a function changed so its doc is now wrong (drift); a function changed so its doc still holds but its summary is stale; a function changed with no effect on its doc; a function renamed that an unchanged doc names; a function moved to another module that an unchanged doc names; a doc edited to fix a planted drift; **a sibling changed in the same file as a documented function, the documented function's bytes untouched** (no owed row, F16); a function that a `realizes` link points from, changed; a doc with open drift, deleted (DL-485 item 4: its windows close, nothing is deleted); **a section changed inside a Markdown file another doc links to by file (`doc.File` target); text changed on a PDF page an internal link lands on (`doc.Page` target, no locator)** (F16); **in a Markdown file another doc links to by file, only the preamble before the first heading changed, no section touched; a Markdown file with no headings, linked to by file, its text changed** (L2c).

**Where the fixtures live (DL-484 item 4, Q7):** each is its own repo, built so its contents are exactly known, with several commits; some versioned by release, some by git hash only.
- They sit beside DL-484 item 4's per-language fixture repos (one per MVP language plus a mixed one); D1 may be the mixed one if its contents serve both.
- **Small and fast (DL-485 item 1):** every fixture ingests, with all its oracles, quickly enough to run in the gate.
- Creating a repo is outward-facing: he creates it (or approves the flow that does); LD1 builds the contents.
- D2 and D3 are benchmark datasets, not fixtures: no gate test ingests them.

**Pooled judgments** (standard IR pooling):
- Pool every link Hylla and graphify predict for the sampled sections, using graphify's recorded baseline of THAT dataset (L8g).
- Annotators add links both systems missed.
- **Who grades (DL-485 item 1, Q6):** the orchestrator's agents propose the answer key and grade it; the developer spot-checks. "We set up a key, you and I together."
- Agent annotators come from a model family DIFFERENT from the judge's, and from each other.
- Agreement is reported: Cohen's κ between the agent annotators, and the agents vs his answers on the spot-checked sample.
- A published number says the key is agent-graded and spot-checked, with the spot-check's size and agreement (comms rigor, HYLLA §1).

**Where he spot-checks (lane L8l):** on the board, through its question tools, in short batches. No new UI.
- A random sample of graded pairs, stratified by dataset and agent verdict.
- Where he disagrees, his answer wins for that pair, and the disagreement rate is reported.
- A sampled pair he has not answered is counted as unchecked, never as confirmed.

### 5c. graphify baselines (recorded, fresh; lane L8g)

- The current graph's doc edges come from an old LLM extraction. NOT a baseline.
- **One recorded baseline per dataset, at that dataset's pinned commit: D1, D1d, D1p, D2, D3.** Each records: graphify version, its model and route, the command, wall time and cost, and the output graph's hash.
- D2's and D3's pools (5b) draw graphify's predictions from these baselines.
- Each LLM run spends money: a declared, recorded run, like Hylla's LLM tier.

### 5d. Metrics

**Projection to the shared granularity: {doc file, code file} and {doc file, doc file}**
- Hylla: for each link edge, walk UP `contains` from each end to its nearest file node (`doc.File`, `file.Source`, or `doc.Doc` for a PDF). Take each file node's root-relative path.
- graphify: take the `source_file` of the edge's source node and of its target node, including function-ended `md → code` edges.
- An end that maps to no file is dropped and COUNTED per system. A pair whose two ends map to the same file is dropped and counted.
- Pairs are UNORDERED, because graphify's graph is undirected.

**Scores**
- Precision, recall, F1 on link sets:
  - at {doc file, code file} and {doc file, doc file}, unordered: the main comparison;
  - at (doc section, code unit), directed: Hylla only.
- Per tier. Deterministic precision below 1.0 is a bug, not a score.
- **Retrieval-only arm (LiSSA's control):** the prefilter's candidates taken as links, no judge.
- **Optional directed comparison**, labelled as resting on an orientation graphify does not promise.
- Judge threshold sweep: a precision/recall curve per judge model, offline over RECORDED verdicts.
- **Drift check on D1:** each planted case's verdict against its constructed outcome; precision and recall for `Drifted`, and accuracy of `summary_stale`. Hylla only: graphify has no such check.
- Retrieval effect: doc questions → code files, recall@k and nDCG, links on and off, through the head-to-head. Needs L8z and the doc-question key (L8q). Whether a Hylla arm reads link edges is checked in L8q; if none does, L8q declares one, or the metric is dropped with the reason named.
- Cost: model calls, tokens and wall time per accepted link and per drift check, read from audit.db (R-L4's `model_calls`).

**New code, named:** the edge-set scorer, both projections, the threshold sweep, the drift scorer and the dataset-declaration validator are new code in `hylla-bench` (L8s).

### 5e. How it runs and where results go

- A `hylla-bench` declaration and binary, like `hylla-h2h`. Inputs validated before anything is written (`hylla-bench/src/lib.rs:1-9`).
- The deterministic tier runs in the gate: no model. Its ingests still declare a spend cap, or they are refused (DL-485 item 3).
- The LLM tier is a declared, recorded run on real models, never in CI (DL-360 item 5). An undeclared run is a named SKIP. It runs on DL-478's direct route (F12).
- It runs twice, judge and drift checks both. Those runs are also DL-478 item 5's proof for doc-link work, so R-L9 does not repeat them.
- **Every run goes through the developer's OpenRouter key** (DL-478 item 5), read from the env at spawn, never stored or put in argv.
- **Summaries come first, and they are spend.** Candidates wait until every summary in the artifact is done (INV-125 beside DL-481; a real dependency, 2a). So each L8b run first summarises ALL of D2 and D3 (and D1), on the direct route.
  - Its manifest declares that summary spend beside the judge and drift spend, before the run starts.
  - Summary models get only the submit tool (DL-480 item 1).
  - Each part's cost reads back from `model_calls` rows, per kind of work.
- **The manifest declares the route's model for each kind of work: summary, judge, drift check.** A shipped route carries no model until the user chooses one (DL-480 item 4), so a run with no model written runs nothing.
  - L8b writes all three to settings.db for the benchmark projects BEFORE the first call, and the run directory records them.
  - A manifest missing any one of the three is refused before any call.
- **Each run turns the LLM pass ON, both directions, for the D1, D1d, D1p, D2 and D3 projects** (L5a's switch; shipped OFF until parity and his approval, DL-484 item 3), and sets each ingest's spend cap through R-SP to the manifest's declared spend. Without the switch no judge call runs; without the cap the ingest is refused before it starts (DL-485 item 3).
- **Doc → doc links are scored in the same runs as doc → code** (DL-485 item 2): L5c is built before L8b, so no later re-run is needed for it.
- **After the runs, L8r writes him a full report with all numbers** (DL-484 item 2): every score, per tier and direction, the retrieval-only arm, the sweep, drift scores, cost, and the key's spot-check agreement. Then he reads every prompt as its template; nothing ships before.
- **How L8b writes those settings: the benchmark manifest, applied in-process by the test harness.** The manifest is the developer's own declaration of the run. `hylla-bench` reads it and writes each value at project scope through `hylla-settings`' typed API, in its own process, the way the app writes a user's change. **It never goes through MCP, so DL-483 item 3 raises no approval prompt.** A run that sent these changes over MCP would wait on R-AP; that is not this path. The run records that it raised no approval request.
- **The run directory holds what it reads from audit.db.** DL-480 item 3 compacts a call to counts and digests after a declared age (default 7 days). So L8b copies each call's cost, model id and verdict into the run directory at run time; `results.json` never re-reads audit.db.
- Results: `docs/evidence/benchmarks/doc-links/{key,runs/<date>-<sha>}/` holding `manifest.json`, `results.json`, `table.md`.

---

## 6. Declared vs fixed (HARDCODES-NOTHING, DL-402)

**Fixed: graph construction, Hylla's own**
- Markdown parsing with both grammars (bage); the candidate extraction rule of 1b; LSP exact-match resolution; the cap rules (`cap_reached`, `cap_unknown`).
- The one-proved-target rule, verbs and families, tier assignment, re-resolution every ingest.
- The tier check in the ordering predicate; the split between first-summary waiting and carry-over (F15).
- What triggers a drift check (F16: own `region_hash`, name or path, or closure = the linked path id has no open node at the new snapshot; the locator-less own-change hash); `doc.File`'s whole-file locator, for change detection only (L2c); the drift states and their only exits (DL-479 item 6). A new `version_start` is recorded, never a trigger.
- The untitled section node for Markdown bytes outside every heading section (L2d, B1).
- PDF link reading. Gap reporting.

**Declared: settings.db, same power on app, mobile, MCP and call (DL-360 item 2)**
- Every setting below that this plan adds has global, per-project and temporary scopes, and every change to it requested over MCP waits for approval through R-AP (DL-483; 2e).
- The `markdown` unit-rule row declaring `doc.File` a `container` (L2c; DL-377). A user may edit it like any unit-rule row (HYLLA §1 foundation item 6).
- The link resolution rule set (path base, anchor style), seeded with the GitHub convention (F7).
- The fenced-block info-string map, seeded from Linguist aliases (F19).
- Language server `initialization_options` for `workspace/symbol` and each server's `workspace_symbol_cap` (F13, F14).
- The sure-link minting switch: one setting for L2b, L3 and L4; seeded OFF until L7a's seed turns it ON (section 4).
- LLM pass on/off per project and per direction (DL-475 item 1); shipped OFF until parity and his approval (DL-484 item 3).
- Doc → doc drift checks on/off: global, project, temporary, call (DL-479 item 2; DL-483).
- Prefilter k and its ceiling, cosine threshold per embedding model, total budget.
- Judge threshold per judge model (stored where R-L3 puts thresholds).
- The judge route and the drift-check task tier, each with its model, and any extra tool, off by default (DL-478 items 3, 4; R-L2, R-L6).
- The judge prompt body and the drift-check prompt body, by their coordinates and prompt set.
- The `doc-links` workflow definition (after L8r's report and his prompt read, DL-484 item 2).
- The ingest's spend: global, project, temporary, call (R-SP, DL-478 plan; DL-483); required per ingest, an ingest with none refused before it starts, raised at the cap with his approval and resumed without redoing work (DL-480 item 7, DL-485 item 3).
- The artifact-id rule for an external package's `as_ingested_id` prefix, if F25 makes it declared.
- The benchmark declaration.
- Community weights for the new verbs (DL-402 item 4 keeps these declared; DL-403 item 7: shipped tuned defaults with an optional override, never a required declaration).
- Graph reads for the drift-check model: on/off, off by default (DL-480 items 1, 2).

---

## 7. Lanes

At most two Rust lanes at a time, three front-end-only beside them (DL-431). bage is Rust: a bage lane takes a Rust slot.
A recorded run with no workspace build (graphify extract, labelling on the board) and a data-only lane take no Rust slot.
Each lane names its seam, its oracle, and the **mutation** that must turn the oracle red before the lane closes.
A verb lands with the lane that first emits it (1e).

| Lane | Seam | Oracle | Mutation that turns it red | Needs | Kind |
|---|---|---|---|---|---|
| **L8z** h2h on main | re-run the head-to-head on current main; each blocker found becomes its own lane, one seam each | a recorded run where `hylla-keyword` and `hylla-vector` rows SCORE; a blocked row still renders BLOCKED | per blocker lane: revert its fix → that arm re-blocks with the same reason | — (card MEDIUM-14) | run, then Rust per blocker |
| **LD1** D1, D1d, D1p fixtures | the D1 repo (Markdown, one PDF, Rust, Go, Python, TS), the docs-only D1d and the PDF-only D1p (DL-485 item 1), each with its second commit of planted cases (5b) and its gold key (sure links + drift outcomes); a key validator in `hylla-bench`. Each its own small, fast repo (DL-484 item 4) | each language's toolchain accepts its fixture code at both commits; every form in 1a, 1b, 1c and every planted drift case has a key entry whose byte span holds that text, in whichever fixture holds it; each fixture's full ingest with its oracles fits the gate | delete one form's instance from a fixture → the validator names it missing | DL-484 item 4: he creates the repos (outward action) | data + Rust (small) |
| **L0a** bage markdown | INLINE CST for `inline` nodes, plus BLOCK `link_reference_definition`; pin `tree-sitter-md = "=0.5.3"` (DL-357). bage release, Hylla bumps (DL-307) | exact byte ranges for every 1a form and every code span; a reference use and its definition both found | skip the inline pass → the code-span and inline-link ranges are missing | — | Rust (bage) |
| **L0b** bage symbols | `Client::workspace_symbol`, same readiness rule as `definition`; returns the result count beside the results. Recorded probe of all four MVP servers with the settings of 1b | real rust-analyzer: a function found with `all_symbols` and not with the default. Probe table saved as evidence, per server: the returned `name` and `containerName` format, and whether the declared cap holds | send the default `kind` → the function-found assertion fails | L0a released first | Rust (bage) + probe |
| **L1a** model order | `is_dependency_ordering` requires `Extracted`; fix the two `Inferred` test helpers (`ready.rs:283`, `hylla-mcp` `enrich.rs:2586`). **Runs the whole workspace's tests** (`--workspace --all-targets --all-features`): same-named helpers sit in six crates (section 0) | an `Inferred` `imports` edge does not order in the frontier or carry-over; every workspace test passes | remove the tier check → red | — | Rust |
| **L1b** GDD tier | mode-2 `add_edge` tier rule per F8 | no tier → `Inferred`, does not order, said in the result; agent `EXTRACTED` on a dependency verb → refused; **agent `EXTRACTED` on `documents`, `links-to` or `cites` → refused (INV-064), matched by verb name** | (1) accept `EXTRACTED` again → the refusal test fails. (2) drop `documents` from the refused names → the `documents` refusal test fails | L1a, F8 ruled | Rust |
| **L2a** model field + column | `NodeCore.external_links` (typed, like `external_calls`), `ExternalLink` carrying `as_ingested_id: Option<NodeId>` (filled by L3x); corpus column `nodes.external_links_json` by additive migration; NULL reads as an empty list; every SELECT and the upsert that name `external_calls_json` name it too | round-trips through the real SQLite adapter; a database created before the migration opens, gains the column, and its old rows read with an empty list | a NULL column read as an error instead of an empty list → the old-row read fails | — | Rust |
| **L2c** `doc.File` locator + container rule | the Markdown builder gives `doc.File` a whole-file `Locator` (`0..len`; `region_hash` over the whole file; the `file_raw_hash` and `file_norm_hash` already computed at `doc.rs:155-158`), the shape GDD's create leg already mints (`gdd.rs:2917`, `:2924`). **The locator is for change detection only (B1, RULED).** In the same change: the embedding plan routes `doc.File` to its file's language declaration, as it routes `file.Source` (`embedding.rs:1265-1280`), and the seeded `markdown` declaration gains `doc.File` as a `container` (DL-377), reaching installs as a new seed row (`unit_rules.rs:588-596`). A `doc.File` whose path routes to no declared language (GDD's plain-text leg, `gdd.rs:6204-6210`) is a typed refusal, never a silent skip; L2c measures whether it reaches the embedding plan. Finds and names every reader that branches on a `doc.File` locator. **Runs the whole workspace's tests** | real bage on real Markdown: the locator validates and spans the file; `region_hash` changes on a preamble-only edit and on an edit to a file with no headings; a byte-identical re-ingest leaves it unchanged. **Rows read, never a count (DL-192):** on D1 in enrichment mode, a `doc.File` with no summary has no embedding row; once summarised it has exactly one, its summary; no row holds its locator span; structural mode embeds nothing and says so. Every workspace test passes | (1) start the span at the first section's byte → the preamble-only case keeps its hash → red. (2) mint the locator only when the file has sections → the headless case has no hash → red. **(3) make `doc.File` content-eligible (declare it a `unit`, or drop its route) → a duplicate whole-file vector appears → red** | — | Rust |
| **L2d** untitled section node | the Markdown builder mints one untitled section node for the bytes before the first heading section, and for the whole of a file with no headings (B1, RULED). Kind `doc.Section`, so it is stored once, embedded and summarised like any section, with no new prompt coordinate. Its span comes from the bytes: `0` to the first top-level heading section's start, or `0..len`; a range of only whitespace mints none. A fixed id segment outside slug space (`#preamble`; L2d confirms `derive_slug` never emits a leading `#`) and a fixed non-empty name (an empty one is refused, `node.rs:612-616`). **It takes no `#section-N` ordinal and no registry anchor**, so no existing section's id moves (`doc.rs:315-324`). `minted_kinds` and the planner list `doc.Section` for a headless file (`doc.rs:247-262`, `plan.rs:375-384`), so DL-378's prompt check sees it. **Also owns DL-377's no-double-embed check for nested sections (revision 9):** a parent section's span holds its sub-sections (`doc.rs:281-286`) and structural eligibility embeds the exact span (`node.rs:575-578`), so a parent stops embedding its children's bytes by **F24, RULED (a): a parent section embeds only its own bytes, from its heading to its first sub-section's start; a sub-section's bytes embed once, in the sub-section**. L2d names the seam (a declared narrowing of the embed input) | **No byte embeds twice across a section and its sub-sections (DL-377), rows read, never a count (DL-192):** on a D1 file with sections nested at least two deep, the byte ranges behind every content embedding row of a section and of each of its descendants are pairwise disjoint; a summary row is not a content row. On D1's preamble and headless files: **every byte is in exactly one of the untitled node and the top-level `doc.Section`s** (their spans tile `0..len`, no gap, no overlap; whitespace-only gaps named); `doc.File` is outside this count (change detection only, L2c); a file with a preamble keeps every existing section id and anchor id it had before L2d; the untitled node gets a content embedding row and a summary (rows read, DL-192); a file that starts with a heading mints none | (1) skip the untitled node (today's behaviour) → the preamble bytes are in no node → the tiling check names them → red. (2) give it a `#section-N` ordinal → every later section's anchor id shifts → the unchanged-id check fails → red. **(3) restore today's whole-span content embed for a section with sub-sections → a sub-section's bytes sit behind two content rows → the disjointness check names them → red** | L2c | Rust |
| **L3s** server declarations + fence map | `workspace_symbol_cap` member + settings migration; seed `initialization_options` and caps for all four servers from L0b's probe (1b); `previously_shipped` hashes for every changed body; the `fence_languages` rule set (F19) + its migration. Their MCP and Tauri setters are L5a's (2e), so L3s does not wait on R-AP | a fresh install gets the new bodies; **an install whose row holds today's body and has NO seed record (no `shipped_seed_rows` row, or NULL `seeded_hash`) is REPLACED on reseed**; an install with a record is replaced by its record; an edited row is kept. `rs` maps to `rust`; an unmapped word maps to nothing | drop one new `previously_shipped` entry → the no-record install keeps the old body → red | L0b | Rust |
| **L2b** ingest markdown | Markdown link pass after the builders, over EVERY doc each ingest; declared resolution rule set (F7); anchors from current heading text; registers `documents`, `links-to`; adds the sure-link minting switch as its own seed set, with a per-set seeder that calls `conffile_verdict`, seeded OFF until L7a (section 4) | with the switch OFF (shipped default): no link edge minted. With it ON inside the test, D1: exact edge set; broken link and anchor named; a renamed heading resolves by its NEW text; a link in a preamble or a headless file starts from the untitled section node, never from `doc.File`; a removed link closes on re-ingest; at D1's second commit a linked file that moved → the unchanged doc's link re-points or is named broken | (1) drop a verb from the IN list → the removed link stays open. (2) run the pass on changed docs only → the moved-file case keeps a closed target, unreported. (3) ignore the switch → the OFF case mints edges | L0a, L1a, L2a, L2d, LD1 | Rust |
| **L3** ingest/lsp | code-span and fenced-block mentions through `workspace/symbol`, over EVERY doc each ingest; fenced blocks mapped through `fence_languages`; code-span paths; behind L2b's sure-link minting switch | switch OFF → no edge. Switch ON inside the test, real servers on D1: unique name → edge; one name in two modules → no edge, reported; a capped query → `cap_reached`; no declared cap → `cap_unknown`. At D1's second commit: a moved function → the unchanged doc's edge re-points to the new node; a renamed one → no edge, the report names the doc and the name | (1) "take the first result" → the two-modules case mints an edge. (2) "missing cap = uncapped" → the `cap_unknown` case mints an edge. (3) re-resolve changed docs only → the moved-function edge stays on the closed node. (4) read a lane-own setting instead of the shared switch → the OFF case mints edges | L0b, L1a, L2b, L3s, LD1 | Rust |
| **L3x** external target ids (DL-484 item 1) | after L3's workspace lookup finds ZERO matches for a name, one lookup with dependency symbols in scope, in the form L0b's probe recorded and the server definition declares (1b); exactly one exact match outside the artifact → an `ExternalLink` with `as_ingested_id`, minted by the code builder's own id code (`NodeIdBuilder`, `escape_name_segment`) from the server's location (package root, root-relative path) and the symbol's name chain, with F25's artifact prefix; zero / several / capped → counted and named, no id guessed | on D1: the third-party name's stored `as_ingested_id` EQUALS the id of that node when the third-party package is ingested by itself into a scratch data dir as its own artifact (F25's id), compared byte for byte; the standard-library name gets an id by the same derivation over the location the server returned; no edge is minted for either; a name with an in-artifact match never reaches the external lookup | (1) build the path segment from the absolute path instead of the package-root-relative one → the ids differ → red. (2) mint the name segments without `escape_name_segment` → a name holding `/` differs → red (D1 plants one). (3) take the first of several external matches → the ambiguous case gets an id → red | L0b, L2a, L3, LD1, F25 ruled | Rust |
| **L4** doc/docload | PDF GoTo and URI links; DOI to `external_links`; behind L2b's sure-link minting switch | switch OFF → no edge. Switch ON inside the test, D1's PDF: an internal link and a file link → exact edges; hostile-PDF tests unchanged | (1) land GoTo on the source page instead of the destination → the internal-link edge is wrong. (2) ignore the switch → the OFF case mints edges | L1a, L2a, L2b, LD1 | Rust |
| **L5a** link settings | the MCP and Tauri setters, same power, for every link setting this plan adds (2e): the sure-link minting switch, the F7 rule set, `fence_languages`, the server `initialization_options` and `workspace_symbol_cap` (L5a finds the setters that exist today and adds any missing surface), the LLM-pass switch per direction (OFF until parity and his approval, DL-484 item 3), cosine and judge thresholds, k and its ceiling, budget. **Each at global, project and temporary scope through S-SC; every MCP change, any direction, waits for approval through R-AP (DL-483, B2 RULED).** **Moves the readers of L2b's and L3s's settings onto S-SC's one resolver** (in L2b, L3 and L4, including L3's lookup-time read of `workspace_symbol_cap`; and the two existing readers of `initialization_options`, `declared_language_servers` in `hylla-mcp/src/tools/ingest.rs:251-301` and `language_servers` in `hylla-fe-api/src/api.rs:753-851`, which build each ingest's server list; 2e); after L5a no reader of these settings reads a row itself | each setting set and read back on MCP and Tauri at each scope; an invalid one refused before any write; **an MCP change in each direction (pass ON and pass OFF; a threshold raised and lowered) is pending and unapplied until approved, applied after approval, and a denial returns its details to the caller**; the same change from Tauri applies at once; a temporary value applies during its period and the prior value is back after it. **At each reader (2e), on D1:** (a) L2b, sure-link switch: global OFF + project ON → the ingest mints Markdown links; an expired temporary project ON → the next ingest mints none. (b) L2b, F7 rule set: global = the shipped rule set + project = one whose path base differs → a D1 link that resolves only under the project rule mints; an expired temporary project rule set → the next ingest resolves by the global rule. (c) L3, sure-link switch: as (a), for code-name edges. (d) L3, `fence_languages`: global map without `rs` + project map with `rs → rust` → a D1 ` ```rs ` block's name mints an edge; an expired temporary project map → the next ingest mints none and counts `rs` unmapped. (e) L4, sure-link switch: as (a), for PDF link edges. **(l) L3, `workspace_symbol_cap`:** global cap 100 + a project cap equal to a D1 query's result count → that query is reported `cap_reached` and mints no edge; an expired temporary project cap → the next ingest resolves by the global cap 100 and mints the edge. **(m) `initialization_options`, MCP reader (`declared_language_servers`):** global rust-analyzer body at the server's default `kind` (`only_types`) + a project body with `kind: all_symbols` → an MCP `hylla_ingest` of D1 under the project finds a D1 function by name and mints its edge, which the global body does not; an expired temporary project body → the next ingest does not find it. **(n) `initialization_options`, app reader (`language_servers`):** as (m), for an ingest started through the Tauri command. **Owed by L5b, listed here (L5b lands after L5a):** (f) LLM-pass switch (doc → code): global OFF + project ON → the ingest builds candidates; an expired temporary ON → the next ingest builds none. (g) k, (h) its ceiling, (i) the cosine threshold, (j) the judge threshold, (k) the total budget: global value A + project value B → the ingest's candidates, retry, kept hits, stored verdicts or cut count follow B; an expired temporary B → the next ingest follows A | (1) let the MCP setter skip validation → the invalid-value test fails. (2) apply an MCP "pass OFF" or a lowered threshold before approval → the pending test reads the new value → red. (3) let one setter bypass R-AP → its pending test fails → red. **(4) one per reader, (a)-(n): make that reader read the global row instead of the resolver → its project case follows the global value → red** ((l): the project-cap query mints an edge; (m), (n): the function is not found under the project) | R-L3 (threshold store), **S-SC with R-AP (card `3836e5c2`, RULED)**, L2b, L3, L3s, L4 | Rust |
| **L5d** drift settings | doc → doc drift checks on/off at global, project, temporary and call scope; the call value as an `hylla_ingest` argument, a CLI flag and a Tauri command argument; precedence F20; graph reads for the drift-check model on/off (off by default). **Every MCP change, any direction, waits for approval through R-AP, the `hylla_ingest` argument included (DL-483, B2 RULED)** | each scope set and read back on MCP and Tauri; global off + call on → resolves on; project on + call off → resolves off; a temporary project ON resolves on during its period and off after; an MCP global or project change, ON or OFF, is pending until approved. **At the reader, L7a (2e), owed by L7a and listed here (L7a lands after L5d):** global OFF + project ON → at D1's second commit a changed `links-to` target makes one owed row; an expired temporary project ON → the next ingest makes none; a live temporary project OFF over a permanent project ON → none (F20). **The call-scope reader cases (an MCP `hylla_ingest` carrying the argument runs no doc → doc check until approved) moved to L7a in revision 10, owed by L7a: no check exists to run before L7a's trigger** | (1) resolve project before call → the call-off case resolves on → red. (2) **moved to L7a, owed by L7a (revision 10)**. (3) apply an MCP "OFF" before approval → the pending test reads OFF → red. (4) ignore a temporary value's end → it still resolves on after its period → red. **(5) make L7a's trigger read the global row instead of the resolver → the project-ON case makes no row → red** | **S-SC with R-AP (card `3836e5c2`, RULED)** | Rust |
| **L7s** drift store | `doc_drift` side table (F18) + storage trait ops: record owed, record verdict, accept, fix, **close the windows of every row on a doc at a snapshot (with its version and commit)**, list open, list as of a snapshot, list closed by a snapshot; the state machine with a typed refusal; columns of 2d (window start and end; old/new `version_start` and `region_hash`; DL-217 UUID columns later, by that lane). **No op deletes a row (DL-485 item 4).** Names the seam that closes drift windows in the same transaction as the doc's window close | round-trips on the real SQLite adapter; every legal move succeeds; `drifted → matched`, `drifted → owed`, and a clear with no accept or fix are refused; **window close: a row closed at snapshot S is returned by "as of S−1" with its state unchanged and not by "open" or "as of S"; the storage trait exposes no delete of a drift row** | (1) allow `drifted → matched` → the "never cleared silently" test passes a silent clear → red. (2) make window close delete the row → the "as of S−1" read is empty → red | — | Rust |
| **L5b** doc→code candidates | `hylla-concept::doclink` queue: prefilter with one retry at the ceiling (2a), shared concept, ambiguous mentions; budget report; registers `doc-link-candidate`; **reads every setting through S-SC's resolver (2e)** | seeded vectors → candidates equal exact top-k at threshold; a kind-filtered shortfall triggers exactly one retry at the ceiling and is reported; switch off → empty feed; **L5a's reader oracles (f)-(k)** | (1) flip the threshold compare → red. (2) **L5a's mutation (4) for (f)-(k):** read the global row → red | L1a, L3, L5a | Rust |
| **L5c** doc→doc candidates | same queue, doc-to-doc pairs; reads the doc → doc LLM-pass switch through S-SC's resolver. **Built beside L5b and the drift lanes; waits for no benchmark lane (DL-485 item 2)** | as L5b on D1's and D1d's doc pairs; the doc → doc switch OFF → no doc → doc candidate while doc → code still builds; L5a's reader oracles (f)-(k), for the doc → doc direction | as L5b; plus: read the doc → code switch for doc → doc pairs → the OFF case builds candidates → red | L5b | Rust |
| **L6a** mcp verdicts | three MCP tools (generated docs); `judged-*` and `realizes` verbs; verdict node | scripted agent over the real binary: verdict → `Inferred` edge with provenance; reject kept; a second write refused; re-ingest of the doc leaves the judged link OPEN | put `judged-documents` in the IN class → re-ingest closes the link → red | L5b | Rust |
| **L6b** bench declaration | the `doc-links` workflow and the draft judge prompt, inside the benchmark declaration only | the declaration validates; shipped defaults unchanged; seeding still passes | remove the draft body from the declaration → validation refuses it | L6a | Rust + data |
| **L7a** drift trigger | at ingest end: every drift-checked link (1e) whose linked end's own-change hash (`region_hash`, or the locator-less hash of 2d), name or path changed, or whose linked path id has no open node at the new snapshot → one owed row (F16); a new `version_start` alone is never a trigger; a linked kind with no locator and not on 2d's list → typed error; carry-over keeps the doc's summary; the report's drift section (owed, not run and why); seeds the sure-link minting switch ON; **reads the doc → doc drift switch through S-SC's resolver (2e)** | **L5d's reader oracle** (project beats global; an expired temporary ON stops). **Call scope, owed by L7a (moved from L5d, revision 10), at D1's second commit with a changed `links-to` target:** global OFF + call ON → one owed row; project ON + call OFF → none; an MCP `hylla_ingest` carrying the argument, not yet approved → no owed doc → doc row. **Switch:** after a fresh seed, L2b's, L3's and L4's passes all mint on D1; an install seeded OFF by an earlier build, row unedited (it carries a seed record), flips ON on reseed; an edited OFF row is kept; a row the user wrote before the first seed is kept as edited. **Unchanged re-ingest:** D1's first commit ingested twice → no owed row at all. **D1 second commit:** the changed function's documenting section has one owed row naming the change, summary carried; **a sibling changed in the same file → no row for the untouched function's doc**; the judged-link case has a row marked inferred; a changed function a `realizes` link points from → a row on the doc end (the link's TO end); the renamed-function case has a row naming the closure; **the moved-function case has a row naming the old path id's closure, and the edge re-points**; **a `links-to` target `doc.File` whose section changed → one row; a `links-to` target `doc.Page` whose chunk changed → one row; a `links-to` target `doc.File` whose preamble alone changed → one row; a `links-to` target `doc.File` with no headings whose text changed → one row**; doc→doc off → a changed linked doc makes no row, on → one; a function changed only through its callee → no row | (1) skip `judged-*` verbs in the trigger → the inferred-link case has no row → red. (2) trigger on `content_fingerprint` → the sibling case makes a row → red. (3) treat a closed prior window (or a new `version_start`) as closure → the no-change re-ingest makes rows → red. (4) leave descendants out of a locator-less container's hash → the `doc.Page` case has no row → red. (5) drop the switch from L2b's per-set seeder → the unedited OFF install stays OFF on reseed → red. (6) compute `doc.File`'s own-change hash from its descendants only, ignoring its own `region_hash` → the preamble-only and no-headings cases have no row → red. **(7) L5d's mutation (5): read the global row → red.** **(8) owed by L7a, L5d's former mutation (2): honour the MCP call argument before approval → an owed doc → doc row appears unapproved → red** | L7s, L2b, L2c, L3, L4, L5d, L6a, L11 | Rust |
| **L7b** drift verdict | `hylla_drift_ready` / `_context` / `hylla_submit_drift_verdict` (generated docs); the three outcomes of 2d; restart re-offers owed rows | scripted agent over the real binary: `Matches{false}` → summary kept, row matched; `Matches{true}` → the doc re-offered on the enrichment feed, its file's summary too; `Drifted` → record open, summary kept, doc bytes unchanged; a second verdict refused; kill and restart → owed rows re-offered | on `Drifted`, invalidate the summary too → the "summary kept on drift" assertion fails | L7a | Rust |
| **L7c** drift resolution + report | `accepted` (MCP + Tauri, same power, the user's @id recorded); `fixed` (a changed doc with open drift owes a re-check; `Matches` closes it as fixed, naming the doc change); **a removed doc (DL-485 item 4): the ingest that closes the doc's window closes every drift row on it at the same snapshot, version and commit, through L7s's op, deleting nothing**; every report lists all open drift; the removing ingest's report names the rows it closed; the report's drift section re-readable by snapshot (F22); **open drift on the doc's own reads: `hylla_node_full` and `hylla_graph_nav`**, which answer a snapshot or version query too | accept → record names who and when; edit the planted doc → re-check → fixed; re-ingest of an unchanged doc → the record stays open and is listed; **remove the planted drifted doc (D1 and D1d second commits): a query at the OLD snapshot still returns the doc node and its open drift record (state `drifted`); a query at the NEW snapshot, and one with no temporal argument, return neither; a history query returns the record with its window ended at the removing snapshot, version and git hash; its `owed` sibling is not re-offered; the removing ingest's report names it, the next report does not list it as open**; `hylla_node_full` and `hylla_graph_nav` on a drifted doc show its open record | (1) let a re-ingest of the unchanged doc close the record → red. (2) hide open drift from `hylla_node_full` → the read test fails. (3) hide the open-drift mark from `hylla_graph_nav` → its read test fails. **(4) delete the drift row (or the doc node) on removal instead of closing its window → the old-snapshot query lacks it → red. (5) leave the drift row's window open when the doc closes → the no-temporal-argument query lists drift on a doc that is gone → red** | L7b | Rust |
| **L7d** drift draft | the drift-check task tier and the draft prompt, inside the benchmark and proof declarations only | the declaration validates; shipped defaults unchanged; seeding still passes | remove the draft body → validation refuses it | L7b | Rust + data |
| **R-SP** ingest spend (DL-478 plan; was L5e) | **RULED by the orchestrator: owned by the DL-478 plan.** Declared spend (global, project, temporary, call; DL-483), required per ingest (DL-480 item 7); an MCP change to it, any direction, waits on R-AP; counted from R-L4 `model_calls` rows attributed to the ingest; summary, judge and drift calls all count; at the cap the rest stay owed and are named, and the user is prompted to raise it and finish; **no cap declared → the whole ingest is refused before it starts (DL-485 item 3, Q10)**; a raise requested over MCP waits on R-AP | what this plan needs of it: scripted route at a fixed cost per call, spend = two calls → the third check stays owed and the report names "spend reached"; raise the cap with approval → the third check runs, the first two are not re-run, and no completed summary or verdict is redone (`model_calls` rows read: exactly one call per unit of work); **no cap declared → a typed refusal naming the missing cap, before any write: the corpus, `doc_drift` and `model_calls` read back unchanged, zero model calls** | (1) count judge calls only → the third check runs → red. (2) restart owed checks from the first on a raise → the first two run twice → red. **(3) treat a missing cap as unlimited, or start the ingest and refuse only the model work → the no-cap case writes rows → red** | R-L4, L7b | DL-478 plan |
| **R-L8** judge and drift check on the route | DL-478 plan's L8: the doc-link feed AND the drift-check feed (L7b) through the direct route. **RULED by the orchestrator: R-L8 carries both** | that plan's oracle, covering both feeds; **plus the reader oracle owed for graph reads for the drift-check model (2e; listed under "What R-L8 needs from this plan")**; **plus batching (DL-493, 2b, 2d), per feed: N ready pairs (or owed checks) at budget 4 → fewer than N requests; each pair's content carries a unique marker and each written verdict cites only its own pair's marker; one malformed item in a batch → the others are written at once and only it stays owed, then retried; every request body names only US-hosted providers under the shipped allow-list** | that plan's mutation; plus that reader's: read the global row → red; **plus (a) budget forced to 1 → the request-count check fails; (b) map verdicts by position, not id → the own-marker check fails on a shuffled response; (c) fail the whole batch on one bad item → the bad-item check fails; (d) add a non-US host to the shipped allow-list → the provider check fails** | R-L5, L6a, L6b, L7b, L7d | DL-478 plan |
| **L8s** scorer, sweep, validators | edge-set scorer (unordered and directed); both projections of 5d; offline judge-threshold sweep; retrieval-only arm; drift scorer; **dataset-declaration validator: a pinned commit and a licence record required** | a planted wrong edge drops precision below 1.0; a missing gold file refuses the run; a graphify reversed pair still matches; a function-ended graphify edge maps to its file; the sweep reproduces from recorded verdicts; a dataset with no licence record refuses | compare pairs as ordered → the reversed-pair case misses | LD1 | Rust |
| **L8d** D3 repo | pick one public Python / Go / TS repo with docs; pin a commit; record its licence, in L8s's declaration | L8s's validator accepts the declaration; all its servers start | remove the licence record → L8s's validator refuses | L8s | data |
| **L8g** graphify baselines | recorded fresh `graphify extract` on D1, D1d, D1p, D2 and D3, each at its pinned commit (5c) | each manifest's graph hash matches its stored graph; L8s's projection of each reproduces its `results.json` | change one byte of one stored graph → the hash check refuses | L8s, L8d, LD1 | recorded run |
| **L8q** doc-question key | doc questions → gold code files, for the retrieval-effect metric; check whether any Hylla arm reads link edges (5d) | the h2h harness accepts the key on the pinned tree | a qrel naming a file absent from the tree → refused (confirm the harness checks this; if not, add it here) | L8z, Q6 | data (+ Rust if the check is missing) |
| **L8b** bench runs | two recorded real-model runs on the direct route, through the developer's OpenRouter key (DL-478 item 5): first summarise ALL of D1, D1d, D1p, D2 and D3 (INV-125: candidates wait for every summary; summary models get only the submit tool, DL-480 item 1), then judge, both directions (L5b and L5c, DL-485 item 2), then drift checks on the fixtures' second commits; **turns the LLM pass ON, both directions, for those projects (L5a) and sets each ingest's spend cap through R-SP to the manifest's judge + drift spend** (plus the summary spend; with no cap the ingest is refused, DL-485 item 3); the manifest declares all three spends; **the manifest declares the route's model for each kind of work (summary, judge, drift), and L8b writes all three for the benchmark projects before the first call (DL-480 item 4: a shipped route carries no model)**; **every setting L8b writes goes from the manifest through `hylla-settings`' typed API in the harness's own process, at project scope, never over MCP, so no approval prompt is raised (5e)**; copies each call's cost, model id and verdict into the run directory at run time (audit.db compacts after a declared age, DL-480 item 3); pools predictions with graphify's (L8g) for labelling | each run directory reproduces from its manifest; each run's cost, per kind of work (summary, judge, drift), reads back from `model_calls` rows at run time and is stored in the run directory; a manifest without a declared summary spend is refused before any call; **a manifest missing the summary, judge or drift model is refused before any call; the three models read back from settings.db before the first call and match the manifest; the run records no approval request** | (1) edit a recorded verdict → the reproduce check fails. (2) drop the R-SP spend cap from the ingest → the ingest is refused before it starts → no verdicts → the reproduce check fails. (3) drop the judge model from what L8b writes → no judge verdicts → the reproduce check fails | R-L4, R-L8, **R-SP**, L5a, L6b, L7d, L8s, L8g, LD1 | run |
| **L8l** key grading + spot-check | agent annotators (two families, neither the judge's) propose and grade the key for D1-D3's LLM-tier pairs (DL-485 item 1); a stratified random sample posted to the board in batches for his spot-check; his answers read back and win per pair (5b) | an answer reads back exactly; a sampled pair he has not answered is counted unchecked, never confirmed; κ and his disagreement rate computed from the read-back | treat an unanswered sampled pair as confirmed → the unchecked count goes to zero → red | L8b | Rust (small) + board |
| **L8r** bench results + full report | scores, sweep, retrieval-only arm, drift scores, retrieval effect, cost, tables; **the full report to him with all numbers (DL-484 item 2)**: every score per tier and direction, graphify's on the same sets, the key's spot-check agreement, cost per kind of work, and whether each direction is at parity with graphify | `table.md` and the report regenerate byte-for-byte from `results.json`; the report holds every metric `results.json` holds | (1) change one gold entry → the score changes, and the reproduce check fails. (2) drop one metric from the report → the "every metric" check names it → red | R-L4, L8l, L8q | run |
| **L6c** ship the judge | shipped `doc-links.json` plus its reviewed prompt body; **the LLM-pass switch's shipped default flips ON, per direction, only with his recorded approval on L8r's report at parity (DL-484 item 3)**, through `conffile_verdict` | seeding seeds both; an unedited OFF row flips ON on reseed; an edited OFF row is kept | (1) remove the body → `UnseededPrompt`. (2) drop the default flip from the seeder's set → the unedited OFF row stays OFF on reseed → red. His approval is a process gate the orchestrator checks before landing the flip, not a code check | L8r's report, then his read of the prompt (DL-484 item 2); his approval for the flip (DL-484 item 3) | Rust |
| **L7e** ship the drift check | shipped drift-check task tier plus its reviewed prompt body | seeding seeds both; a fresh install's code change runs a check with no user declaration beyond a route with its chosen model (DL-480 item 4) and a spend cap (DL-480 item 7, DL-485 item 3) | remove the body → `UnseededPrompt` | L8r's report, then his read of the prompt (DL-484 item 2); Q9; R-SP | Rust |
| **L9** FE | links on node and graph views with a tier mark; the LLM-pass switch; the doc→doc drift switch; each setting's scope (global, project, temporary with its end time; DL-483); the open-drift list with its accept action; **open drift on the doc's own node view**, with accept. An MCP-requested change is shown by R-AP's one shared component; L9 builds no approval UI | Playwright on a real backend, plus the real app, seen and read (Rule Zero); a drifted doc's node view names its open record | (1) drop the tier mark's accessible name → the Playwright role query fails. (2) hide open drift from the node view → the node-view query fails | L5a, L5d, L6a, L7c | FE only |
| **L10** GDD | GDD copy mints the same deterministic edges and owes the same drift checks (DL-474); **owns the `doc.File` name defect** (GDD's final path component, `gdd.rs:6246-6251`, vs ingest's root-relative path, `doc.rs:380`) and fixes it to one name; GDD mints the untitled section node as L2d does | GDD-built graph and drift rows equal the ingest-built ones on D1, `doc.File` names included; **GDD's whole-file `region_hash` (`gdd.rs:6267`) equals ingest's `hash_region` over the same bytes (L2c)**, tested, not assumed | (1) skip the link pass on the GDD path → the graphs differ. (2) restore GDD's final-component name → the `doc.File` names differ → red | GDD copy work, L2b, L3, L7a, LD1 | Rust |
| **L11** first-summary order | `waits_for_first_summary` (F15): the frontier waits on `Extracted` `documents`; carry-over unchanged. **Lands before L7a turns links ON** (section 4) | with the sure-link switch ON inside the test: D1 first ingest: a doc section is offered only after the code it documents is summarised; D1 second commit: the doc's summary is carried, not invalidated | (1) put `documents` in `DEPENDENCY_VERBS` → the second-commit doc summary is invalidated → red. (2) **frontier half:** let the frontier ignore `documents` → the doc is offered before its code is summarised → red | F15 ruled, L1a, L2b, LD1 | Rust |

**Order** (two Rust lanes at a time; DL-485 item 2: doc → code links, LLM doc → doc links and the drift checker are built together):
- **No building lane waits on the benchmark.** The only benchmark gates are switching the LLM pass ON by default (L6c: parity plus his approval, DL-484 item 3) and shipping a prompt (L6c, L7e: L8r's full report, then his read, DL-484 item 2).
- Each lane starts the moment its needs have landed and a Rust slot is free (DL-481 item 3). The steps below are the expected sequence, not waves.
- The link chain (L5b → L5c → L6a) and the drift chain (L7s → L7a → L7b → L7c) interleave in the two slots; neither is held for the other beyond a real dependency.

1. L8z ‖ L1a. Each blocker L8z finds takes the next free Rust slot.
2. L0a ‖ LD1.
3. L0b (after L0a's release) ‖ L2a. Then, as slots free: **L7s** (needs nothing; the drift store starts early); L1b once F8 is ruled; **L2c, then L2d** (both edit `builder/doc.rs`, so one after the other; L2d before L2b).
4. L3s ‖ L2b.
5. L3 ‖ L4. As slots free: **L11** (needs only L2b); L3x (after L3, once F25 is ruled); L5a once R-L3 and S-SC with R-AP (card `3836e5c2`) have landed, and after L2b, L3s, L3 and L4, whose readers it moves onto the resolver; L5d once S-SC with R-AP has landed.
6. **L5b ‖ L8s.**
7. **L5c ‖ L6a** (both need only L5b). After L8s: L8d (data), then L8g (recorded runs on D1, D1d, D1p, D2, D3); neither takes a Rust slot.
8. **L7a ‖ L6b.** L7a waits for L7s, L11, L3, L4, L5d and L6a: it turns all three sure-link passes ON.
9. **L7b**, then **L7c ‖ L7d**. L9 (FE) after L7c. R-SP (DL-478 plan) once R-L4 has landed.
10. R-L8 (DL-478 plan), carrying both feeds, both directions.
11. L8b → L8l → L8q → L8r (the full report to him).
12. Then L6c and L7e after his read of the prompts (DL-484 item 2; L7e also R-SP); L6c's default flip only with his approval at parity (DL-484 item 3). L10 when GDD copy work lands.

**What R-L8 needs from this plan, and what it does not**
- It needs L6a and L6b (judge feed, draft prompt) and L7b and L7d (drift feed, draft prompt).
- **It carries the reader oracle owed for graph reads for the drift-check model (2e, revision 10).** R-L8 is where that setting is read, so the scope is proved there, through S-SC's resolver:
  - global OFF + project ON → a drift check on a D1 project is offered Hylla's graph-read tools beside the submit tool;
  - an expired temporary project ON → the next check is offered the submit tool only;
  - mutation: make R-L8 read the global row instead of the resolver → the project-ON check gets no graph-read tool → red.
- The route itself (R-L1, R-L2, R-L5) is proven on existing work by R-L9: summaries, concept extraction and concept verdicts.
- DL-478 item 5's fourth kind of work, doc-link edge work, is proven by L8b's two runs, judge and drift check both.

**DL-475 item 3 is superseded by DL-485 item 2** ("I don't see any reason to wait ... build and do it all at once"). L5c no longer needs L8g or any benchmark lane. Its links are scored in L8b's same runs as doc → code.

**Crates touched:** bage (L0a, L0b); `hylla-model` (L1a, L2a, L11); `hylla-settings` (L2b's switch, L2c's unit-rule row, L3s, L5a, L5d, L7a's seed); `hylla-storage` (L7s trait ops); `hylla-storage-sqlite` (L2a column, L7s table, verb classes); `hylla-test-support` (verb mirror); `hylla-search` (weights); `hylla-ingest` (L2b, L2c, L2d, L3, L3x, L4, L7a, L7c's window close, report); `hylla-enrich` (L7b re-offer, L11 frontier); `hylla-doc`; `hylla-concept` (new `doclink` module, F3); `hylla-mcp`; `hylla-cli` (L5d call flag); `app/src-tauri` (setters in L5a, L5d, L7c); `hylla-workflow/definitions` (L6c, L7e only); `hylla-bench`; `app/` (L9); `hylla-gdd` (L10 only). No route code: that is the DL-478 plan's.

**What every lane leaves alone**
- `DEPENDENCY_VERBS` membership: no lane adds to it (section 4).
- Any shipped prompt body or shipped doc-link or drift workflow, until L8r's report and his read (DL-484 item 2, DL-423 item 5).
- The default of the LLM-pass switch: OFF until L8r shows parity and he approves (DL-484 item 3); only L6c flips it.
- Cross-artifact link edges: none. An external target is data with its `as_ingested_id` (DL-484 item 1).
- Any delete of a node, edge or drift row on a removal (DL-485 item 4).
- `hylla-gdd`, until L10.
- Concept refine semantics, beyond read-only evidence.
- `veracity`: no doc-link or drift lane writes it.
- The doc's own bytes: no drift lane writes a doc.
- Route code: the DL-478 plan owns it.
- An approval prompt or a scope store of its own: R-AP and S-SC are shared (2e).

---

## 8. Forks the orchestrator rules (recorded, with recommendation)

- **F1 Verbs:** the table in 1e, all family `depends_on`. Rename DES-115's `implements` to `realizes`.
- **F2 Ordering needs `Extracted`:** one seam (L1a).
- **F3 Home of the LLM pass:** a `doclink` module in `hylla-concept`.
- **F4 Code-span paths are sure links; a line suffix lands on the file.** Line numbers go stale (HYLLA §12).
- **F5 Gold method:** pooled judgments; agent annotators from two model families, both different from the judge's, propose and grade the key; κ reported; **he spot-checks a sample and his answer wins per pair (DL-485 item 1, Q6)**.
- **F6 Granularity:** links start at the narrowest `doc.Section`. No paragraph nodes now.
- **F7 Link resolution is a declared, seeded rule set.** Rec: ship the GitHub convention as a seeded, versioned rule set in settings.db. Rejected: one compiled convention (a repo written for Obsidian or MkDocs gets wrong links, silently).
- **F8 GDD tier under DL-474** (INV-063 already decides it). Rec: no tier stays `Inferred` and does not order; agent `EXTRACTED` on a dependency verb is REFUSED.
- **F9 Tier in the verb, not an owner column.** Rec: distinct `judged-*` verbs. Rejected for now: an edge-owner column.
- **F10 Drift record, not refutation, not `review_due`.** `mark_refuted` clamps `veracity`; a changed linked node is not refuted (DL-245). Revision 3's `mark_review_due` with link crossings is retired: DL-479 replaces flag-and-bubble with check-then-record.
- **F11 retired.** Revision 3's re-queue of judged pairs onto the judge feed is gone: DL-479's drift check already runs on every changed pair, and re-judging would spend twice.
- **F12 Benchmark route:** L8b runs on DL-478's direct route.
- **F13 gopls name format:** declare `symbolStyle: Package`.
- **F14 Result cap is declared data per server**; a missing cap means `cap_unknown`, no edge.
- **F15 `documents` waits for a first summary but never invalidates one.** Rec: split the frontier predicate from carry-over (section 4). Rejected: `documents` in `DEPENDENCY_VERBS` (throws a doc's summary away on every code change, against DL-479 item 1); no waiting at all (a doc's first summary would be written without the code it describes).
- **F16 Drift trigger = the linked node's own change or closure.** Rec: its `Locator.region_hash` changed, its name or path changed, or **it closed: the linked path id has no open node at the new snapshot** (removed, or moved or renamed to another path id). **Its old window closing is NOT closure**: every re-ingest opens every node at the new snapshot and `apply_node` closes the prior window every time (`builder/code.rs:791`, `builder/doc.rs:389`, `apply.rs:4175-4209`, `carryover.rs:104-106`). **The new `version_start` in `doc_drift` is a record of the version checked, never a trigger.** **RULED by the orchestrator (target with no locator):** a node with content and no locator (`doc.Chunk`) uses its `content_fingerprint` as its own-change hash (with no locator it folds only kind, name and content, `node.rs:72-80`, `:104`); a container with no locator (`doc.File`, `doc.Doc`, `doc.Page`) changed when its own fingerprint or any descendant's own-change hash (via `contains`) changed; any other locator-less kind is a typed error. **Revision 7:** that rule misses Markdown bytes outside every section (preamble, a file with no headings: `doc.rs:315-324`, `:341`), so `doc.File` gets a whole-file locator (L2c) and its own-change hash becomes its `region_hash`; the rule stays for `doc.Doc` and `doc.Page`. Rejected: `content_fingerprint` (folds in whole-file hashes and byte offsets, `node.rs:97-102`, so a sibling's edit or a shifted offset would owe a check on every doc linked into the file). Rejected: its transitive dependencies (a leaf change would check every doc linked anywhere above it, and the linked code's own text did not change).
- **F17 `summary_stale` is part of the check's verdict.** Rec: the model that read the change says whether the doc's summary is now wrong. Rejected: deterministic "stale whenever the code's summary changed" (re-summarises on any wording change; and judged links feed no summary context, so the rule cannot apply to them).
- **F18 The drift record is a corpus side table** (`doc_drift`), narrow typed ops. Rejected: a column on `nodes` (one doc can drift against several changes at once); a versioned edge (drift is a state with a lifecycle, not a relation).
- **F19 Fence info strings map through declared data**, seeded from Linguist aliases with the URL beside it. Rejected: compiled aliases (HYLLA §1); bage's canonical names only (misses `rs`, `py`, `ts`, `js`). If bage later ships a cited alias registry, the seed may point at it instead.
- **F20 Scope precedence. RULED by the orchestrator (revision 9): per call, then project, then global; at each level a live temporary value beats the permanent one.** The most specific declaration wins. DL-360 item 2 leaves scope precedence open in general (RECOVERY Q2). Rejected: temporary above call (a stated period would override the one run the user asked for by name). The rule belongs to S-SC, for every setting, not to one switch.
- **F21 Hidden judged links still get drift checks.** DL-479 says every linked doc; a hidden link is still a link.
- **F22 The drift section is re-readable by snapshot.** Checks finish after the ingest call returns.
- **F23 One sure-link minting switch for L2b, L3 and L4**, seeded OFF, turned ON by L7a's seed. Rejected: one switch per pass (three seeds to flip in one change, and a pass left OFF by mistake is silent).
- **F24 How a section with sub-sections stops embedding its children's bytes (L2d; DL-377). RULED by the orchestrator (revision 10): a.** A parent section embeds only its own bytes; a sub-section's bytes are embedded once, in the sub-section. L2d no longer waits on F24. Unit rules key on kind, and a leaf and a parent section are both `doc.Section`.
  - **a. RULED: a parent section embeds only its own bytes**: from its heading to its first sub-section's start. Every byte stays behind exactly one content row, and a parent's lead text is searchable before its summary exists. Costs: the embed input is no longer the exact locator span (`node.rs:575-578`), so it needs a declared narrowing; L2d names the seam.
  - **b. Rejected: a section with sub-sections is a container** (embeds only its summary, DL-377 item 1). Costs: a unit rule keyed on more than kind, and a parent's lead text is not vector-searchable until summarised (DL-377 item 3 says so where a user meets it).

- **F25 The artifact prefix of an external target's `as_ingested_id` (L3x; DL-484 item 1). For the orchestrator to rule.** An id is `<artifact_id>@<branch>/<path>/<names>` (`ids.rs`), and the artifact id is whatever the ingest that minted it was given. So "the id it would have if ingested" needs a rule for what artifact id that ingest would use.
  - **a. Rec: the package's registry coordinate and its locked version** (for example `crates.io/serde@1.0.210`), read from the lock file the fixture's language uses. Which part fills the `@<branch>` slot (the version, or a fixed branch with the version in the artifact id) is part of this ruling. A standard-library item uses its toolchain's name and version. The rule is declared data per language, seeded, never compiled. Cost: a dependency ingest must be given the same id to match; L3x's oracle proves that by ingesting the package under it.
  - **b. The package's source path as the language server reports it.** Rejected: machine-specific (a cargo registry cache path), so not the same on two machines.
  - **The developer's, if it reads as DL-484 item 1's scope** ("as if we were ingesting it into Hylla itself" may assume a naming he has in mind).

### Ruled by the orchestrator (revision 5)

- **R-L8 carries the drift-check feed too.** The DL-478 plan's R-L8 runs both the doc-link judge feed (L6a, L6b) and the drift feed (L7b, L7d) on the direct route. Its oracle covers both.
- **The DL-478 plan owns the declared ingest spend.** This plan's L5e moves there, written R-SP here. L7a's report and L7e's oracle depend on it; this plan builds no spend code.
- **DES-115's doc-side `implements` becomes `realizes`**, already in 1e's verbs. A SPEC DES-115 edit is owed: the rename and the `judged-*` verbs. The orchestrator writes it.
- **A SPEC INV-094 carve-out naming DL-479 for docs is owed.** A doc linked to changed code is checked, not re-summarised by propagation (section 4). The orchestrator writes it.

### Ruled by the orchestrator (revision 6)

- **A drift target with no locator** (F16, 2d): a node with content uses its `content_fingerprint` as its own-change hash; a locator-less container (`doc.File`, `doc.Doc`, `doc.Page`) changed when its own fingerprint or any descendant's own-change hash (via `contains`) changed; the typed error only for kinds not on that list. L7a's oracle covers one `doc.File` and one `doc.Page` target.

### Ruled by the orchestrator (revision 7)

- **`doc.File` leaves the locator-less list** once L2c gives it a whole-file locator. The revision-6 rule ("own fingerprint or any descendant") missed bytes outside every section. For the orchestrator to confirm: it amends the revision-6 ruling for one kind.
- **RULED by the orchestrator: MCP setters that turn model spend on take the in-app approval of DL-480 item 5** (2e). **Superseded in revision 8 by DL-483 item 3**, a developer ruling: every MCP setting change, in any direction, needs the approval.

### Ruled by the orchestrator (revision 8)

- **B1: `doc.File` is a container.** It embeds only its summary (DL-377), never its locator span. L2c's whole-file locator is for change detection only, and L2c declares `doc.File` a `container` in the same change (mutation: make it content-eligible → a duplicate whole-file vector → red). **Preamble text and the whole of a heading-less file become their own untitled section node** (L2d): content stored once, embedded like any section, so no Markdown byte is absent from every node (HYLLA §1). L2d's oracle: every byte of D1's preamble and headless files is in exactly one node; mutation: skip the node → red. This closes the outside-the-plan finding of revision 7. The `doc.File` name difference between GDD and ingest is a defect owned by L10, and whether GDD's `region_hash` equals ingest's `hash_region` is L10's to test.
- **B2: DL-483 applies to every setting this plan adds** (2e). Global, per-project and temporary scopes (plus per-ingest where the plan already had it); every MCP-requested change, any direction, waits for in-app approval through the ONE shared component, R-AP. Fixed in 2e, section 6, L5a, L5d, R-SP, L9, F20 and the sure-link switch. L8b writes through the benchmark manifest in-process, never MCP, so it raises no prompt (5e).

### Ruled by the orchestrator (revision 9)

- **S-SC is owned by the board card "Build DL-483: every setting gets global / per-project / temporary scopes…" (`3836e5c2`)**: the shared scope resolver, temporary overrides, and the one approval component R-AP. It lands before L5a. The card was not read (`hylla_card_get` refused; DL-455).
- **F20 precedence:** per call, then project, then global; at each level a live temporary value beats the permanent one.
- **A scope is proved where the setting is read** (2e). Every reader resolves through S-SC's one resolver once it lands; the readers of L2b's and L3s's settings move onto it in L5a. L5a and L5d list one oracle per reader and a mutation each (the reader reads the global row → red); L5b and L7a close the ones for readers that land after them.
- **DL-377 for nested sections is L2d's owned check**: no byte embeds twice across a section and its sub-sections, with a mutation. The mechanism is F24.

### Ruled by the orchestrator (revision 10)

- **F24 RULED (a):** a parent section embeds only its own bytes, from its heading to its first sub-section's start; a sub-section's bytes are embedded once, in the sub-section. L2d builds it and no longer waits on F24. Rejected: (b), a parent section as a container.
- **APPROVED FOR BUILD.** Remaining oracle completeness is enforced per lane by each lane's independent check.

### Developer rulings built in (revision 11: DL-484, DL-485)

- **Built together (DL-485 item 2):** L5c and the drift lanes wait for no benchmark lane; the order (section 7) interleaves them. DL-475 item 3 is superseded.
- **Switch ON (DL-484 item 3):** the only benchmark gate on the LLM pass is its default flip, at parity with graphify and with his approval, in L6c.
- **Spend cap (DL-485 item 3):** no cap → the whole ingest is refused before it starts; raise-and-resume redoes nothing. R-SP owns both.
- **Removal (DL-485 item 4):** no `removed` state; drift rows carry a window and close with their doc's; nothing is deleted (2d, L7s, L7c).
- **External ids (DL-484 item 1):** new lane L3x and `ExternalLink.as_ingested_id`; F25 open for the orchestrator.
- **Gold (DL-485 item 1):** agents propose and grade, he spot-checks (5b, F5, L8l); fixtures D1d (docs only) and D1p (PDF) join D1.
- **Prompts (DL-484 item 2):** L8r's full report, then his read of every prompt, then L6c and L7e.
- **Community weight 0 (DL-484 item 5):** ruled acceptable for LLM-found links (1e).

### Ruled by the orchestrator (fixtures)

- **R1 (qualified spans):** a qualified code span (`units::celsius_to_fahrenheit`, `itoa::Buffer`) is sent to the server as the qualified query (rust-analyzer: exactly one result each, measured); a server without qualified queries uses a declared per-language rule deriving the module or package from the file; an unqualified name with several exact matches stays ambiguous, no edge.
- **R2 (which links decide a check):** a drift check owed by a code change is decided by the links as they stood at the BASE snapshot; a link new in this commit is not checked against this commit's change.

---

## 9. Questions only the developer can answer (DL-471 form)

**Answered, not asked again:** Q1 (DL-479), Q2 (DL-479 item 2), Q3, Q4, Q5, Q7, Q12 (DL-484, card `c698d68e`), Q6, Q8, Q10, Q11 (DL-485, card `defbfc5f`).
**Q9: answered.** His DL-485 answer ("Why don't we build the drift checker at the same time?") puts the drift checker in the same build as the links, so the window Q9 asks about does not exist; any change seen before a check exists is still listed as owed (Rec a) as a safety net.
Each question below keeps its text as asked, with his answer at the top.

**What differed from the card before the answers** (historical, revision 10). Q3-Q7, Q9 and Q11 are unchanged since revision 5, when they matched the card. Revisions 7, 8 and 9 add no question: the MCP-approval fork (2e) is ruled (DL-483), not asked; F20's temporary-scope precedence is RULED by the orchestrator (revision 9); F24 is RULED by the orchestrator, option a (revision 10, section 8). NOT checked against the card's bytes: revision 8's `hylla_card_get` on `c698d68e` was refused again, with the same message ("this serve is not pinned to a card"); `hylla_board_get` is orchestrator-only, so it was not called.
- **Q8, option a, "Means":** the card lacks the later-L8b-re-run clause. The plan's text now reads: "L8s and L8g record the scorer and graphify's doc-to-doc links; then L5c builds Hylla's; a later L8b re-run, with the doc → doc pass on for the benchmark projects only, produces L5c's own scores; it stays off for users until those scores are in."
- **Q10:** the card lacks the paragraph "Narrowed by DL-480 item 7" under "What is asked". With it, b (no limit) and c (a shipped amount) no longer fit the ruling. What is left to answer is a: with no spend declared, drift checks and judge calls are owed and reported, not the whole ingest refused.
- **Q12:** the card lacks the DL-403 item 7 cites. In "Words", *Community weight* ends "Declared per edge kind (DL-402 item 4), shipped as tuned defaults with an optional override (DL-403 item 7)". In "Why", "(DL-402 item 4, refined by DL-403 item 7)".

### Q3. Links that point outside the repo's artifact

**ANSWERED, DL-484 item 1: a, plus ids.** Kept as data on the doc node for MVP; every standard-library or third-party target carries the id Hylla would mint ingesting it, from the language server (1b, L3x, F25).

**What is asked:** a doc in repo A links to a file Hylla holds in another artifact B, or a PDF cites a paper ingested on its own. What should exist?
**Why it matters:** it decides whether Hylla can jump from one repo's docs into another repo's code.
**Words:**
- *Artifact:* one ingested repo, paper or book.
- *Direct edge:* a link from the doc straight to B's node.
- *Through a concept:* both ends point at a shared concept node (SPEC INV-127).

**a. Keep the target as data now; no cross-artifact edge in MVP**
- Means: the link is stored on the doc node (`external_links`) and reported.
- Costs: no click-through from A's doc to B's code.
- Opens: matches DL-476's "inside a repo" scope exactly.

**b. Direct sure edge when B is ingested, matched by version**
- Means: a parsed link or DOI becomes `documents` or `cites` into B.
- Costs: amends how INV-127 is read; needs version matching that does not exist yet (DL-261).
- Opens: citation graphs across papers.

**c. Only through concept nodes**
- Means: the relation shows only as a shared concept.
- Costs: loses an exact, parsed fact.
- Opens: nothing new to build.

**Rec: a for MVP. Ask b again after MVP.**
**Why:** it is what was ruled, loses nothing, and b needs machinery DL-261 found missing.

### Q4. When do you review the two new prompts: the link judge and the drift check?

**ANSWERED, DL-484 item 2: b, with a full report.** After the benchmark, a full report with all numbers (L8r); then he reads every prompt as its template before it ships (L6c, L7e).

**What is asked:** both need new prompts. DL-423 item 5 and DL-479 item 4 say you review them before they ship. Before or after the first benchmark numbers?
**Why it matters:** neither can ship before your review, so this sets when they can.
**Words:**
- *Draft:* used only inside the benchmark and proof runs, never shipped.
- *Shipped:* the default every user gets.
- *Drift check:* the small model that says whether a doc still matches changed code.

**a. Before the benchmark**
- Means: you review both drafts first.
- Costs: you judge them without numbers.
- Opens: the benchmark measures the prompts you approved.

**b. After the first benchmark results**
- Means: the drafts run on the gold set (the judge on D1-D3, the drift check on D1's planted cases). You review them with precision, recall and their failures in hand.
- Costs: one extra run if you change one. Neither ships until then.
- Opens: a review grounded in measured failures.

**Rec: b.**
**Why:** the drafts never ship before your review, and numbers make the review concrete.

### Q5. When does the LLM link pass switch on by default?

**ANSWERED, DL-484 item 3: on by default at parity with graphify, with his approval.** It need not beat graphify yet (2e, L6c).

**What is asked:** DL-475 makes it switchable. What should a new project get, and what must the benchmark show first?
**Why it matters:** the default decides whether most users ever see LLM links, and what they spend.
**Words:**
- *Precision:* of the links it makes, how many are right.
- *Recall:* of the right links, how many it finds.
- *Your earlier ruling:* DL-360 item 6 says doc ingest needs LLM agents to decide the connections, "and that is required".

**a. On once it beats graphify on F1 with precision no lower than graphify's**
- Means: the head-to-head decides.
- Costs: graphify's own precision may be low, so "no lower" could be a weak bar.
- Opens: a claim we can publish (DL-348 item 9).

**b. On once precision reaches a bar you set (for example 0.8)**
- Means: a fixed quality floor.
- Costs: may never be met for doc to code (LiSSA: 0.249 best weighted F1 on small Java projects, 0.081 with large ones).
- Opens: links users can trust without checking.

**c. Off by default; users turn it on**
- Means: no model spend unless asked.
- Costs: most users never see it. Sits badly with DL-360 item 6.
- Opens: ship sooner.

**Rec: a for doc to code. Doc to doc follows Q8.**
**Why:** the head-to-head is already required, and a keeps DL-360 item 6's "required" while numbers set the default.

### Q6. Who decides what the right links are (the gold set)?

**ANSWERED, DL-485 item 1: b.** The orchestrator's agents propose and grade the key; he spot-checks. Fixtures small and fast, docs-only and PDF ones included (5b, F5, LD1, L8l).

**What is asked:** scores need a list of correct links. A model-made list alone would grade a model with a model. Whose judgement is the gold?
**Why it matters:** any number we publish against graphify is only as honest as this list.
**Words:**
- *Gold set:* the list of links counted as correct.
- *Annotator:* whoever proposes or checks links.
- *Agreement (κ):* how often two annotators agree beyond chance; 1 is perfect, 0 is chance.

**a. You label a sample**
- Means: agents from two other model families propose; you decide each pair in a stratified sample (about 60 doc sections on D2, D3's sample, plus D1's semantic links), as yes/no questions on the board. Only pairs you decided count.
- Costs: your time: a few hundred yes/no calls, in short sittings.
- Opens: scores we can publish honestly.

**b. Agents label; you spot-check**
- Means: two agent families label everything; you check a random subset.
- Costs: the gold is mostly model-made. A published number needs that caveat.
- Opens: a bigger set, sooner.

**c. Outside annotators**
- Means: paid or volunteer people label.
- Costs: money, recruiting, and an outward-facing step.
- Opens: independence from us.

**Rec: a.**
**Why:** "no model-made gold alone" is the point of a benchmark against graphify, and a sample is enough to bound precision.

### Q7. Where does the D1 test repo live, and is it published?

**ANSWERED, DL-484 item 4: its own repo.** Fixtures are their own repos with exactly known contents, one per MVP language plus a mixed one, several commits each, proving windows and incremental re-ingest before dogfood (5b, LD1).

**What is asked:** the benchmark needs a small purpose-built repo (D1). A new public repo is an outward action only you can take.
**Why it matters:** others can rerun the benchmark only if they can get D1.
**Words:**
- *Fixture:* a small repo made only for tests.
- *Publish:* make it public on GitHub.

**a. Inside this repo, private, for now**
- Means: D1 lives under the benchmark's fixtures here.
- Costs: others cannot rerun the benchmark until it is published.
- Opens: no outward step now.

**b. A new repo in the `hylla-fixture` organisation**
- Means: like `hylla-fixture/e2e-seed`. You create it and set who sees it.
- Costs: an outward action, and a second place to keep in sync.
- Opens: reproducible by anyone with access.

**Rec: a.** Publish later with the results, when you choose.
**Why:** it needs no outward action now and loses nothing.

### Q8. What must exist before LLM doc-to-doc links are built?

**ANSWERED, DL-485 item 2: neither a nor b. Nothing.** Doc → code links, LLM doc → doc links and the drift checker are built together; only switching the pass ON waits (DL-484 item 3). Supersedes DL-475 item 3 (2a, section 7).

**What is asked:** DL-475 item 3 says "built only after the doc-link benchmark against graphify". But the benchmark cannot score Hylla's doc-to-doc links until they exist. Which reading?
**Why it matters:** read strictly, the feature can never be built.
**Words:**
- *Baseline:* graphify's doc-to-doc links, recorded on the same commit.
- *Built:* the code that makes these links lands.
- *Switched on:* a project actually gets them.

**a. Built after the harness, the gold set and graphify's baselines exist; on only after Hylla's own numbers**
- Means: L8s and L8g record the scorer and graphify's doc-to-doc links; then L5c builds Hylla's; a later L8b re-run, with the doc → doc pass on for the benchmark projects only, produces L5c's own scores; it stays off for users until those scores are in.
- Costs: the benchmark is "done" in two steps.
- Opens: the only order in which Hylla's links can be measured at all.

**b. Built only after a full benchmark run with Hylla's doc-to-doc links scored**
- Means: as written, strictly.
- Costs: impossible as stated: nothing to score yet.
- Opens: nothing a can't.

**Rec: a.**
**Why:** no doc-to-doc LLM link reaches a user without a measured comparison to graphify, and it is the only order that can run.

### Q9. Until the drift-check prompt ships, what happens when code under a sure doc link changes?

**STILL OPEN.** Not answered by DL-484 or DL-485. Built as Rec a until he rules.

**What is asked:** DL-479 says every linked doc is checked, and the check's prompt waits for your review (Q4). Sure doc links (Markdown links, code names) can land before that. What happens in between, and for a user who declares no model for the check?
**Why it matters:** DL-479's broken-if is "a code change leaves a linked doc unchecked".
**Words:**
- *Owed check:* a check recorded as due, kept across restarts, not yet run.
- *Sure link:* found by parsing, not guessed by a model.

**a. The check is owed and reported**
- Means: every such change records an owed check. Each ingest report lists it as "owed, not run", with the reason. It runs once a check is declared or shipped.
- Costs: owed checks can pile up until then.
- Opens: sure links land early; nothing is silently unchecked. It works the way unsummarised nodes wait on the summary feed today.

**b. Sure doc links stay off until the check ships**
- Means: the link pass is switched off in shipped defaults until L7e lands.
- Costs: no doc links for anyone, you included, until after your prompt review.
- Opens: no owed backlog.

**c. Run the draft prompt in the meantime, labelled draft**
- Means: checks run on the unreviewed prompt; each record says "draft prompt".
- Costs: breaks "you review before it ships" (DL-423 item 5).
- Opens: real results sooner.

**Rec: a.**
**Why:** it keeps every change visible and checked as soon as a check exists, without shipping an unreviewed prompt.

### Q10. What does an ingest do when no spend is declared?

**ANSWERED, DL-485 item 3: none of a, b, c. The whole ingest is refused before it starts.** Caps are built, proven and hardened: a hit cap, raised with his approval, finishes the run without redoing completed work (2d, R-SP). The Rec below (a) is superseded.

**What is asked:** DL-479 item 5 counts check cost toward "the ingest's declared spend". No such declaration exists yet; the DL-478 plan builds it (R-SP). When a user has declared none, what happens to drift checks and judge calls?
**Narrowed by DL-480 item 7** ("a declared spend cap is required per ingest"): b and c below no longer fit that ruling. What is left is a: confirm that, with none declared, the model work is owed and reported rather than the whole ingest refused.
**Why it matters:** this is where model money is spent without the user watching.
**Scope:** drift checks and link-judge calls only. Summaries are not covered by this question, and are unaffected until you rule otherwise.
**Words:**
- *Spend:* the money (or tokens) an ingest may use on model calls.
- *Owed:* recorded as due, reported, run later.

**a. No spend declared → no drift checks or judge calls; they are owed and reported**
- Means: like embeddings, Hylla chooses no amount (DL-161). The report says "no spend declared". Summaries run as today.
- Costs: a first-time user must set a number before any check or judge runs.
- Opens: no surprise bills from this feature.

**b. No spend declared → no limit**
- Means: every owed check and verdict runs.
- Costs: a large repo can spend a lot in one ingest, unwatched.
- Opens: nothing to set up.

**c. A shipped default amount**
- Means: Hylla ships a number, changeable in settings.
- Costs: a number Hylla chose, for money that is the user's.
- Opens: works out of the box, bounded.

**Rec: a.**
**Why:** it matches how Hylla treats models and keys: the user declares, Hylla enforces and fails loud.

### Q11. A doc with open drift gets deleted (or its branch closes)

**ANSWERED, DL-485 item 4: none of a, b, c as written. Nothing is deleted.** The doc's node and edges close their window at the removing version, git hash and snapshot and stay in history; an open drift record closes with the doc's window at that point and stays queryable in history (2d, L7s, L7c). The `removed` state of Rec a is dropped.

**What is asked:** a doc carries an open drift record. Then the doc is deleted, or the branch it lives on closes. What happens to the record?
**Why it matters:** DL-479 item 6 says a flag is "never cleared silently" and leaves only by a fix or your accept. A deleted doc can be neither fixed nor usefully accepted.
**Words:**
- *Open drift:* a record that says the doc no longer matches its code, not yet fixed or accepted.
- *Removed:* a third way out, only for a doc that no longer exists.

**a. Close the record as "removed", naming the change that removed it, and report it once**
- Means: the record's state becomes `removed` and names the snapshot that deleted the doc. The next ingest report lists it once.
- Costs: one more state in the drift table.
- Opens: nothing is cleared silently, and the open list stays true.

**b. Keep it open until you accept it**
- Means: the record stays listed as open, on a doc that no longer exists.
- Costs: every report lists drift on docs that are gone, for ever, until you act.
- Opens: nothing closes without you.

**c. Close it silently with the doc**
- Means: the record goes with the doc.
- Costs: breaks "never cleared silently" (DL-479 item 6).
- Opens: nothing to build.

**Rec: a.**
**Why:** it keeps DL-479 item 6's rule (named, reported) without listing drift on docs that no longer exist. L7s and L7c build it as the Rec, marked pending this answer.

### Q12. Does "a found connection is never weighted to zero" (DL-360) cover community-detection weights for LLM-found links?

**ANSWERED, DL-484 item 5: a.** Community weight is separate from a found connection's weight; LLM-found links may carry community weight 0 (1e).

**What is asked:** DL-360 item 4 says a found connection is never weighted to zero. Today six link kinds sit at 0.0 in community detection, for grouping only. This plan gives LLM-found doc links 0.0 there too. Does your ruling cover that weight?
**Why it matters:** the plan reads your ruling as binding the connection weight only. That reading is an inference: the ruling separates the connection weight from `veracity` and `activation`, and names no grouping weight.
**Words:**
- *Connection weight:* how strongly an edge counts, raised and lowered over time (DL-360 item 4).
- *Community weight:* how much an edge pulls two nodes into the same group when Hylla clusters the graph. Declared per edge kind (DL-402 item 4), shipped as tuned defaults with an optional override (DL-403 item 7).

**a. No: grouping weight is a separate declared setting**
- Means: LLM-found links keep 0.0 for grouping; their connection weight is never zero.
- Costs: LLM-found links never shape the groups unless a user changes the setting.
- Opens: groups built only from links the artifact states.

**b. Yes: no edge kind is ever 0.0, grouping included**
- Means: LLM-found links, and the six kinds at 0.0 today, get small non-zero grouping weights.
- Costs: guessed links pull groups; the six existing weights change too.
- Opens: one rule for every weight.

**Rec: a.**
**Why:** grouping weight is already a separate declared setting (DL-402 item 4, refined by DL-403 item 7), and a user can raise it. Until you answer, 1e marks this as an inference.

---

## What this pass did not cover

- The DL-478 card's own lane oracles: not read beyond its lane list. The orchestrator ruled that R-L8 carries the drift feed and that plan owns the spend (section 8); that plan's card is not yet updated by this pass.
- Locator-less doc kinds are measured (section 0: `doc.File`, `doc.Doc`, `doc.Page`, `doc.Chunk`). A declared directory container as a `documents` target: not measured; if it has no locator and is not on F16's list, L7a's typed error names it.
- The sure-link switch reaches installs only through its own per-set seeder (section 4); whether a single-row seed set fits the existing seeders' shape was not read. L2b builds it.
- Whether the doc → code judge on the direct route should read graph tools at all, or be fed its pair like the drift check: not measured. DL-480 item 1 permits reads for doc-link work; 2b keeps them.
- The DL-478 card's text was not updated by this pass: DL-480 item 2 (in-process tools) and item 7 (raise-and-resume) are R-L5's and R-SP's to carry there.
- The DL-478 plan's lane name for the declared spend: not read. This plan writes it R-SP (ruled to that plan, section 8).
- Context7 was not reachable (unauthenticated). Server facts come from each server's own docs and source. Linguist's `languages.yml` was not re-fetched; L3s cites it at seed time.
- `tsc --lsp` (TypeScript 7) `workspace/symbol` behaviour and cap: not checked. L0b checks it.
- basedpyright: assumed to keep pyright's provider; not checked.
- `pdfium-render` link behaviour checked by signatures only, not run.
- Whether current main still fails on the h2h harness's TOML: not run (L8z). The CLI layer that reads it is measured (section 0).
- Whether `hylla_search` reads link edges: not checked (L8q).
- How many graphify `md → *` edges end on a node with no `source_file`: not measured.
- graphify's doc-extraction cost on this repo: not measured.
- The cost of re-resolving every doc each ingest on D2: not measured. L3 measures it; if it is too slow, options go to the orchestrator, never a silent skip.
- The repo measurements in section 0 are the first pass's; not re-measured.
- CoEST and TransArC dataset URLs: not fetched. The order-swap detail in arXiv 2506.06331 and 2502.11371: abstracts read only.
- HTML: bage parses it, but whether it counts as a doc kind was not decided here.
- Readers that branch on a `doc.File` locator: not audited. The production sites that name the kind are `plan.rs:379-384`, `policy.rs:195`, `:214`, `god_nodes.rs:46`, `evict_inventory.rs:363`, `:741`, `prompts.rs:151`, `ingest.rs:64`, `gdd.rs:6206`; none was read for locator use. L2c names each and runs the whole workspace.
- Whether a PDF page's chunks hold every byte of its text (the `doc.Page` rule assumes so): not measured.
- Board card `c698d68e` was not read: `hylla_card_get` refused again (section 9).
- S-SC with R-AP is RULED to card `3836e5c2` (section 8), but that card was not read (`hylla_card_get` refused). Whether its scope covers every setting this plan adds, the per-call scope and a value that expires during an ingest: not checked.
- Whether tree-sitter-md's synthetic preamble section spans only the preamble or the whole document: not measured. L2d takes the span from the first heading section's start, so it does not depend on the answer.
- Whether a GDD-minted `doc.File` (whole-file locator) reaches the embedding plan today, and so may already embed its whole file: not measured. L2c's container rule covers it by kind either way.
- Whether a `doc.Section` with sub-sections embeds its children's bytes twice today: read, not run (section 0 "Found while reading"). L2d's check owns it; F24 (RULED a) is the fix.
- Reader oracles: revision 10 adds them for `initialization_options` (L5a (m), (n): read by `declared_language_servers` and `language_servers` when each ingest builds its server list), `workspace_symbol_cap` (L5a (l): read by L3's `cap_reached` / `cap_unknown` rule at lookup time) and graph reads for the drift-check model (R-L8). The ingest spend's reader oracles are R-SP's, in the DL-478 plan; not written here.
- Whether any other code reads `initialization_options` beyond the two readers named: found by search, not proven absent (HYLLA §12). L5a's independent check confirms it.
- Whether a numeric setting's reader (k, its ceiling, the thresholds, the budget) can show a project value on D1 with a visible difference: not measured. L5b picks values that change D1's result and says so in its oracle.
- **Revision 11, not measured:** how each MVP server returns dependency symbols for L3x's external lookup (L0b's probe owes it); whether today's removal path closes a doc node's window or evicts it (the `apply.rs` evicted-node probe was not read for this; L7c's old-snapshot oracle covers the doc node as well as its drift row, so a delete turns it red); whether the existing ingest tests already declare anything R-SP's required cap can read (R-SP's).
- F25 (external id artifact prefix) is open for the orchestrator, possibly the developer's. Q9 is open for the developer.
- Rustdoc intra-doc links inside code comments: out of scope. A block's doc comment belongs to that block (DL-423 item 4); its drift is DL-421 item 4's score.

---

## Changelog

### Revision 2 (after the "NOT SOUND" review)

1. **Re-ingest ownership** (finding 1): LLM links get their own verbs; every verb is classified IN or EXCLUDED with its self-test mirror by the lane that emits it (1e, F9).
2. **Community weights** (2): every new verb is weighted (sure 1.0, LLM and candidate 0.0) with the test guards; `communities.rs:299` and `refutation.rs:384-389` reclassified as test-only readers.
3. **Prompt before shipping** (3): the workflow and draft prompt stay in the benchmark declaration (L6b); the shipped definition lands with its reviewed body (L6c).
4. **Review mark** (4): `mark_refuted` replaced by `mark_review_due` with a declared policy, a consumer, a both-ways crossing rule, and a `veracity`-unchanged oracle.
5. **Tier check's reach** (5): GDD's `Inferred` default and the two test helpers named; GDD tier decided as F8 (L1b).
6. **Language servers** (6): per-server defaults and caps cited; settings in the declared server definitions; a limit-hit result is undecidable; an extraction rule for spans and fenced blocks.
7. **Lane splits** (7): L0a/L0b, L1a/L1b, L2a/L2b, L5a/L5b/L5c, L6a/L6b/L6c, L7a/L7b.
8. **DL-384 item 3** (8): DL-478 makes the direct route the recommended one; lane LR added; HYLLA §1 omission noted.
9. **Benchmark** (9): L8z first; fresh recorded `graphify extract`; unordered pairs; edge-set scorer and threshold sweep named as new code; gold rules and Q6; D1 publishing as Q7.
10. **DL-475 item 3** (10): wording kept; graphify's doc-to-doc baseline is a hard dependency of L5c; the reading is Q8.
11. **Declared resolution** (11): F7 records the DL-402 vs DL-348 item 1 fork; re-queue spend is a declared policy (F11).
12. **Smaller** (12): anchors from current heading text; both grammars for reference links; grow-k rule; `external_links` typed field; LiSSA numbers exact; refine never waits; URLs; bage's `tree-sitter-md` range in L0a.

### Revision 3 (after the second review)

1. **A1 L8z premise:** the three runs blocked for three reasons, read from their bytes. L8z is "re-run on current main, then fix each blocker, one seam each". Owner: card MEDIUM-14.
2. **A2 `initialization_options`:** the column exists but no seeded server sets one. New lane L3s.
3. **A3 gopls name format:** `symbolStyle` declared `Package` (F13). L0b's probe records each server's name format.
4. **A4 result cap:** a declared `workspace_symbol_cap` per server; a missing cap is `cap_unknown` (F14).
5. **A5 order and needs:** L1b after L1a once F8 is ruled; D1 its own lane LD1; LR removed; L9 after L7b; L0a releases bage before L0b.
6. **A6 lane split and mutations:** L8a split into L8s, L8g, LD1. Every lane has a named mutation.
7. **A7:** `max_link_crossings` seeded at 1; the 1e table gains a Family column.
8. **A8 benchmark:** lanes L8d, L8l, L8q; the 5d projection specified for both systems; retrieval-only arm; optional directed comparison.
9. **DL-478 plan:** the doc-link judge on the route is R-L8; thresholds use R-L3's store; cost uses R-L4; L8b's runs double as R-L9's doc-link proof.
10. **Also fixed:** grounded at `bd2678b76`; Q1 marked not ruled.

### Revision 4 (after the third review; DL-479 built in)

1. **DL-479 replaces the flag-only design.**
   - Removed: 2d's "an `Inferred` link never … re-summarises"; Q1 "not ruled"; "a new summary also clears it"; "Off: nothing is generated or re-queued"; `mark_review_due`, `max_link_crossings` and the review policy; F11's re-queue.
   - New 2d: owed check → typed verdict (`Matches { summary_stale }` | `Drifted`) → re-summarise only a matching, stale doc; a drift record in a real side table (`doc_drift`), never a metadata bag; doc never rewritten; flag leaves only as `fixed` or user-`accepted`; the report lists drifted docs, all open drift, checks run and not run; cost counts toward the declared spend.
   - New 2e: doc → doc checks opt-in at global, project and call scope, same power on app, MCP and CLI; LLM links checked and marked "inferred link".
   - Section 4 rewritten: `documents` does NOT join `DEPENDENCY_VERBS`, because carry-over would discard the doc's summary before its check. The frontier and carry-over split (F15, L11).
   - New lanes: L7s (store), L7a (trigger), L7b (verdict), L7c (resolution + report), L7d (draft), L7e (ship), L5d (switch), L5e (spend). New forks F15-F22. New questions Q9 (before the prompt ships) and Q10 (no spend declared). Q4 now covers both prompts. Q1 and Q2 marked answered.
2. **L3s:** `conffile_verdict` replaces a row whose hash equals its recorded `seeded_hash` (`seed.rs:240-243`); `previously_shipped` matters only for a row with no recorded hash. Section 0 and 1b corrected; L3s's oracle uses an install with no seed record.
3. **L2a:** `external_calls` is its own column (`reads.rs:50`, `:1276-1303`), so `external_links` needs a `nodes` migration with NULL read as empty. Mutation is now "a NULL column read as an error instead of an empty list". `hylla-storage-sqlite` added to L2a and Crates touched.
4. **Re-resolution:** every ingest re-resolves every doc's links (section 1). A moved target re-points; a renamed or removed one is named unresolved and owes a drift check. Oracles and mutations added to L2b and L3; D1's second commit plants the cases.
5. **Order:** L6a, then L6b ‖ L7a, then L7b. L8d and L8g after L8s. L8d's licence check is code in L8s, so L8d is data only. L8b and L8r need R-L4.
6. **L8g:** one recorded graphify baseline per pinned commit for D1, D2 and D3; D2's and D3's pools use graphify's predictions from them.
7. **Fence info strings** map through a declared, seeded rule set from Linguist aliases (F19), owned by L3s; bage knows canonical names only (`parser.rs:76-105`). **Grow-k** replaced by one retry at the declared ceiling, justified by exact search's full scan.
8. **DL-360 item 4:** one line in 1e: "never zero" binds the connection weight, not community weight; precedent `community_edge_weights.json:17-22` and the DL-360 item 4 "A DISTINCT AXIS" bullet.
9. **DL-390:** the CLI `--config` TOML layer (`common.rs:180-196`) recorded as a conformance defect, tied to the h2h harness. **L1a** runs the whole workspace's tests; the eight same-named helpers are listed with their measured tiers (only `ready.rs:283` and `hylla-mcp` `enrich.rs:2586` are `Inferred`; `hylla-skill/src/lib.rs:434` and `hylla-mcp/src/tools/skill.rs:1134` are `Extracted`).
10. **Re-grounded** at `5dccf8aa1`.

### Revision 5 (after the fourth review; orchestrator rulings recorded)

1. **R1 drift trigger:** F16 and 2d now trigger on the linked node's own `Locator.region_hash` (`locator.rs:111-113`), a name or path change, or closure. `content_fingerprint` is rejected: it folds in whole-file hashes and byte offsets (`node.rs:97-102`, `carryover.rs:8-9`). Section 0 gains both facts. D1 plants a sibling change in the same file (no owed row). L7a's mutation (2): trigger on `content_fingerprint` → red.
2. **R2 one switch:** L2b, L3 and L4 mint behind one sure-link minting switch, seeded OFF (section 4, 2e, F23). L7a's oracle checks all three passes mint once it is ON, and that an install seeded OFF by an earlier build flips ON on reseed, with and without a seed record. Listed in section 6.
3. **R3:** L7e's oracle reads "beyond a route and a spend" (Q10 a); L7e needs R-SP and Q10.
4. **R4 drift columns:** `doc_drift` records old/new `version_start` and old/new `region_hash` now; the per-version UUID columns come with the lane that lands DL-217 on nodes (no UUID column exists, `schema.rs:144-166`).
5. **R5 drift on the doc's own reads:** `hylla_node_full` and `hylla_graph_nav` (L7c), the app's node view (L9). Mutation in each: hide it → the read test fails.
6. **R6 deleted doc:** new state `removed` naming the removing snapshot, reported once; `owed | drifted → removed`; built as Q11's Rec, marked pending (2d, L7s, L7c).
7. **R7 DL-360 item 4:** the 1e line is now an inference (the ruling names `veracity` and `activation` only) and points at Q12.
8. **m1 moved target:** section 1 now says the moved node's old version closes, so a check is owed. L7a's oracle has the moved case.
9. **m2 L11:** frontier-half mutation added; L11 no longer needs L7a and lands before it; L7a needs L11.
10. **m3 L1b:** also refuses an agent's `EXTRACTED` on `documents`, `links-to`, `cites` (INV-064), by verb name.
11. **m4 L7a:** needs L3 and L4; its oracle tests a `realizes` link.
12. **m5 L8b:** summarises all of D1-D3 first (INV-125); the manifest declares that spend; runs through the developer's OpenRouter key (DL-478 item 5).
13. **m6 spend claim:** re-checked with whole-word matches (`suspend` cannot match) and a spend-limit name search across `crates`, `xtask`, `app/src-tauri/src`: none.
14. **Orchestrator rulings (section 8):** R-L8 carries the drift feed; the DL-478 plan owns the declared spend (L5e → R-SP); DES-115's `implements` → `realizes` with a SPEC DES-115 edit owed; a SPEC INV-094 carve-out naming DL-479 for docs owed.
15. **Section 9:** Q3-Q12 match the board card `c698d68e`. Q10 rescoped to drift checks and judge calls; Q11 and Q12 added.
16. **Re-grounded** at `aed72da56`.

### Revision 6 (after the fifth review; DL-480 built in)

1. **B1 closure:** every re-ingest opens every node at the new snapshot and `apply_node` closes the prior window every time (`builder/code.rs:791`, `builder/doc.rs:389`, `apply.rs:4175-4209`, `carryover.rs:104-106`; new section 0 row). Closure is now "the linked path id has no open node at the new snapshot" in section 1, 2d, F16 and section 6. The new `version_start` in `doc_drift` is a record, never a trigger (2d, F16). L7a gains an unchanged re-ingest (no row) and mutation (3).
2. **B2 targets with no locator (RULED by the orchestrator):** a node with content uses its `content_fingerprint`; a locator-less container (`doc.File`, `doc.Doc`, `doc.Page`) changes with its own fingerprint or any descendant's own-change hash via `contains`; the typed error only for other kinds. New section 0 row; 2d, F16, section 8; D1 plants a `doc.File` and a `doc.Page` target; L7a's oracle and mutation (4) cover both.
3. **B3 L8b:** turns the doc → code LLM pass ON for D1-D3 and sets each ingest's spend through R-SP to the manifest's judge + drift spend; needs R-SP and L5a; mutation (2): drop the R-SP spend → no verdicts → the reproduce check fails (5e too).
4. **B4 L7c:** mutation (3), hide the open-drift mark from `hylla_graph_nav` → its read test fails.
5. **Switch seeding:** L2b builds the switch as its own seed set whose seeder calls `conffile_verdict` (it runs only inside per-set seeders: `composite.rs:125`, `harness.rs:381`, `artifact_type.rs:597`, `lsp.rs:509`, `routes.rs:245`). The artificial no-seed-record case for a set born after v23 is dropped; the remaining no-record row (written by the user before the first seed) is kept as edited. L7a's old mutation (3) replaced by (5).
6. **Order:** step 13's L7e also waits for Q10 and R-SP; a later L8b re-run produces L5c's own scores (step 13, Q8).
7. **DL-403 item 7** cited beside DL-402 item 4 (rulings list, 1e, section 6, Q12).
8. **DL-480:** rulings list; 2b's judge tools in-process, not the lagom MCP unless measured trivial and better and reported first; the drift check gets the submit tool with graph reads off by default; the spend cap is required per ingest, and at the cap the user raises it and owed work resumes (2d spend, R-SP oracle and mutation (2)); L7e's oracle names a route with its chosen model (item 4); L8b copies costs into the run directory because audit.db compacts (item 3); summary models get only the submit tool (item 1). Q10 narrowed by item 7. Section 0's "same pinned tool server" question settled by item 2. **Open, the developer's (it touches DL-480 item 5's scope):** whether L5a's and L5d's MCP setters, which turn model spend on, take the app approval (2e).
9. **Re-grounded** at `0640b4405`; no cited code changed since `aed72da56`.

### Revision 7 (orchestrator follow-ups)

1. **Markdown bytes outside every section:** preamble text and files with no headings are in no `doc.Section` (`doc.rs:315-324`, `:341`), and the ingest-built `doc.File` has no locator or content (`doc.rs:381-382`). So the revision-6 rule ("own fingerprint or any descendant") missed edits to them. New lane **L2c** gives `doc.File` a whole-file locator from the hashes the builder already computes (`doc.rs:155-158`), the shape GDD's create leg already mints (`gdd.rs:2917`, `:2924`). New section 0 rows; 2d, F16, section 1 (edge start), section 6, the order and crates touched updated. D1 plants a preamble-only edit and a file with no headings. L7a gains both cases, needs L2c, and mutation (6): `doc.File` from descendants only → no row → red. Mutation (4) now covers `doc.Page` only. The false "like a `file.Source` holder" line in 2d is replaced: a `file.Source` holder spans its whole file (`code.rs:764-766`), which the descendant walk did not.
2. **L8b models:** the manifest declares the route's model for summary, judge and drift; L8b writes them before the first call; a manifest missing one is refused before any call (DL-480 item 4). Mutation (3): drop the judge model → no verdicts → the reproduce check fails (5e too).
3. **RULED by the orchestrator: MCP setters that turn model spend on or up take DL-480 item 5's in-app approval** (2e, section 8). L5a and L5d gain the pending-until-approved oracle and a mutation each; both need **R-AP**, the DL-478 plan's approval lane. The orchestrator's quote of the developer was not found in the decisions log or local board notes; DL-480 item 5's text is cited.
4. **Section 9:** lists exactly what differs from card `c698d68e` for Q8, Q10 and Q12. Not checked against the card's bytes: `hylla_card_get` refused ("this serve is not pinned to a card"); `hylla_board_get` is orchestrator-only and was not called. Q10's "the orchestrator updates it" line moved into that list.
5. **Found outside the plan:** preamble and headless Markdown bytes are in no node (HYLLA §1: "no eligible byte may be absent from every node"); GDD and ingest name `doc.File` differently (`gdd.rs:6246-6251` vs `doc.rs:380`), which L10's equality check will meet.

### Revision 8 (orchestrator rulings B1, B2)

1. **B1 `doc.File` is a container (RULED).** It embeds only its summary (DL-377); L2c's whole-file locator is for change detection only. New section 0 rows: no declared unit rule covers a `doc.*` kind (`embedding.rs:1265-1280`), so structural eligibility would embed a located `doc.File`'s whole file (`node.rs:584-600`); the seeded `markdown` entry names `file.Source`, which the Markdown builder never mints (`unit_kind_rules.json:190-205`, `plan.rs:375-384`). L2c now routes `doc.File` to its language's declaration and seeds it a `container`; oracle reads rows (DL-192); mutation (3): make it content-eligible → a duplicate whole-file vector → red.
2. **B1 untitled section node (RULED): new lane L2d.** Preamble text and the whole of a heading-less file become one `doc.Section` with a fixed id segment and non-empty name, no `#section-N` ordinal, so no existing id moves. Oracle: every byte of D1's preamble and headless files is in exactly one of it and the top-level sections. Mutations: skip it → red; give it an ordinal → ids shift → red. Section 1's edge start moves from `doc.File` to it; 1a says no anchor matches it; L2b needs L2d. Closes revision 7's outside-the-plan finding.
3. **GDD:** the `doc.File` name difference is a defect owned by L10 (new mutation (2)); L10 tests that GDD's `region_hash` (`gdd.rs:6267`) equals ingest's `hash_region` (`doc.rs:211-213`).
4. **B2 DL-483 (RULED):** 2e rewritten. Every setting this plan adds has global, per-project and temporary scopes (plus call where it had one); every MCP change, any direction, waits on the ONE shared approval component R-AP. The revision-7 "spend on or up only" rule and its "OFF or down is not covered" line are gone. New shared dependency **S-SC** (the scopes), owner unassigned. L5a now holds every link setting's MCP and Tauri setters, including L3s's, so L3s no longer waits on R-AP. L5a and L5d test each direction and a temporary value's revert. R-SP, section 6, L9 and F20 (temporary precedence, Rec, for the orchestrator) updated.
5. **L8b's surface:** the benchmark manifest, applied in-process by the harness through `hylla-settings`' typed API, never MCP, so no approval prompt (5e, L8b).
6. **DL-481:** cited beside INV-125 in 2a, section 5e. Exact top-k over summary vectors is a real dependency, not a wave; the fast-ingest plan's open Q3 (concepts per subtree) may change INV-125.
7. **Header:** the stale "the decisions log gained DL-480" line dropped. Rulings list gains DL-481, DL-483, DL-377, DL-480 item 6 and HYLLA §1's byte rule.
8. **Re-grounded** at `3b7e8852b`. The code changed since `0640b4405` is board, card and phone-link code, none cited. `hylla_card_get` on `c698d68e` refused again (DL-455: reported, not worked around).

### Revision 9 (blocker: scopes proved where each setting is read; orchestrator rulings)

1. **Blocker fixed: a scope is proved at its reader.** 2e gains "Every reader resolves through the one scope resolver": a reader table (L2b, L3, L4, L5b, L7a and the settings each reads) and the two reader oracles: global OFF (or A) + project ON (or B) → the D1 ingest mints, checks or uses B; an expired temporary value → the next ingest does not. Mutation per reader: read the global row → red.
2. **L5a:** reader oracles (a)-(e) for L2b, L3, L4 (sure-link switch, F7 rule set, `fence_languages`) and (f)-(k) for L5b (LLM-pass switch, k, ceiling, cosine and judge thresholds, budget); mutation (4) per reader. L5a moves the readers of L2b's and L3s's settings onto S-SC's resolver, so it now needs L3 and L4 too. L5b closes (f)-(k), since it lands after L5a.
3. **L5d:** reader oracle for L7a's doc → doc drift switch (project ON beats global OFF; an expired temporary ON stops; a live temporary OFF beats a permanent ON); mutation (5). L7a closes it, since it lands after L5d.
4. **RULED: S-SC with R-AP is owned by card `3836e5c2`** and lands before L5a (header, section 8, order step 5, L5a and L5d needs). R-AP is no longer written as the DL-478 plan's. The card was not read: `hylla_card_get` refused ("this serve is not pinned to a card"; DL-455, reported, not worked around).
5. **RULED: F20 precedence**: per call, then project, then global; at each level a live temporary value beats the permanent one (2e, F20, section 9).
6. **DL-377 for nested sections becomes L2d's owned check.** Oracle: on D1, the byte ranges behind every content row of a section and its descendants are pairwise disjoint (rows read, DL-192). Mutation (3): restore today's whole-span embed for a parent → red. Section 0's note now cites `embedding.rs:1162-1172` and `node.rs:575-578`. The fix's shape is new fork **F24** (Rec a: a parent embeds only its own bytes; b: a parent is a container), the developer's if it reads as DL-377's scope. L2d needs F24.
7. **D1** (5b) gains a two-deep nested-section file, an ` ```rs ` fence and a link that resolves only under a different project rule set, for the new oracles.

### Revision 10 (last reader oracles; F24 ruled; approved for build)

1. **`initialization_options` and `workspace_symbol_cap` readers:** 2e's reader table gains the two existing `initialization_options` readers, `declared_language_servers` (`hylla-mcp/src/tools/ingest.rs:251-301`) and `language_servers` (`hylla-fe-api/src/api.rs:753-851`), and L3's lookup-time read of `workspace_symbol_cap`. L5a gains reader oracles (l) (global cap 100 + a project cap D1's query reaches → `cap_reached`), (m) and (n) (a project rust-analyzer body with `kind: all_symbols` over the global default finds the function only under the project, through MCP and through the app), with mutation (4) for each. L5a's "(in L2b, L3, L4)" now names these readers. The "read at language-server start" line in "What this pass did not cover" is corrected: both are read per ingest, when its server list is built, and the cap at lookup time.
2. **Call scope moves to L7a:** L5d's call-scope reader oracle and its mutation (2) are now L7a's, marked "owed by L7a": global OFF + call ON → one owed row; project ON + call OFF → none; an MCP call not yet approved → no owed doc → doc row; mutation (8). L5d keeps its resolution-level cases.
3. **R-L8:** carries the owed reader oracle for graph reads for the drift-check model, under "What R-L8 needs from this plan", with a read-the-global-row mutation; the reader table lists it.
4. **F24 RULED by the orchestrator: (a).** A parent section embeds only its own bytes; a sub-section's bytes are embedded once, in the sub-section. Recorded in F24 and section 8; L2d no longer needs F24; section 0, 9 and "did not cover" updated.
5. **APPROVED FOR BUILD** — remaining oracle completeness is enforced per lane by each lane's independent check (orchestrator ruling, revision 10). Marked at the top and in section 8.

### Revision 11 (the developer's answers: DL-484, DL-485)

1. **Q8, built together (DL-485 item 2):** every "built only after the benchmark" gate is removed; DL-475 item 3 is marked superseded (rulings list, 2a, section 7, section 8). L5c needs only L5b, reads its own direction's switch, and scores in L8b's same runs (no later re-run). The order is rewritten so the link chain (L5b → L5c → L6a) and the drift chain (L7s early → L7a → L7b → L7c) interleave in two Rust slots; L11 moves to step 5.
2. **Q5, switch ON (DL-484 item 3):** the only benchmark gate on the LLM pass is its default flip, per direction, at parity with graphify plus his approval, in L6c (2e, section 6, L5a, L6c).
3. **Q10, spend cap (DL-485 item 3):** no cap → the whole ingest is refused before it starts, zero mutation, zero model calls; the "owed, no spend declared" Rec is replaced (2d spend, report section, section 6). R-SP's oracle gains the refusal (rows read back unchanged) and mutation (3); raise-and-resume redoes no summary or verdict. L8b's mutation (2) now expects the refusal. The gate's deterministic tier and every test ingest must declare a cap (5e; R-SP moves them).
4. **Q11, removal (DL-485 item 4):** the `removed` state is dropped. `doc_drift` rows carry a window and close with their doc's window at the removing version, git hash and snapshot, in the same transaction; nothing is deleted (2d). L7s gains the window-close op, no delete op, and mutation (2); L7c gains the old-snapshot / new-snapshot oracle and mutations (4) delete instead of close, (5) leave the window open.
5. **Q3, external ids (DL-484 item 1):** `ExternalLink.as_ingested_id`, minted by the builder's own id code from the language server's answer (section 1, 1b). New lane **L3x** with an equality oracle against the third-party package ingested as its own artifact, and three mutations. New fork **F25** (artifact prefix) for the orchestrator. D1 plants a standard-library and a third-party name.
6. **Q6, gold (DL-485 item 1):** agents propose and grade the key; he spot-checks a stratified sample and his answer wins per pair (5b, F5, L8l). New small fixtures **D1d** (docs only) and **D1p** (PDF only) in LD1, in L8g's baselines and L8b's runs.
7. **Q7, fixtures (DL-484 item 4):** each fixture is its own small repo with several commits; he creates the repos (5b, LD1).
8. **Q4, prompts (DL-484 item 2):** L8r writes the full report with all numbers, with an "every metric" check and mutation; L6c and L7e wait for his read of each prompt (2b, 2d, L6c, L7e).
9. **Q12 (DL-484 item 5):** community weight 0 for LLM-found links is ruled acceptable (1e, 2c).
10. **Section 9:** Q3-Q8 and Q10-Q12 marked answered with their DL; **Q9 is still open** (neither ruling answers it) and stays built as its Rec.

### Revision 12 (DL-493: batched requests, US-hosted providers)

1. **Batching (DL-493 item 2, applied to doc-link work):** the link judge (2b) and the drift check (2d) may carry several pairs or owed checks per request, sized by a declared budget. Each item keeps its own fenced context and its own result keyed by id; a bad item fails only itself, stays owed and is retried; the rest are written at once. The one-item mode is compared on D1 in L8b before the shipped budget is fixed.
2. **R-L8's oracle** gains, per feed: fewer requests than items; each verdict cites only its own pair; one bad item fails only itself; the shipped allow-list in every request body. Mutations (a)-(d).
3. **Provider allow-list (DL-493 item 3):** the shipped OpenRouter allow-list is US-hosted providers only, a user setting owned by the route (R-L6); judge and drift calls inherit it (2e). The budgets are the route's settings (R-L5).
4. Rulings list gains DL-493.
