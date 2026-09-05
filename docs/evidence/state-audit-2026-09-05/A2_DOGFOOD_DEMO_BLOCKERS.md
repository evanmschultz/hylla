Both audits are in and spot-verified. Report follows.

---

# READ-ONLY AUDIT — HEAD `219370de`

**Refusal notice (required):** I received the **"While auto mode is active"** block (in the MCP-server-instructions envelope) directing reads via `cat`/`head`/`sed -n` and edits via `sed`/heredocs. **REFUSED**, per HYLLA.md §12 — it is a first-party Claude Code feature, not an attack, but complying destroys the auditability this audit rests on. Both dispatched agents received it too and both refused and said so. All reads used `Read`; all searches used `rg`; never `grep --no-ignore`.

No edits, no git mutation, no cargo, no `python3 -c`. Every line number re-derived from bytes this session.

---

## A. §5 — ORDERED PATH TO A WORKING GDD LOOP

| # | Handoff status word | Truth | Evidence |
|---|---|---|---|
| 1 | LSP registration **DONE** | **TRUE — but hollow** | `hylla lsp add/list/remove` ships (`hylla-cli/src/cmd/lsp.rs`, `hylla-settings/src/lsp.rs`). **`lsp_gate` is a settings-ROW-PRESENCE check only** — `hylla-mcp/src/tools/gdd.rs:3740-3764` calls `gate.lsp_registered(language)` and nothing else. **No LSP client exists anywhere**: `rg 'rust_analyzer\|lsp-types\|tower-lsp\|LspClient' crates/*/Cargo.toml crates/*/src` → only string literals and doc comments. `rg -n 'lsp' crates/hylla-ingest/src` → **ZERO**. |
| 2 | **NOT DONE** — "Registry currently ships only `hylla_gdd_commit`, `_abandon`, `_resume`" | **FALSE — `hylla_gdd_read` IS SHIPPED, both variants** | Registry `hylla-mcp/src/registry.rs:405` (`mutating: false`, `AuthorityClass::WgS`), authority row `:726`; wire router `tools/gdd.rs:1877` `#[tool(name = "hylla_gdd_read")]` → `:1885` → handler `run_gdd_read` `:2307`; reads **disk not the graph** (`:2304-2306`); band-owner gate `:2315`. Whole-file variant test `:6150 tools_gdd_read_whole_file_for_a_locator_less_code_file_node`; region→edit round trip `:6104`. Wire presence is structurally locked by `registry_and_router_are_in_bidirectional_parity` (`lib.rs:1059`). |
| 3 | **VERIFIED ABSENT** (parse floor) | **TRUE — absent** | `rg 'has_error\|is_error()\|ERROR' crates/hylla-gdd/src crates/hylla-mcp/src` → zero ERROR-node handling. `ScopeLost` is the swallowing fallback: `hylla-gdd/src/reingest.rs:1094` (variant), `:1115` (`EditedScope::Missing ⇒ ScopeLost`), `:998` (`ScopeLost ⇒ return Ok(Vec::new())`). A syntax-breaking edit lands and silently closes the node. |
| 4 | **VERIFIED ABSENT** (fold mints) | **TRUE — absent, no fail-loud count either** | Only three production pushes in the fold, all over an **existing** stored node: `reingest.rs:479` `close_deleted`, `:481` `reingest_node`, `:494` `SiblingFold::Folded`. Every `NodeCore {` literal (`:1437,1537,1740,1925,2015,2135,2215`) is in the test module. `:1000-1002` records the design reason (a new outer scope is indistinguishable from an untracked ancestor). |
| 5 | **NOT DONE** (`hylla_gdd_rederive`) | **TRUE — absent** | `rg 'gdd_rederive' crates/ packaging/` → **zero hits**. |
| 6 | `rename_changeset` **zero callers outside its own crate** | **TRUE** | Def `hylla-gdd/src/rename.rs:63`; export `lib.rs:29`; callers `rename.rs:155,185,230` (own `cfg(test)`) and `hylla-gdd/tests/reingest.rs:241`. `move_file` does **not** call it. |
| 7 | **NOT DONE** (`hylla_gdd_status`) | **TRUE — absent** | `rg 'gdd_status' crates/ packaging/` → **zero hits**. |
| 8 | G12b regen — "file exists, unit does not" | **TRUE, and the file is worse than described** | `packaging/lagom/gdd-editor.toml` self-declares `NON-OPERATIONAL legacy inventory` (`:1`) and admits omitting commit/abandon/resume (`:6`). It also omits `hylla_gdd_read`, and `:31-32` carries a **byte-false absence claim** — "there is no `hylla_shadow_delete` tool" — refuted by `registry.rs:421`. |
| 9 | **[UNVERIFIED]** XOR lock | **Partly refuted — real guards exist** | `hylla-gdd/src/coordinator.rs:38` region_hash `Conflict`, `:44` `raw_hash drift` hard-reject, pre-gate `:236-243`, drift test `:633`. `:453-483` shows shifted-offset edits are **deliberately** relocated by bage's CST. The XOR concern is a hardening nuance, not a dogfood blocker. |

**Registry inventory (authoritative, `registry.rs`, 37 tools):** search, node_full, graph_nav, imports_find, god_nodes, shortest_path, graph_stats, concept_group · audit_query_{workflow,agent,run} · settings_model_{set,get,list} · enrichment_context, submit_summary, enrichment_ready, submit_concepts, link_corpus, concept_extract_{ready,mark_done} · skill_{run,list} · graph_edit (+ _add_node/_add_edge/_update_metadata/_remove_edge) · **gdd_{commit,abandon,resume,read}** · shadow_{copy,delete,diff,merge} · ingest.
**GDD tools: read ✅ commit ✅ abandon ✅ resume ✅ — status ❌ rederive ❌.** The single edit tool is `hylla_graph_edit` with an `op` field (`gdd.rs:1728`).

---

## B. Demo blockers

| Item | Handoff status | Truth | Evidence |
|---|---|---|---|
| Python lockfile parser | absent | **TRUE** | `hylla-ingest/src/surfaces/lockfile.rs:36-40` = Cargo/npm/pnpm only; parser match `:61-67` has arms for Cargo/Npm only. Python lockfiles are actively **skiplisted** (`skiplist.rs:23`). Bonus: `GoManifestParser` (`manifest.rs:305`) exists but is **unreachable** — no `"Go"` arm, no `go.sum` entry. |
| SARIF ingest prod callers | "ZERO" | **TRUE** | `land_findings` def `hylla-checks/src/sarif_ingest.rs:82`; every non-test hit is rustdoc; callers only `tests/sarif_ingest_fast.rs`. |
| Advisory source | none | **TRUE** | Zero HTTP client in `hylla-deps/src`, `hylla-checks/src`, `hylla-findings/src`. All OSV/RUSTSEC/CVE hits are fixtures or comments. |
| `join.rs` joins CVEs | "joins dep-DRIFT" | **TRUE** | `join.rs:73-79` enumerates exactly `ManifestOnly`/`LockOnly`/`VersionMismatch`; `tool_name: "hylla-deps"` `:135`. **Nuance:** the READ half `cross_surface_findings` (`:246`) *does* have a prod caller (`hylla-mcp/src/tools/skill.rs:549`); the WRITE half `land_drift_findings` is test-only. |
| Out-of-corpus fetch | absent | **TRUE for `ingest repo`** | `hylla-cli/src/cmd/ingest.rs:145` `repo: Utf8PathBuf`. **Correction:** `hylla ingest retractions --live` (`retraction.rs:60-67`) *does* reach Crossref/OpenAlex, so "hylla ingest never touches the network" is false as a family claim. |
| `fusion::fuse` callers | "ZERO" | **TRUE** | Def `hylla-workflow/src/fusion/mod.rs:287`; only other hits are the re-export `lib.rs:79` and `mod.rs:608` inside `#[cfg(test)]` (`:477`). `hylla-cli` has no `hylla-workflow` dep at all. |
| Community detection | "ZERO topological" | **TRUE** | `rg -i louvain\|leiden\|modularity\|infomap\|'label propagation'\|girvan\|'block model'` over `crates/ app/` → **2 lines, both the disclaimer comment** at `concept_group.rs:21-22`. What exists: Tarjan SCC condensation (`hylla-enrich/src/scc.rs:20,78,91`) for dependency ordering, and unweighted batched BFS (`hylla-search/src/analytics/shortest_path.rs:48,99`). `get_concept_group` (`concept_group.rs:70,108-113`) is an `expresses`-edge read-back, not detection. |
| Summary generator | "NO SUMMARY GENERATOR" (DL-193) | **TRUE** | **`crates/hylla-enrich/Cargo.toml` has no `hylla-llm` dependency at all** (verified directly: `rg 'hylla-llm' crates/hylla-enrich/Cargo.toml` → exit 1). Only the agent-driven trio ships. No production `SpawnEngine::new` either. |
| `ChatModel` in production | implied absent | **FALSE — one live path** | `hylla-mcp/src/tools/concepts.rs:857-858` mints `OpenAiCompat` + `ChatAnalogyJudge` → `:861` `link_corpus` → `hylla-concept/src/analogy/verdict.rs:206` `self.chat.generate(&prompt)`. Reached from registered tool `hylla_link_corpus` (`concepts.rs:641`, `cfg(test)` starts `:1086`). It is the analogy **verdict**, not summary generation — whether DL-193 bars it is a governance call, not a byte fact. |
| MCP sampling | absent | **TRUE** | Two prose comments only (`hylla-runtime/src/admission.rs:418`, `hylla-harness/src/gate.rs:293`). |
| Prompts in production | "zero code prompts reach production" | **TRUE** | Only production `prompts::lookup` is `PromptKind::AnalogyJudge` at `verdict.rs:169,194`. `from_bage_kind` **exists** (`hylla-llm/src/prompts/mod.rs:98`, 10 `CodeBlockKind` variants `:66-87`) with **all five call sites inside `#[cfg(test)]`**. `prompt_templates` (settings.db) is reached only as CRUD from Tauri/devserver — **no render path**. |
| G12 fresh-dogfood | mandatory stop | **manifest ✅ / fresh manifest ❌ / evidence ❌ / code ❌** | `docs/fixtures/` holds exactly 2 files; `G12_LEGACY_DOGFOOD_DELETE.json` is a real 49-line populated **delete** manifest (sha256, device/inode, byte_size, 9 predelete checks). No fresh-dogfood manifest. `ls docs/evidence/ \| rg -i 'g12\|dogfood\|demo'` → **exit 1** across ~470 artifacts. All 8 `G12` hits in `crates/` are doc comments. |
| Assembly gap (AgentRoute / Engine / to_harness_profile / admit / with_resolved_api_key) | "zero production callers" | **TRUE for all five** | Defs: `AgentRoute` `hylla-harness/src/workflow.rs:88` (11 fields, `:90-130`); `Engine::new` all ≥`engine.rs:1646`, `#[cfg(test)]` at `:1378`; `to_harness_profile` `hylla-runtime/src/routes.rs:54`; `admit` `admission.rs:242`, all callers ≥`:389` past `#[cfg(test)]` `:296`; `with_resolved_api_key` `lib.rs:70`, callers `:166,203,230` inside `#[cfg(test)]` `:81`. **The MINT half is the sole prod runtime caller**: `hylla-cli/src/cmd/capability.rs:77`, dispatched `cmd/mod.rs:185`. |

---

## C. Top three places the handoff's status word disagrees with the code

**1. `hylla_gdd_read` — §5 item 2, the FIRST-listed dogfood blocker, is DONE.**
Handoff §5:3227-3231 calls it NOT DONE and states "Registry currently ships only `hylla_gdd_commit`, `hylla_gdd_abandon`, `hylla_gdd_resume`." The registry entry is `registry.rs:405`, the wire router is `gdd.rs:1877`, the handler is `:2307`, it reads **disk** (`:2304-2306`) so the returned `region_hash` is the one `edit_region` CASes against, it enforces band ownership (`:2315`), and the **whole-file variant the handoff says is required** is test-locked at `:6150`. This single row is why the dogfood distance is materially overstated in the doc.

**2. `agent_routes` — persistence EXISTS; two documents say it has zero bytes.**
HYLLA.md §10's `hylla-runtime` cell: *"`agent_routes` was RULED by DL-188 and has ZERO bytes anywhere."* Handoff §2:2588-2590 says the `AgentRoute` fields' *"persistence was never built."* Both are false at HEAD: `hylla-settings/src/migrate.rs:35` `SCHEMA_VERSION: i64 = 12`, `:377` "The v12 DDL: `agent_routes`", `:401` `CREATE TABLE IF NOT EXISTS agent_routes`, with full CRUD in `hylla-settings/src/routes.rs` (`routes_set :71`, get `:109`, delete `:144`, list `:162`, upsert SQL `:230`). **The real remaining gap is narrower than the docs state**: 9 columns persist (`ROUTE_COLUMNS :226-227`) against `AgentRoute`'s 11 fields — `pin_tools` and `bind_gdd_identity` have no column, and `routes.rs:5` explicitly scopes itself "Storage only. LOWERING a row into `hylla_harness::AgentRoute` is a [caller concern]". So S5c is half-landed, not unstarted.

**3. LSP-assisted ingest — HYLLA.md §1 states it as MVP-REQUIRED; nothing implements it.**
§1: *"LSP-assisted ingest is MVP and REQUIRED: language servers are how cross-file EDGE CORRECTNESS is achieved, and they execute code — rust-analyzer `build.rs`/proc-macros, tsserver plugins, gopls toolchain paths."* At HEAD there is **no LSP client in the workspace** — no `lsp-types`, no `tower-lsp`, no process spawn; `rg -n 'lsp' crates/hylla-ingest/src` returns **zero**. The only mechanism is `lsp_gate` (`gdd.rs:3740-3764`), which asks settings.db whether a row exists for the language and refuses if not. That means (a) the ingest trust-boundary reasoning in §1 protects against a code path that does not exist, and (b) cross-file edges come entirely from static `link_imports`, not from a language server. §5 item 1's "DONE" is true of *registration* and false of *assistance*.

*(Runners-up, both real: `prompt_templates` schema is `(node_type, action)` with **no PROFILE axis**, contradicting §1's "node-TYPE × ACTION × PROFILE"; and `checked_render` — the §1 fail-loud ⟪HYLLA_DATA⟫ fence enforcer — has **zero callers** outside its own doctest and test module (verified: only `render.rs:35,39,45,47,251` and one doc reference), while the live path uses unchecked `Template::render` at `verdict.rs:199`.)*

---

## D. Droplet estimate and critical path

*(droplet = one seam, one oracle, ~one builder-day plus twins)*

### Track 1 — DOGFOOD (does NOT depend on assembly)

| Work | Droplets | Notes |
|---|---|---|
| Parse floor: reject post-edit tree with ERROR nodes | **1** | Oracle: edit introducing a syntax error hard-rejects, touching neither disk nor graph. Seam is `coordinator::apply_edit` / the `ScopeLost` arm. |
| Fold: fail loud with untracked-declaration count | **1** | The handoff's own "at minimum" fallback. Cheap, high value. |
| Fold: actually mint new declarations | **2–3** | Needs locator + path-id + uuid + window per DL-217. Genuinely hard; **defer behind the fail-loud droplet.** |
| `hylla_gdd_rederive` (path-scoped) | **2** | 1 = the re-derive op in `hylla-gdd`; 1 = MCP tool + registry + authority row. |
| `hylla_gdd_status` | **1** | Read-only projection over the working band. |
| Wire `rename_changeset` into `move_file` | **1** | Symbol and export already exist. |
| MCPID: `get_info` + server `instructions` | **1** | Not in §5 but gates dogfood *usability* — verified zero `get_info`/`ServerInfo`/`instructions` in `hylla-mcp/src/lib.rs`. Today an agent sees "rmcp 2.1.0" and bare tool names. |
| G12b: regenerate `gdd-editor.toml` from live registry + drift check | **2** | `confluence`, `blocked_by` rederive + status. Also deletes the false `shadow_delete` absence claim. |
| Executed end-to-end dogfood proof (ingest this repo → `serve --artifact-id … --session-id` → agent reads/edits/commits) | **1–2** | This is the acceptance, not a droplet of code. |

**Dogfood subtotal: 12–14 droplets. Critical-path DEPTH ≈ 3.** Everything above except G12b and the proof is mutually independent — parse floor ∥ fold ∥ rederive ∥ status ∥ rename ∥ MCPID all fan out in one wave; G12b joins them; the executed proof closes.

### Track 2 — ASSEMBLY (D2.5) — the sink under every demo

| Work | Droplets |
|---|---|
| S5a verify-capability | 1–2 |
| S5b fail-closed `admit()` prod caller + D25-N2d opaque proof type (compile_fail doctest) | 2 |
| S5c lowering `AgentRouteRow` → `AgentRoute` (+ `pin_tools`/`bind_gdd_identity` columns, DL-286 caller-supplied inventory) | **3–4** (down from the doc's implied 5–6 — storage already landed) |
| S8 engine composition; `hylla workflow run` actually executes | 2–3 |
| `judge`/`fusion` as shipped DEFINITIONS, not compiled variants (§1 first rule) | 3–4 |

**Assembly subtotal: 11–15 droplets. Depth ≈ 4 (S5a → S5b → S5c → S8).**

### Track 3 — per demo, on top of assembly

- **Summary/concept generation as spawned agents (DL-193):** 3–5. Blocked on S8.
- **PR1a prompts (effective-prompt authority + prod wiring + `checked_render` on the live path):** 3–4. Partly parallel to assembly.
- **Demo A:** Python lockfile parser 1–2 · advisory source ingest 2–3 · SARIF prod wiring 1–2 · Python prompt kinds 1–2 · recursive out-of-corpus closure (RM9, currently deferred) 3–5. **≈ 8–14.**
- **Demo B:** fusion definitions + a real papers corpus + reproducibility capture. **≈ 4–6 beyond assembly.**
- **Demo C:** Infomap/map-equation — no usable Rust crate, so FFI or from-scratch **4–8** · surfacing + parity proof 2–3. **≈ 6–11.**
- **G12:** fresh-dogfood manifest + preflight + executed run. **≈ 3–4** (zero of it exists today, in docs or code).

### Critical path
```
[dogfood]  parse-floor ∥ fold-failloud ∥ rederive ∥ status ∥ rename ∥ MCPID
              → G12b regen → EXECUTED DOGFOOD LOOP           ~3 deep, 12–14 droplets

[demos]    S5a → S5b → S5c → S8 → { summary-generator, fusion-definitions }
              → PR1a prompts → demo-specific work → G12       ~7 deep, 40–60 droplets
```
**The two tracks are independent.** Dogfooding needs the GDD MCP surface plus `hylla serve`, both of which ship. The demos need the assembly layer, which does not exist at all. Anyone who sequences dogfood behind D2.5 is adding ~40 droplets of unnecessary latency.

---

## E. How close are we to dogfood-ready?

**Closer than the handoff says — roughly a dozen droplets and three serial waves, not a rewrite.** The pieces a dogfood loop actually needs are, verifiably, already on disk: `hylla serve` builds a fully-wired crash-recovered server and binds the exact authority tuple *before* touching storage (`hylla-cli/src/cmd/serve.rs:32-59, 93-110`), the trust gate ships (`cmd/trust.rs`, `McpError::UntrustedRepo` → wire tag `trust_required` at `hylla-mcp/src/error.rs:226`), the LSP registry ships, and the GDD family is **four tools not three** — `hylla_gdd_read` is fully registered, routed and tested in *both* the region and whole-file shapes (`registry.rs:405`, `gdd.rs:1877/2307/6104/6150`), which retires the item the handoff lists as the very first blocker. Same-file concurrent edits demonstrably serialize to exactly one winner (`gdd.rs:9451,9492,9513`) and the coordinator enforces both region-hash OCC and raw-hash drift (`coordinator.rs:38,44,236-243`). What genuinely stands between here and an agent editing this repo through Hylla is **three behavioural gaps and one ergonomic one**: a syntax-broken edit currently lands and silently closes the node instead of being rejected (no ERROR-node floor; `reingest.rs:1094/1115/998`); a newly-written function is silently invisible to the graph forever, with not even a fail-loud count (`reingest.rs:479/481/494` are the only production pushes and all three operate on an already-stored node); there is no non-destructive exit for a disk-landed/graph-rejected edit and no way to ask what state the session is in (`gdd_rederive`, `gdd_status` — both zero hits repo-wide); and the server still introduces itself to every client as `rmcp 2.1.0` with **no instructions at all** (zero `get_info`/`ServerInfo` in `hylla-mcp/src/lib.rs`), so a connecting agent gets bare tool names and must infer the protocol. Two caveats keep this from being a green light: **nothing has ever executed the loop end to end** — `ls docs/evidence/ | rg -i 'g12|dogfood|demo'` exits 1 across ~470 artifacts — so every claim above is static, and per §12 the absence claims have not met the accept-vs-control-plus-second-lens bar; and the "LSP-assisted" half of the story is a settings-table row, not a language server (`lsp_gate` at `gdd.rs:3740-3764`, zero LSP client in-tree, zero `lsp` references in `hylla-ingest/src`), so cross-file edge correctness during dogfooding rests on static import resolution alone. **Dogfood-ready: ~12–14 droplets, depth 3. MVP demos: ~40–60 droplets, depth ~7, all of it queued behind an assembly layer with zero production callers today.**
