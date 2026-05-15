# DROP_5.5 — Config cascade + MCP config surface (SKETCH R4)

**Status:** R4 — narrow R3 absorption of plan-QA R3 findings (sentinel §14.44 structural-unsatisfiability fix + SKETCH §2.6 line 31 stale-enumeration micro-edit). R3 substantive design (multi-tenant rip-out, multi-graph dispatch reframe, LOCK §14.12) is unchanged — only the verification sentinel grammar was broken. R4 fixes: (1) §14.44 narrowed to SPEC.md + POLYGLOT only with negation-context `grep -ivE` exclusion (coordination docs OWNERSHIP/SKETCH/PLAN legitimately carry rule-statement preservations + EDIT MANIFEST audit-trail and are out of sentinel scope); (2) §2.6 line 31 "multi-tenant scoping" → "multi-graph/multi-artifact concurrent dispatch" matching OWNERSHIP §6 reframe.

**R3 context preserved:** Comprehensive multi-tenant rip-out per dev decision 2026-05-14 (NO multi-tenant in Hylla; single-DB single-tenant by definition; graphs separated by predicate-field discriminator, not namespace isolation). R3 removed §3.2 "Per-tenant config isolation" sub-section + §9.1 per-tenant goroutine cap keypath UNKNOWN + §3.3 stale bracket refs to §7.2/§7.4 multi-tenant brackets. R3 added §10.12 LOCK (no multi-tenant primitives in MVP) + sentinel §14.44 (now R4-corrected). Cross-drop SPEC + design-notes edits authored in R3 EDIT MANIFEST (for Phase 4 builder). OWNERSHIP_CONTRACT.md updated pre-Phase-4 by planner (rows 34, 36, 144, 152, 193). R2 absorptions carry forward intact: CE1 (DROP-ID leak) + CE2 (sentinel miscalibration) + CE3 (§6.11.2 stale bracket — 5th insertion site) + mental-model shift to tool-keyed cascade namespace (§6.5 mandate) + broad-sweep of `<language>`-axis keypaths.
**Audience:** dev (sign-off on §14 LOCKS) + builder for Phase 4 + plan-QA twins.
**Source contracts:** `POLYGLOT_GDD_DESIGN_NOTES.md` Part XIV (primary, canonical; lines 854-978); `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` §1 rows 44-46, 77 + §6 cross-ref mandate + §6.5 tool-keyed namespace mandate; `SPEC.md` post-5.4 close (§1.1.14:39, §1.1.16:40, §3.1.6:282, §5.1-§5.10:591-720, §6.11.2:1111, §7.2:1156, §7.5:1208); `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.4_GDD_PRIMITIVES_AND_LINTER_RESPONSIBILITY/SKETCH.md` (sentinel-grammar template). Note: §7.4 (lines 1189-1204) is REPLACED in Phase 4; §7.7 (line 1239) updated to remove forward-pointer to §3.1.X (replaced with §3.1.15 now that 5.5 authors the cascade section). Dev decision 2026-05-14: no `scope_binding.tenant_id` axis; no `capability_tier.dispatch_priority` axis; `capability_tier.concurrency_max` is kept without multi-tenant framing.

This SKETCH is the DECISION + AMENDMENT-RECIPE document. Section 0 reasoning stays in the orchestrator-facing response only — not here.

---

## §1 Goal

5.5 amends `SPEC.md` to land:

- **NEW §3.1.15 "Configuration cascade"** — 7-layer L0 compile-time → L6 per-spawn-ephemeral; most-specific-wins precedence; TOML-canonical + DGraph-mirror with `version_start/version_end`. Resolves the forward-pointer brackets in §7.2 (per-tenant concurrency config-cascade-owned), §7.4 (tenant config isolation), §7.7 (`models.<algo_id>` keypath family storage), and §6.11.2 (style-lint config keypath).
- **NEW §1.1.15 invariant** — "Config is git-trackable; canonical source is TOML; DGraph mirror is read-only-queryable; SQLite explicitly NOT used for config." Fills the §1.1.15 slot reserved by the container PLAN.md slot table.
- **NEW §5.11 MCP config surface** — `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate`. NO `hylla.config.set` in MVP. Future forward-pointer: L4.5 runtime-overrides + validation surface.
- **§3.1.6 graph-registry confirmation** — amends existing §3.1.6 bullet to confirm `[graphs.<key>]` sections are the L3 home in the cascade.

After 5.5, SPEC has formal 7-layer config cascade + canonical-TOML invariant + MCP config surface + `models.<algo_id>` cascade keypath family storage commitment + all §3.1.3 sub-axis defaults anchored to cascade layers. Sub-drop 5.6 continues sequentially.

---

## §2 Boundary invariants — what 5.5 does NOT do

- **§2.1 No Go code.** `SPEC.md` amendments only. `mage check` trivially green.
- **§2.2 No §3.1.3 table edits.** §3.1.3 is 5.2-owned. All tuple sub-axis rows already present. 5.5 does NOT edit §3.1.3 rows.
- **§2.3 No §7 edits.** §7 is 5.7-owned. 5.5 RESOLVES the forward-pointer brackets in §7 by authoring §3.1.15 + §5.11, but does NOT edit §7 text itself.
- **§2.4 No §5.4 (Config-Mutation: EXCLUDED) edits.** §5.4 is pre-existing text naming the Config-Mutation capability class as MCP-excluded. 5.5's NEW §5.11 is the MCP-observable config surface (show/reload/shadow-isolate only) — orthogonal to §5.4 which bars config-write tools.
- **§2.5 No renumbering.** §1.1.15 inserts between §1.1.14 (line 39) and §1.1.16 (line 40). §3.1.15 appends after the §3.1.4-§3.1.14 bullet list. §5.11 appends after §5.10. No existing section is displaced.
- **§2.6 No OWNERSHIP_CONTRACT.md §6 extension in this SKETCH.** All operation paths covered (cascade walking, DGraph mirror reads/writes, MCP config dispatch, multi-graph/multi-artifact concurrent dispatch, shadow config reads/writes). Cross-refs to §1.1.17/§7 are added in the new SPEC text per the mandate — no new §6 rows needed.
- **§2.7 No DROP-IDs in SPEC text.** No `DROP_5.5`, no `5.5`, no `workflow/drops/` in SPEC.md diff.
- **§2.8 No fantasy library type names in SPEC.** Behavioral abstraction only per §14.1 LOCK — no concrete Go package names, struct type names, or library-specific identifiers in SPEC text.
- **§2.9 No `hylla.config.set` in MVP.** Part XIV §XIV.5 is explicit: no write MCP tool in MVP. §5.11 does NOT include a `hylla.config.set` tool under any framing.

---

## §3 NEW §3.1.15 — Configuration cascade (7-layer, L0-L6)

### §3.1 Slot confirmation

SPEC.md confirmed:
- `§3.1.3` has a dedicated `###` header (line 222): "The N-axis per-spawn config tuple."
- `§3.1.4` through `§3.1.14` are bullet points under `### 3.1 What concepts survive`.
- `§3.1.14` is the last bullet (line 290): "The Hylla-feedback friction corpus."
- `§3.1.15` is vacant — no `§3.1.15` appears in SPEC.md.
- A NEW `### §3.1.15` subsection follows the bullet list, matching the `### §3.1.3` structural precedent for complex multi-part concepts.

### §3.2 Required §3.1.15 text (verbatim — builder inserts as new `###` subsection after the §3.1.14 bullet)

> ### §3.1.15 Configuration cascade (7-layer, L0-L6)
>
> All §3.1.3 tuple sub-axis values (and Hylla process-wide config values beyond the tuple) have a canonical physical home in one of seven cascade layers. The effective config at any MCP spawn is the merge of all layers, most-specific layer wins.
>
> #### Cascade layer table
>
> | Layer | Scope | Lifetime | Store | Examples |
> |---|---|---|---|---|
> | **L0 Compile-time defaults** | All Hylla installs | Hylla binary version | Go source constants | `summary_policy.token_floor = 50`; default pool size; `file_write_mode = read-only-graph` |
> | **L1 System TOML** | All projects for this user | Until user edits | `~/.hylla/config.toml` | DGraph endpoint, LSP paths, default model endpoints |
> | **L2 Project TOML** | One project | Project repo lifetime | `<repo>/.hylla/config.toml` (git-tracked) | Project-default ingest exclusions, project-default `summary_policy` |
> | **L3 Per-graph TOML section** | One graph-registry key | Same as L2 | `[graphs.<key>]` and `[graphs.<key>.<axis>]` tables in L2 file | Per-graph `summary_policy`, per-graph LSP set, per-graph `enrichment_mode`; per-graph `models.<algo_id>` values |
> | **L4 DGraph mirror** | One graph | Until next config reload | DGraph node `kind=ProjectConfig` per graph, with `version_start/version_end` | Read-only queryable mirror of L0-L3; supports time-travel + audit |
> | **L5 Shadow config (optional)** | One shadow | Shadow lifetime | DGraph node `kind=ShadowConfig` in shadow's namespace prefix (§3.X shadow-graph implementation) | Stricter linting for this planning session; different `summary_policy` for a one-off shadow |
> | **L6 Per-spawn tuple** | One MCP session | Spawn lifetime (ephemeral) | Process memory | Consumer-passed args at MCP-server init; values in the §3.1.3 sub-axis registry |
>
> **Precedence:** most-specific wins. L6 > L5 > L4 > L3 > L2 > L1 > L0. Effective config is built at MCP-server-init time and cached for the spawn lifetime. Config merge and L4 mirror reads run per §1.1.17 and §7.
>
> #### Bootstrap discipline
>
> L0 and L1 are mandatorily file-based (Go constants and `~/.hylla/config.toml` respectively). Hylla must read the DGraph endpoint, default storage path, and LSP paths BEFORE DGraph is running. A DGraph-only or SQLite-only base layer would create a chicken-and-egg bootstrap failure. TOML at L1 is non-negotiable for bootstrapping.
>
> #### `models.<algo_id>` cascade keypath family
>
> Each algorithm registered in the algorithm registry (§4.3; deep detail in a future algo-registry SPEC-revision drop) MAY have a corresponding `models.<algo_id>` key in the cascade. Examples: `models.dm_llm`, `models.concept_extraction`, `models.summarization`. The value at `models.<algo_id>` is a provider-prefixed model identifier string. Resolution follows L0-L6; the most-specific non-empty layer wins. If `models.<algo_id>` is unresolved at all layers for an algo that requires a model, Hylla MUST fail loudly at startup — no silent fallback to any default model (per §7.7). Any cascade layer (L0 through L6) may set a `models.<algo_id>` value; no layer is the exclusive home. L3 (`[graphs.<key>.models.<algo_id>]`) is the idiomatic home for per-graph model selection.
>
> #### DGraph mirror — L4
>
> The L4 DGraph mirror carries a `kind=ProjectConfig` node per graph. It is a read-only-queryable materialized view of the merged L0-L3 config. It is NOT the canonical source — TOML is canonical. The mirror is written at config-reload time by `hylla.config.reload` (§5.11) when TOML changes are committed. DGraph mirror writes carry `version_start / version_end` per §3.1.2, enabling time-travel config queries. L4 mirror reads and writes run per §1.1.17 and §7.
>
> #### Time-travel on config
>
> Config history is queryable: "when did this graph switch `enrichment_mode`?" queries the L4 mirror's `version_start / version_end` timeline. "Why does this edge have no summary?" checks `summary_policy.token_floor` at the edge's `version_start`. The L4 mirror makes config a first-class time-travel axis alongside graph data.
>
> #### Validation — named as planned future axis
>
> Per-graph config-validation rules (e.g. forbid `enrichment_mode=structural_only` on `[graphs.production]`) are a real future surface. Rule language design, violation handling, and per-layer validation semantics are open design questions deferred post-MVP dogfood. The cascade names `validation` as a reserved but empty axis in MVP; the cascade's API does not change when validation lands. No validation rules run in MVP.
>
> #### Concrete cascade example — `summary_policy.token_floor`
>
> - **L0** Go constant: `const DefaultSummaryTokenFloor = 50`.
> - **L1** `~/.hylla/config.toml`: `[summary_policy]\ntoken_floor = 75`
> - **L2** `<repo>/.hylla/config.toml`: `[summary_policy]\ntoken_floor = 100`
> - **L3** `[graphs.api.summary_policy]` section: `token_floor = 50`
> - **L4** DGraph node: `kind=ProjectConfig`, `graph_ref="api"`, `summary_policy.token_floor=50`, `version_start=<timestamp>`.
> - **L5** Shadow override (optional): `kind=ShadowConfig` in shadow namespace with `summary_policy.token_floor=200`.
> - **L6** Per-spawn tuple: `summary_policy.token_floor=20` passed at MCP-init.
> - **Effective value at runtime for that spawn:** 20 (L6 wins).
>
> #### Tool-keyed cascade namespace (polyglot-from-start)
>
> The cascade is keyed by TOOL, not by language. Language is a node-attribute query axis (`language_allow/deny` in §3.1.3); it is NOT a tool-config grouping axis. Hylla operates on files; each file has a kind detected by extension and tree-sitter grammar; tools (parsers, LSPs, linters, formatters, doc adapters) attach to file kinds via their own internal manifests. A "project language" is the wrong config abstraction — no real repo is monoglot.
>
> **Canonical cascade keypath family for tool configuration:**
>
> - **Process default:** `[tools.<category>.<tool-name>]` in L1 `~/.hylla/config.toml` or L2 `<repo>/.hylla/config.toml`. Examples: `[tools.lint.golangci-lint]`, `[tools.lint.ruff]`, `[tools.lint.eslint]`, `[tools.format.gofumpt]`, `[tools.format.prettier]`, `[tools.lsp.gopls]`, `[tools.parser.tree-sitter-go]`, `[tools.doc.md-adapter]`.
> - **Per-graph override:** `[graphs.<key>.tools.<category>.<tool-name>]` in L3. Examples: `[graphs.api.tools.lint.golangci-lint]` (override golangci-lint rules for the `api` graph); `[graphs.experimental.tools.format.prettier]` with `disabled = true` (disable prettier formatting for the `experimental` graph). Per-graph overrides inherit process-default values and override only the keys they set.
>
> Config reads and writes in the tool-keyed namespace run per §1.1.17 and §7.

### §3.3 Evidence cite

Part XIV §XIV.1 (layer table), §XIV.2 (bootstrap discipline), §XIV.3 (storage choice rationale), §XIV.4 (time-travel), §XIV.8 (concrete example for `summary_policy.token_floor`). OWNERSHIP_CONTRACT.md §6.5 (tool-keyed cascade namespace mandate; `[tools.<category>.<tool-name>]` + `[graphs.<key>.tools.<category>.<tool-name>]` keypath family; no `<language>` axis in tool-config grouping). OWNERSHIP_CONTRACT.md row 77 (`models.<algo_id>` keypath family — 5.5 declares + storage). §7.2 (§7.2 no longer carries a multi-tenant bracket; per-spawn `concurrency_max` without per-tenant framing). §7.4 (REPLACED in Phase 4 by "Concurrent multi-graph + multi-artifact dispatch" per dev decision 2026-05-14 — no tenant config isolation bracket). §7.7 bracket ("`models.<algo_id>` cascade keypath — now resolved by §3.1.15 in this drop; forward pointer updated to §3.1.15"). §6.11.2 bracket ("config (§3.1.X config cascade; exact keypath TBD by 5.5)") — resolved by this drop's 5th insertion site (§5.5_5th below): bracket text updated to name the tool-keyed keypath `[tools.lint.<tool-name>]` with per-graph override `[graphs.<key>.tools.lint.<tool-name>]`.

---

## §4 §3.1.6 amendment — graph-registry confirms L3 home

### §4.1 Anchor point

The existing §3.1.6 text (SPEC.md line 282):

> **§3.1.6 The graph-registry pattern** (multiple `[graphs.<key>]` per `core.GraphConfig`). Extends to multi-branch ingestion per §3.6.

5.5 APPENDS a second sentence confirming the cascade role. The existing text MUST NOT be modified.

### §4.2 Required §3.1.6 amendment (verbatim — builder appends after the existing §3.1.6 sentence)

> In the configuration cascade (§3.1.15), `[graphs.<key>]` sections and their sub-tables (`[graphs.<key>.<axis>]`) are the L3 per-graph TOML layer — the most-specific TOML layer before the ephemeral L5 shadow and L6 per-spawn tuple.

### §4.3 Evidence cite

Part XIV §XIV.1 (layer table — L3 row names `[graphs.<key>]`), §XIV.9 (§3.1.6 graph-registry confirm as explicit amendment target). Current-tree config sections at SPEC §2.1 (13 TOML sections including `[graphs.<key>]`).

---

## §5 NEW §1.1.15 — Config canonical TOML + git-trackable

### §5.1 Slot confirmation

SPEC.md confirmed:
- §1.1.14 exists at line 39: "Hylla never runs tests."
- §1.1.16 exists at line 40: "Search-result + graph-nav consumer-gate invariant."
- §1.1.15 is absent — slot confirmed vacant.
- Container PLAN.md §1.1.X slot table confirms §1.1.15 = "Config canonical TOML + git-trackable" (5.5).
- OWNERSHIP_CONTRACT.md §2 slot table confirms §1.1.15 reserved for 5.5.

### §5.2 Required §1.1.15 text (verbatim — builder inserts as new bullet between §1.1.14 and §1.1.16)

> - **§1.1.15 Config is git-trackable; canonical source is TOML; DGraph mirror is read-only-queryable; SQLite explicitly NOT used for config.** The canonical config source for all Hylla settings is TOML (L1 `~/.hylla/config.toml` for system-level; L2 `<repo>/.hylla/config.toml` for project-level; L3 `[graphs.<key>]` sections for per-graph). Project-level TOML (`<repo>/.hylla/config.toml`) is git-tracked by design — config changes flow through version control, PR review, and history. The L4 DGraph mirror (`kind=ProjectConfig` nodes per §3.1.15) is a read-only-queryable materialized view of the merged TOML config with `version_start/version_end` time-travel; it is NOT the canonical source. Writing config requires editing TOML files + running `hylla.config.reload` (§5.11). SQLite is explicitly NOT used for config storage at any cascade layer — it is not in Hylla's stack at any layer (§1.1.13 extends to config specifically: no SQLite anywhere, including config). *Falsifiable: any Hylla code path that reads config from a source other than TOML + DGraph mirror, OR that writes config to SQLite, OR that treats the DGraph mirror as mutable by agents, OR that routes config edits through an MCP write tool (`hylla.config.set` does not exist in MVP).*

### §5.3 Evidence cite

Part XIV §XIV.2 (bootstrap discipline — TOML non-negotiable at base layers), §XIV.3 (storage choice rationale — TOML-canonical + DGraph-mirror hybrid chosen; TOML-only and DGraph-only both rejected), §XIV.5 (MVP write surface — no `hylla.config.set`; TOML + PR is the write path). §1.1.13 (no SQLite anywhere — this invariant restates config-specifically; not redundant because §1.1.13 is general + config specifically named as an example in §1.1.13 text). OWNERSHIP_CONTRACT.md row 46 (§1.1.15 — 5.5 owns this invariant).

---

## §6 NEW §5.11 — MCP config surface

### §6.1 Slot confirmation

SPEC.md confirmed:
- §5.10 is the last subsection in §5 ("Local-overlay dirty-mode," ending before the `---` separator leading to §6).
- §5.11 is vacant — no `§5.11` appears in SPEC.md.
- §5.4 ("Config-mutation: EXCLUDED from MCP") is a pre-existing section about EXCLUDING config-write capability from MCP. §5.11 is orthogonal — it describes the READ-observable + reload-triggering MCP surface, which does NOT include any write tool.
- Note: §5.4 naming coincidence (the SPEC section §5.4 vs the 5.4 sub-drop) does not create confusion; context disambiguates.

### §6.2 Required §5.11 text (verbatim — builder inserts as new `###` subsection after §5.10 and before the `---` separator)

> ### §5.11 MCP config surface — read-only + reload (MVP)
>
> The rebuild exposes three MCP operations for config observability. These are the ONLY MCP config operations in MVP; per §5.4, config-mutation is excluded from MCP.
>
> - **`hylla.config.show`** — returns the effective merged config for this spawn: per-key values AND source-layer annotation (which cascade layer L0-L6 supplied each key's effective value). Includes all resolved §3.1.3 tuple sub-axes plus process-wide config keys. Dispatch runs per §1.1.17 and §7.
> - **`hylla.config.reload`** — re-reads TOML files (L1 + L2 + L3) and refreshes the L4 DGraph mirror. The reload path reads TOML on disk, recomputes the merged config, writes updated `kind=ProjectConfig` nodes to DGraph with a new `version_start`. A currently-live spawn retains its L6 per-spawn tuple; reload affects future spawns and the L4 mirror. TOML reads and DGraph mirror writes run per §1.1.17 and §7.
> - **`shadow.config.isolate(shadow_id)`** — copies the parent graph's full effective config (L0-L4 merged) into the shadow's namespace at the call moment, as a `kind=ShadowConfig` DGraph node. Freezes the shadow's config against later parent-graph config changes (useful for long-running planning sessions across config-reload events). Shadow config reads and writes run per §1.1.17 and §7.
>
> **NO `hylla.config.set` in MVP.** Rationale: TOML round-trip preservation (comments, formatting) is non-trivial and risks clobbering hand-edits. File-edit is git-trackable; PR review catches bad config changes. MCP-using agents writing config would be able to modify the gates they operate under, undermining §5.4's integrity guarantee.
>
> **Future forward-pointer — L4.5 runtime-overrides + validation surface:** if post-dogfood usage shows real friction (GUI-driven config changes without file edits), a writable runtime-override layer (L4.5) may be added between the DGraph mirror (L4) and shadow config (L5). L4.5 would live in DGraph and override TOML-mirror at read time; TOML would remain canonical for repo-shipped settings. If added, a validation surface would accompany it — per-graph config-validation rules (§3.1.15 `validation` reserved axis). Both are post-MVP. This sub-section names them as planned future axes so the cascade's API does not change when they ship.

### §6.3 Evidence cite

Part XIV §XIV.5 (MVP write surface — `hylla.config.show` + `hylla.config.reload`; no write tool; rationale), §XIV.6 (shadow config — inherit by default + opt-in `shadow.config.isolate`), §XIV.7 (validation deferred; post-MVP planning rationale). OWNERSHIP_CONTRACT.md row 45 (MCP config surface owned by 5.5). §5.4 (Config-Mutation: EXCLUDED from MCP — §5.11 is read-only + reload-triggering, not a write tool; consistent with §5.4).

---

## §7 Insertion points — builder action sequence

**CRITICAL: Do NOT renumber any existing §1.1.X bullets or §5.X or §3.1.X sections.** No existing section is displaced. Insertion-only + append-only edits.

Recommended builder order:

1. **Append §3.1.6 confirmation** — after the existing §3.1.6 bullet's text, append the one-sentence cascade anchor from §4.2. The existing §3.1.6 text is preserved verbatim; a new sentence is appended.
2. **Insert §3.1.15 new section** — after the §3.1.14 bullet (the last bullet in the §3.1 list) and BEFORE the next `###` or `---` separator. Insert the full `### §3.1.15 Configuration cascade (7-layer, L0-L6)` section from §3.2 (including the tool-keyed cascade namespace sub-section).
3. **Insert §1.1.15 new bullet** — between the §1.1.14 bullet and the §1.1.16 bullet. §1.1.15 text from §5.2 verbatim.
4. **Insert §5.11 new section** — after §5.10's closing content (before the `---` separator that precedes §6). §5.11 text from §6.2 verbatim.
5. **Update §6.11.2 bracket** — find the existing §6.11.2 style-lint bullet (line ~1111) and replace the stale "exact keypath TBD by 5.5" bracket. Full replacement text from §5.5_5th below.
6. **Run sentinel battery** — verify all acceptance criteria in §8 below.

---

## §8 Sentinel battery (builder verification)

### Existence sentinels

- **§14.1** `grep -cE '^### §3\.1\.15' SPEC.md` returns ≥1 (§3.1.15 section header exists).
- **§14.2** `grep -cE 'L0.*Compile-time|compile-time.*defaults' SPEC.md` returns ≥1 (L0 layer named in §3.1.15).
- **§14.3** `grep -cE 'L1.*System TOML|system.*TOML.*home' SPEC.md | grep -v '§2\.1'` returns ≥1 (L1 system TOML named in §3.1.15).
- **§14.4** `grep -cE 'L2.*Project TOML|project.*\.hylla.*config\.toml.*git-tracked' SPEC.md` returns ≥1 (L2 project TOML named).
- **§14.5** `grep -cE 'L3.*Per-graph|graphs.*key.*L3' SPEC.md` returns ≥1 (L3 per-graph section named in §3.1.15).
- **§14.6** `grep -cE 'L4.*DGraph mirror|kind=ProjectConfig' SPEC.md` returns ≥1 (L4 DGraph mirror named).
- **§14.7** `grep -cE 'L5.*Shadow config|kind=ShadowConfig' SPEC.md` returns ≥1 (L5 shadow config named).
- **§14.8** `grep -cE 'L6.*Per-spawn|per-spawn.*tuple.*ephemeral' SPEC.md` returns ≥1 (L6 per-spawn named).
- **§14.9** `grep -cE 'most-specific wins|L6.*>.*L5.*>.*L4|most.specific.*layer.*wins' SPEC.md` returns ≥1 (precedence rule stated).
- **§14.10** `grep -cE 'models\.<algo_id>|models\.dm_llm|models\.concept_extraction' SPEC.md` returns ≥1 (`models.<algo_id>` keypath family named in §3.1.15).
- **§14.11** `grep -cE 'fail loudly at startup.*unresolved|unresolved.*models.*fail' SPEC.md | grep -v '§7\.7'` — OR: `grep -A 5 'models\.<algo_id>' SPEC.md | grep -cE 'fail.*startup|startup.*fail'` returns ≥1 (fail-loud rule for unresolved `models.<algo_id>` stated in §3.1.15, not just §7.7).
- **§14.12** `grep -cE 'time-travel.*config|config.*time-travel|config.*version_start' SPEC.md` returns ≥1 (time-travel on config named in §3.1.15).
- **§14.13** `grep -cE 'validation.*reserved.*empty|named.*but.*empty.*axis|reserved.*but.*empty' SPEC.md` returns ≥1 (validation named as future reserved axis).
- **§14.14** `grep -cE '§1\.1\.15' SPEC.md` returns ≥1 (§1.1.15 bullet exists).
- **§14.15** `grep -cE 'git-trackable|git.tracked.*canonical' SPEC.md | grep '§1\.1\.15\|Config.*git'` returns ≥1 (§1.1.15 invariant contains git-trackable language).
- **§14.16** `grep -cE 'SQLite.*NOT used.*config|config.*SQLite.*NOT' SPEC.md` returns ≥1 (§1.1.15 explicitly extends §1.1.13 to config-specifically).
- **§14.17** `grep -cE '^### §5\.11' SPEC.md` returns ≥1 (§5.11 section header exists).
- **§14.18** `grep -cE 'hylla\.config\.show' SPEC.md` returns ≥1 (`hylla.config.show` tool named in §5.11).
- **§14.19** `grep -cE 'hylla\.config\.reload' SPEC.md` returns ≥1 (`hylla.config.reload` tool named in §5.11).
- **§14.20** `grep -cE 'shadow\.config\.isolate' SPEC.md` returns ≥1 (`shadow.config.isolate` named in §5.11).
- **§14.21** `grep -cE 'NO.*hylla\.config\.set|hylla\.config\.set.*does not exist|no.*config\.set' SPEC.md` returns ≥1 (MVP excludes write tool; stated explicitly).
- **§14.22** `grep -cE 'L4\.5.*runtime.overrides|runtime.override.*layer|planned future.*L4\.5' SPEC.md` returns ≥1 (L4.5 post-MVP forward-pointer named in §5.11).
- **§14.23** `grep -A 1 '§3\.1\.6' SPEC.md | grep -cE 'L3.*home|cascade.*L3' ` returns ≥1 (§3.1.6 amended to confirm L3 role).

### Cross-ref sentinels (§1.1.17 / §7 mandate per OWNERSHIP_CONTRACT.md §6)

- **§14.24** `grep -A 30 '§3\.1\.15' SPEC.md | grep -cE '§1\.1\.17|§7\b'` returns ≥1 (§3.1.15 body contains §1.1.17 or §7 cross-ref for cascade merge + DGraph mirror path).
- **§14.25** `grep -A 10 'hylla\.config\.reload' SPEC.md | grep -cE '§1\.1\.17|§7\b'` returns ≥1 (§5.11 reload path cross-refs §1.1.17 / §7).
- **§14.26** `grep -A 10 'hylla\.config\.show' SPEC.md | grep -cE '§1\.1\.17|§7\b'` returns ≥1 (§5.11 show path cross-refs §1.1.17 / §7).
- **§14.27** `grep -A 10 'shadow\.config\.isolate' SPEC.md | grep -cE '§1\.1\.17|§7\b'` returns ≥1 (§5.11 shadow-isolate path cross-refs §1.1.17 / §7).

### Integrity sentinels (things that MUST NOT appear)

- **§14.28** `grep -cE '§3\.1\.16|^### §3\.1\.16' SPEC.md` returns 0 (no spurious §3.1.16 added by this drop).
- **§14.29** `grep -cE '^### §5\.12' SPEC.md` returns 0 (no spurious §5.12 added).
- **§14.30** `grep -cE '§1\.1\.15.*§1\.1\.16|§1\.1\.16.*§1\.1\.15' SPEC.md` returns 0 (§1.1.15 and §1.1.16 are distinct bullets; §1.1.16 text untouched).
- **§14.31** `git diff HEAD SPEC.md | grep -ciE '^\+.*DROP_[0-9]+(\.[0-9]+)?'` returns 0 (no DROP_N or DROP_N.M literal in any added lines — catches any drop-ID leak, not just DROP_5.5).
- **§14.32** (R5 rewrite — add-only diff form per build-QA R1 proof finding) `git diff HEAD SPEC.md | grep -ciE '^\+.*\bHylla v2\b|^\+.*\bHylla 2\b|^\+.*next-gen Hylla'` returns 0 (no v2 framing in builder ADDITIONS — full-file grep was structurally unsatisfiable because pre-existing dev-authored disclaimer text deliberately names "Hylla v2" as forbidden framing; R5 narrows to add-only diff scope mirroring §14.31's pattern).
- **§14.33** `grep -cE '^- \*\*§1\.1\.14' SPEC.md` returns ≥1 AND `grep -cE '^- \*\*§1\.1\.15' SPEC.md` returns ≥1 AND `grep -cE '^- \*\*§1\.1\.16' SPEC.md` returns ≥1 (§1.1.14, §1.1.15, §1.1.16 all exist; none accidentally deleted).
- **§14.34** `grep -cE '^### §5\.10' SPEC.md` returns ≥1 AND `grep -cE '^### §5\.11' SPEC.md` returns ≥1 (§5.10 not accidentally overwritten).
- **§14.35** `grep -cE '^- \*\*§3\.1\.14' SPEC.md` returns ≥1 (§3.1.14 bullet not accidentally deleted).
- **§14.36** `grep -cE 'hylla\.config\.set' SPEC.md` returns exactly 2 matches — one inside the §1.1.15 falsifiable clause ("routes config edits through an MCP write tool (`hylla.config.set` does not exist in MVP)") and one inside §5.11's NO-write-tool statement ("NO `hylla.config.set` in MVP"). Both occurrences are negations / exclusions; neither defines the tool. A count of 0 or 1 means verbatim content was omitted; a count ≥3 means an unintended definition was added.
- **§14.37** `grep -cE 'ObjectCall|ObjectMode|ObjectResult|NewAgentTool|fantasy' SPEC.md` returns 0 (no fantasy library type names — §14.1 LOCK inherited).
- **§14.38** `grep -cE 'sqlite|SQLite' SPEC.md | grep -v '§1\.1\.13\|§1\.1\.15\|NOT use SQLite\|explicitly NOT used'` returns 0 (SQLite only appears in negation/invariant contexts; no positive use).

### Mage verification

- **§14.39** `mage check` from `next/` exits 0. (SPEC.md is markdown-only; trivially green.)

### §6.11.2 bracket closure sentinels (5th insertion site)

- **§14.40** `grep -cE 'exact keypath TBD by 5\.5' SPEC.md` returns 0 (stale bracket text removed from §6.11.2).
- **§14.41** `awk '/Style lint.*optional.*consumer-configurable/,/Hylla does not bundle/' SPEC.md | grep -cE 'tools\.lint\.<tool-name>'` returns ≥1 (tool-keyed keypath named in §6.11.2 replacement text).

### Tool-keyed namespace sentinels (§6.5 mandate)

- **§14.42** `awk '/^### §3\.1\.15/,/^### /' SPEC.md | grep -cE '\[tools\.<category>\.<tool-name>\]|\[graphs\.<key>\.tools\.'` returns ≥1 (tool-keyed cascade namespace declared in §3.1.15).
- **§14.43** `awk '/^### §3\.1\.15/,/^### /' SPEC.md | grep -ciE '\[.*\.<language>\]|lint\.<language>|format\.<language>'` returns 0 (no language-keyed cascade keypaths in §3.1.15).

### Multi-tenant rip-out sentinels (R3 LOCK §14.12)

- **§14.44** (R4 rewrite — narrow scope + negation-context exclusion) `git grep -iE 'multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md | grep -ivE 'NOT used|does NOT (exist|use)|REMOVED|removed (per|by|in)|Falsifiable.*tenant|Multi-tenant.*NOT|namespace separation.*NOT|\bsingle.tenant\b|namespace 0|guest namespace|no multi.tenant|NO multi.tenant'` produces empty output — zero POSITIVE-USE multi-tenant residue across SPEC + design notes after Phase 4 builder edits complete. **Sentinel scope narrowed in R4 to SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md only** (canonical design docs); coordination docs (OWNERSHIP_CONTRACT.md / SKETCH.md / PLAN.md) legitimately catalog removed text + LOCK prohibition wording + EDIT MANIFEST audit-trail and are EXCLUDED from sentinel scope. **Negation-context lines** (REMOVED, NOT used, Falsifiable-clauses naming the prohibited primitive, etc.) are filtered via `grep -ivE` because they are LOAD-BEARING rule-statement preservations of the rip-out, not positive-use re-introductions of multi-tenant primitives. R3 R1+R2 sentinel design was structurally unsatisfiable (per R3 plan-QA both proof+falsification); R4 narrows scope + adds negation-context filter to make the gate satisfiable while still catching real positive-use regressions.

---

## §5.5_5th — 5th insertion site: §6.11.2 bracket update

### §5.5_5th.1 Anchor point

Existing SPEC.md §6.11.2 style-lint bullet (line ~1111):

> **Style lint (optional; consumer-configurable):** consumers declare per-language linter commands in their config (§3.1.X config cascade; exact keypath TBD by 5.5). Examples: `golangci-lint run`, `eslint`, `ruff check`, `clippy`. Hylla shells out to the declared linter post-edit. On linter failure, the edit is either rolled back (strict mode, default) or marked as `draft` (lenient mode) per consumer policy. No linter is configured by default — this is opt-in. The consumer's linter config is consumer-owned; Hylla does not bundle style linters.

### §5.5_5th.2 Required replacement text (verbatim — builder replaces the style-lint bullet in-place; ALL other §6.11.2 content untouched)

> **Style lint (optional; consumer-configurable):** consumers declare linter commands per tool in the config cascade (§3.1.15 `[tools.lint.<tool-name>]` namespace; per-graph overrides via `[graphs.<key>.tools.lint.<tool-name>]`). Examples: `golangci-lint run`, `eslint`, `ruff check`, `clippy`. Hylla shells out to the declared linter post-edit. On linter failure, the edit is either rolled back (strict mode, default) or marked as `draft` (lenient mode) per consumer policy. No linter is configured by default — this is opt-in. The consumer's linter config is consumer-owned; Hylla does not bundle style linters.

**Key changes from original:**
- "per-language linter commands" → "linter commands per tool" (applies tool-keyed mental model; language is not the grouping axis).
- "(§3.1.X config cascade; exact keypath TBD by 5.5)" → "(§3.1.15 `[tools.lint.<tool-name>]` namespace; per-graph overrides via `[graphs.<key>.tools.lint.<tool-name>]`)" (closes the bracket + names the canonical keypath family).

### §5.5_5th.3 Evidence cite

OWNERSHIP_CONTRACT.md §6.5 (tool-keyed namespace mandate; `[tools.<category>.<tool-name>]` + per-graph `[graphs.<key>.tools.<category>.<tool-name>]` canonical family). §3.1.15 tool-keyed cascade namespace sub-section (this SKETCH §3.2 new sub-section). SPEC.md §6.11.2 line 1111 (existing bracket text confirmed via Read). §6.11.2-bracket closure is 5.5's scope per CE3 absorption.

---

## §9 Open questions — routed to orchestrator

- **§9.1 Per-tenant server-wide goroutine cap keypath.** MOOT — removed by dev decision 2026-05-14 (no multi-tenant in Hylla). §3.1.15 no longer includes "per-tenant goroutine slot count is cascade-owned"; that sub-section has been removed from §3.2. The per-spawn `capability_tier.concurrency_max` remains as the worker-pool size cap (process-level, not per-tenant). No future drop needed for tenant keypath.
- **§9.2 Style-lint config keypath.** RESOLVED by R2 absorption. §6.11.2 bracket now updated (5th insertion site, §5.5_5th). The canonical keypath family for consumer-declared linters is `[tools.lint.<tool-name>]` (process default) + `[graphs.<key>.tools.lint.<tool-name>]` (per-graph override), per OWNERSHIP_CONTRACT §6.5. No remaining open question.

---

## §10 LOCKS (design decisions locked by this SKETCH)

All LOCKs take effect on dev sign-off. Builder MUST NOT deviate from locked decisions without returning to orchestrator first.

- **§14.1** LOCK: All §3.1.3 tuple sub-axis values resolve through the 7-layer L0-L6 cascade. L6 (per-spawn tuple) always wins for the sub-axes the consumer supplies.
- **§14.2** LOCK: L0-L1 are mandatorily TOML/compile-time. No DGraph-only or SQLite config at L0-L1.
- **§14.3** LOCK: `[graphs.<key>]` TOML sections are the L3 home (per-graph TOML layer). §3.1.6 amended to state this.
- **§14.4** LOCK: L4 DGraph mirror (`kind=ProjectConfig`) is read-only-queryable; it is NOT the canonical write source. Canonical write source is TOML.
- **§14.5** LOCK: `models.<algo_id>` keypath family resolves through the full L0-L6 cascade. Fail-loud at startup if unresolved for any model-requiring algorithm (per §7.7). Any cascade layer may supply the value.
- **§14.6** LOCK: MVP MCP config surface = `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate` ONLY. No `hylla.config.set` in MVP.
- **§14.7** LOCK: `shadow.config.isolate` copies parent effective config into shadow namespace on demand. Default shadow behavior = inherit parent config (no copy).
- **§14.8** LOCK: Validation is a named-but-empty future axis. No validation rules run in MVP.
- **§14.9** LOCK: Time-travel on config is real. L4 DGraph mirror carries `version_start/version_end` per §3.1.2.
- **§14.10** LOCK: All cascade resolution paths, DGraph mirror reads/writes, MCP config tool dispatch, shadow config reads/writes cross-ref §1.1.17 / §7 per OWNERSHIP_CONTRACT.md §6 mandate.
- **§14.11** LOCK: Tool-config cascade is keyed by TOOL, not by language. Canonical keypath family: `[tools.<category>.<tool-name>]` (process default) + `[graphs.<key>.tools.<category>.<tool-name>]` (per-graph override). No `<language>` axis in any tool-config cascade keypath, per OWNERSHIP_CONTRACT §6.5. This applies to all tool categories: `lint`, `format`, `lsp`, `parser`, `doc`.
- **§14.12** LOCK: NO multi-tenant primitives in Hylla MVP — single-tenant single-DB model. Hylla is single-DB; "graphs" partition data within the single DGraph instance via predicate-field discriminator, NOT across DGraph namespaces (DGraph Enterprise multi-tenancy feature is NOT used). `scope_binding.tenant_id` does NOT exist in the tuple sub-axis registry. `capability_tier.dispatch_priority` does NOT exist in the tuple sub-axis registry. `[tenants.<tenant_id>]` TOML table family does NOT exist in the cascade. Any config keypath containing "tenant" is a bug. Future multi-tenant capability would require a separate post-MVP design decision. OSS-first paradigm: open data shared via single Hylla instance, OR consumers self-host their own Hylla instance — isolation is at the instance level, not within an instance. Per dev decision 2026-05-14.
