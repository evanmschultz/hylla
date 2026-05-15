# DROP_5.4 — GDD primitives expansion + file-write modes + never-run-tests + linter/formatter (SKETCH R1)

**Status:** R1 — initial planning pass.
**Audience:** dev (sign-off on §13 LOCKS) + builder for Phase 4 + plan-QA twins.
**Source contracts:** `POLYGLOT_GDD_DESIGN_NOTES.md` Parts VII + VIII (primary, canonical); `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` §1 + §6; `SPEC.md` post-5.7 close (§1.1.3:19, §1.1.13:29, §3.1.3:235, §6.10:1068, §7:1087); `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/SKETCH.md` R3 (structural + sentinel-grammar template).

This SKETCH is the DECISION + AMENDMENT-RECIPE document. Section 0 reasoning stays in the orchestrator-facing response only — not here.

---

## §1 Goal

5.4 amends `SPEC.md` to land:

- **§1.1.3 GDD primitives EXPANSION** — add `file_write_mode` behavior to the existing §1.1.3 bullet: mode 1 (`read-only-graph`) + mode 2 (`shadow-metadata`) semantics in MVP; mode 3 (`hylla-applied` / `hylla-applied-with-tests`) named as planned-future post-dogfood axis. Falsifiable sub-clause extends accordingly.
- **NEW §1.1.14 "Hylla never runs tests"** — hard invariant bullet at the §1.1.14 slot reserved by the container PLAN.md slot table. Single falsifiable clause.
- **NEW §6.11 "Linter + formatter responsibility model"** — new sub-section of §6 immediately after §6.10. Three formatter tiers (Tier A pure-Go bundled / Tier B fetcher-installed / Tier C system-if-present) + parse-error-detection always (Hylla-owned) + style-lint optional consumer-configurable. Cross-ref to §1.1.17 + §7 per OWNERSHIP_CONTRACT.md §6 mandate.
- **Part VIII mode-3 deferred-plan forward-pointer** — captured INSIDE §1.1.3 expansion as the "planned-future" framing; no separate §6 section needed.

After 5.4, SPEC has formal GDD primitives + file_write_mode behavior + linter responsibility separation + never-run-tests invariant. Sub-drops 5.5 and 5.6 continue sequentially.

---

## §2 Boundary invariants — what 5.4 does NOT do

- **§2.1 No Go code.** SPEC.md amendments only. `mage check` trivially green.
- **§2.2 No §3.1.3 table edits.** §3.1.3 is 5.2-owned. The `file_write_mode` sub-axis row and its enum values are already present (landed in 5.2). 5.4 does NOT edit §3.1.3.
- **§2.3 No mode-3 implementation.** The editor-adapter infrastructure (structural-edit primitives, per-language editor adapter, multi-edit atomicity) is POST-MVP. Only the naming and forward-pointer land in 5.4.
- **§2.4 No §6.3 ORDER changes.** 5.3 owns §6.3; 5.7 resolved its bracket-markers. 5.4 does not touch §6.3.
- **§2.5 No renumbering of §1.1.X or §6.X.** 5.4 inserts §1.1.14 between §1.1.13 and the §1.1.15 reservation; inserts §6.11 after §6.10. No existing section is displaced or renumbered.
- **§2.6 No OWNERSHIP_CONTRACT.md §6 extension in this SKETCH.** Whether "shells-out-to-linter" requires a new OWNERSHIP_CONTRACT §6 row is an open question routed back to the orchestrator. 5.4 cross-refs §1.1.17/§7 in §6.11 regardless — the cross-ref mandate applies even if no new §6 row is added.
- **§2.7 No DROP-IDs in SPEC text.** Same discipline as 5.1/5.2/5.3/5.7: no `DROP_5.4`, no `5.4`, no `workflow/drops/` in SPEC.md diff.
- **§2.8 No fantasy library type names in SPEC.** Behavioral abstraction only per §14.1 LOCK (inherited from 5.7 precedent — no `ObjectCall`, `ObjectMode`, `ObjectResult`, `NewAgentTool`, `fantasy`, or any library-specific type name in SPEC text).

---

## §3 §1.1.3 expansion — file-write mode semantics

### §3.1 Anchor point

The existing §1.1.3 text (SPEC.md line 19):

> **§1.1.3 GDD primitives are core.** `hylla.graph_edit.{add_node, add_edge, update_metadata, remove_edge}` (DROP_1 §8.4 LOCKED) + `hylla.shadow.{copy, delete, diff, merge}` are first-class MCP surfaces, not bolt-ons. The shadow-graph pattern is the foundation for graph-driven-development flows where consumers spawn temp graph copies, mutate metadata + add edges in the shadow, then merge or discard. *Falsifiable: a rebuild MCP surface that lacks the graph_edit + shadow tool families.*

5.4 EXPANDS this bullet by appending additional text AFTER the existing falsifiable clause. The existing text MUST NOT be modified. Expansion adds two paragraphs + an extended falsifiable clause.

### §3.2 Required §1.1.3 expansion text (verbatim — builder appends after existing bullet)

> The per-spawn `file_write_mode` sub-axis (§3.1.3) governs which write surface is available to an agent within a GDD flow. Three modes are defined; the tuple enum names all three; MVP ships modes 1 + 2 only; mode 3 is named as a planned future axis:
>
> - **Mode 1 — `read-only-graph` (DEFAULT; MVP).** The agent reads via Hylla MCP and writes files using its own tools (editor agent tools, IDE extensions, etc.). Hylla is not on the write path; it reingests on the next commit. Infrastructure required: none beyond what already exists (parser + LSP for reads). This is the standard agent-writes-code flow. Hylla MCP reads and the reingest pipeline run per §1.1.17 and §7.
> - **Mode 2 — `shadow-metadata` (MVP).** The agent calls `graph_edit.*` operations on a shadow to plan edits — adding nodes, edges, metadata annotations — without touching any source file. The shadow is a structured specification of intended changes; no file is written. Infrastructure required: shadow-graph engine + `graph_edit.*` MCP tools (already committed in §1.1.3 above). This mode enables planning flows. Structural parsing, LSP queries, and shadow write operations run per §1.1.17 and §7.
> - **Mode 3 — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).** The agent calls structural-edit primitives; Hylla's per-language editor adapter applies the change to the source file, runs the formatter, optionally runs the linter, and returns success or error. The agent never writes raw source. Infrastructure required: per-language editor adapter with structural-edit primitives (~10–15 per language), formatter integration (§6.11), linter integration (§6.11), and multi-edit atomicity. Estimate: 6–12 months of adapter work after the rest of the rebuild lands (Part VIII deferred-plan scope). Mode 3 is named in this invariant and registered in §3.1.3 so the tuple's API does not change when mode 3 ships. All operation paths in this mode — per-language adapter dispatch, formatter and linter runs, multi-edit atomicity — run per §1.1.17 and §7.
>
> *Extended falsifiable: a rebuild that ships mode 2 but lacks the shadow-graph engine + `graph_edit.*` MCP tools; OR a rebuild that ships mode 3 without a per-language editor adapter that applies structural edits to source files without agent-side raw file writes.*

### §3.3 Evidence cite

Part VII §VII.3 (lines 449–471) — three mode definitions, mode 3 deferred, tuple enum preservation. Part VIII §VIII.1-VIII.4 (lines 516–548) — mode 3 infrastructure scope and deferral rationale.

---

## §4 NEW §1.1.14 — "Hylla never runs tests"

### §4.1 Slot confirmation

SPEC.md confirmed: §1.1.13 is the last hard invariant bullet at line 29; §1.1.14 slot is vacant (grep returns 0 matches); §1.1.15 is reserved for 5.5 (config canonical TOML). Container PLAN.md §1.1.X slot table confirms §1.1.14 = "Hylla never runs tests" (5.4).

### §4.2 Required §1.1.14 text (verbatim — builder inserts as new bullet after §1.1.13)

> - **§1.1.14 Hylla never runs tests.** Hylla MUST NOT run tests as part of any ingest cycle, shadow-merge cycle, or mode-3 edit cycle (post-MVP). Test execution is the consumer's responsibility (the consumer's orchestration layer decides when and which tests run). Hylla's linter integration (§6.11) reports parse errors and optionally invokes consumer-configured style linters — it does NOT execute test suites. This invariant applies regardless of file-write mode (§1.1.3 / §3.1.3). *Falsifiable: any Hylla code path that invokes a test runner, executes test binaries, or evaluates test output as a gate for ingest / shadow-merge / editor-adapter apply.*

### §4.3 Evidence cite

Part VII §VII.5 (line 482–484): "Hard invariant: Hylla MUST NOT run tests as part of any ingest / shadow-merge / edit cycle."

---

## §5 NEW §6.11 — Linter + formatter responsibility model

### §5.1 Slot confirmation

SPEC.md confirmed: §6.10 (Token-count-aware splitting cascade) ends at approximately line 1085 (before the `---` separator preceding §7). §6.11 is the next available slot. Linter/formatter content is §6 (polyglot tree-sitter ingestion) because it is an ingestion-adjacent operation affecting how Hylla validates and formats ingest artifacts.

### §5.2 Required §6.11 text (verbatim — builder inserts as new sub-section after §6.10 and before the `---` separator)

> ### §6.11 Linter + formatter responsibility model
>
> Hylla owns parse-error detection unconditionally. Style linting and source formatting are consumer-configurable. This section applies to mode-3 (§1.1.3) edit flows (post-MVP); the formatter and style-linter boundaries apply regardless of whether mode 3 has shipped — declaring them now keeps the §6.11 adapter contract stable.
>
> All formatting and linting operations that shell out to external tools or make LSP queries run per §1.1.17 and §7 — they are dispatched as concurrent tasks in the ready-queue, not as blocking sequential calls.
>
> #### §6.11.1 Formatters — 3-tier shipping (mirrors §6.8 LSP tier pattern)
>
> - **Tier A — pure-Go bundled (ships in the Hylla Go binary):** `gofumpt` (Go), `pelletier/go-toml/v2` round-trip (TOML), `encoding/json` round-trip (JSON). These are bundled as Go library calls; no external binary spawn required.
> - **Tier B — Hylla-fetcher-installed on-demand** (`hylla install formatter:<name>`): `prettier` (JS / TS / CSS / HTML / Markdown), `ruff` (Python), `rustfmt` (Rust), `clang-format` (C / C++). Hylla manages lifecycle (download, version-pin, spawn-per-format); user triggers install once.
> - **Tier C — system-formatter-if-present:** everything not in Tier A or B. Hylla uses whatever formatter binary is on `$PATH` for the language; if absent, no formatting occurs and no error is raised.
> - **Behavior on missing formatter:** Hylla emits a `needs-formatting` marker in the returned result; the edit or ingest succeeds (the file is valid code, just not formatted). No silent format-failure masking — the `needs-formatting` marker is always surfaced.
>
> #### §6.11.2 Linters — Hylla-owned parse-error detection always
>
> - **Parse-error detection (always on; Hylla-owned):** tree-sitter structural parsing (§1.1.2) MUST succeed for an edit to apply. If the post-edit source text fails tree-sitter parse (the grammar reports a `MISSING` or `ERROR` node covering > 0 bytes of non-whitespace), the edit is automatically rolled back and a structured error is returned to the caller naming the error position and edit that caused it. This invariant applies in mode 3 only (mode 1 and mode 2 do not touch source files). Parse-error detection uses the same concurrent structural parsing path per §1.1.17 and §7.
> - **Style lint (optional; consumer-configurable):** consumers declare per-language linter commands in their config (§3.1.X config cascade; exact keypath TBD by 5.5). Examples: `golangci-lint run`, `eslint`, `ruff check`, `clippy`. Hylla shells out to the declared linter post-edit. On linter failure, the edit is either rolled back (strict mode, default) or marked as `draft` (lenient mode) per consumer policy. No linter is configured by default — this is opt-in. The consumer's linter config is consumer-owned; Hylla does not bundle style linters.
>
> #### §6.11.3 Responsibility boundary summary
>
> | Responsibility | Owner | Configurable? |
> |---|---|---|
> | Parse-error detection | Hylla (always) | No — always on |
> | Source formatting | Hylla (Tier A bundled; Tier B on-demand; Tier C system) | Per-language formatter selection is consumer config |
> | Style lint | Consumer (declared in consumer config) | Yes — opt-in per language |
> | Test execution | NEVER Hylla (§1.1.14) | N/A — consumer orchestrator always |
>
> **Cross-ref:** formatter dispatch + linter dispatch + parse-error structural parsing all run per §1.1.17 (Concurrent-by-construction) and §7 (Execution Model).

### §5.3 Evidence cite

Part VII §VII.6 (lines 486–500): Tier A/B/C formatter table; parse-error detection = always; style-lint = optional + consumer-configurable. Part VII §VII.6.1 cross-ref to VII.5 (tests: never Hylla). §6.8 LSP tier pattern cited as structural template.

---

## §6 Insertion points — builder action sequence

**CRITICAL: Do NOT renumber any existing §1.1.X bullets or §6.X sections.** No existing section is displaced. Insertion-only edits.

Recommended builder order:

1. **Append §1.1.3 expansion** — after the existing §1.1.3 bullet's `*Falsifiable:*` clause, append the two new paragraphs + extended falsifiable clause from §3.2. The existing §1.1.3 text is preserved verbatim; expansion is appended.
2. **Insert §1.1.14 new bullet** — after the §1.1.13 bullet. §1.1.14 text from §4.2 verbatim.
3. **Insert §6.11 new section** — after §6.10's closing content (before the `---` separator that precedes §7). §6.11 text from §5.2 verbatim.
4. **Run sentinel battery** — verify all acceptance criteria in §7 below.

---

## §7 Sentinel battery (builder verification)

### Existence sentinels

- **§13.1** `grep -cE '§1\.1\.3.*file_write_mode|file_write_mode.*sub-axis' SPEC.md` returns ≥1 (mode semantics linked from §1.1.3).
- **§13.2** `grep -cE 'read-only-graph.*DEFAULT.*MVP|DEFAULT.*MVP.*read-only-graph' SPEC.md` returns ≥1 (mode 1 named in §1.1.3 expansion).
- **§13.3** `grep -cE 'shadow-metadata.*MVP|MVP.*shadow-metadata' SPEC.md` returns ≥1 (mode 2 named in §1.1.3 expansion).
- **§13.4** `grep -cE 'hylla-applied.*PLANNED FUTURE|PLANNED FUTURE.*hylla-applied|planned.future.*post-dogfood' SPEC.md` returns ≥1 (mode 3 named as planned-future in §1.1.3).
- **§13.5** `grep -cE 'hylla-applied-with-tests' SPEC.md` returns ≥1 (mode 3 second enum value named).
- **§13.6** `grep -cE '§1\.1\.14' SPEC.md` returns ≥1 (§1.1.14 bullet exists).
- **§13.7** `grep -cE 'never runs tests|MUST NOT run tests' SPEC.md` returns ≥1 (§1.1.14 invariant text).
- **§13.8** `grep -cE 'test runner|test binar|test suite' SPEC.md | grep '§1\.1\.14\|Hylla never'` — OR: `grep -A 5 '§1\.1\.14' SPEC.md | grep -cE 'test runner|test binar'` returns ≥1 (§1.1.14 falsifiable clause names test runner).
- **§13.9** `grep -cE '^### §6\.11' SPEC.md` returns ≥1 (§6.11 section header exists).
- **§13.10** `grep -cE 'Tier A.*pure-Go|pure-Go.*bundled|gofumpt' SPEC.md` returns ≥1 (Tier A formatter named in §6.11).
- **§13.11** `grep -cE 'Tier B.*fetcher|prettier.*ruff|ruff.*prettier' SPEC.md` returns ≥1 (Tier B formatter named in §6.11).
- **§13.12** `grep -cE 'Tier C.*system.*formatter|system-formatter-if-present' SPEC.md` returns ≥1 (Tier C present in §6.11).
- **§13.13** `grep -cE 'needs-formatting|needs.formatting' SPEC.md` returns ≥1 (missing-formatter behavior named in §6.11).
- **§13.14** `grep -cE 'parse-error detection.*always|always.*parse-error detection' SPEC.md` returns ≥1 (parse-error detection invariant in §6.11).
- **§13.15** `grep -cE 'rolled back|auto-rolled-back|automatically rolled back' SPEC.md` returns ≥1 (parse-error auto-rollback behavior in §6.11).
- **§13.16** `grep -cE 'style lint.*optional|optional.*consumer-configurable' SPEC.md` returns ≥1 (style-lint opt-in in §6.11).
- **§13.17** `grep -cE 'golangci-lint|eslint.*ruff|clippy' SPEC.md` returns ≥1 (example linters named in §6.11).
- **§13.18** `grep -cE '§1\.1\.17.*§7|§7.*§1\.1\.17' SPEC.md | grep '6\.11\|linter\|formatter'` — OR: `grep -B 2 -A 2 '§6\.11' SPEC.md | grep -cE '§1\.1\.17|§7'` returns ≥1 (§6.11 contains cross-ref to §1.1.17 and §7 per OWNERSHIP_CONTRACT mandate).
- **§13.19** `grep -cE '§6\.11' SPEC.md` returns ≥1 (§6.11 anchor present in doc).
- **§13.20** `grep -cE 'Part VIII|post-dogfood|planned.future.*6.*12 months' SPEC.md` returns ≥1 (mode-3 deferred-plan forward-pointer in §1.1.3 expansion or §6.11).

### Integrity sentinels (things that MUST NOT appear)

- **§13.21** `grep -cE '^### §6\.12|^### §6\.13' SPEC.md` returns 0 (no spurious §6.12+ sections added).
- **§13.22** `grep -cE '§1\.1\.14.*§1\.1\.15|§1\.1\.15.*§1\.1\.14' SPEC.md` returns 0 (§1.1.14 and §1.1.15 are distinct bullets; §1.1.15 is 5.5-reserved — builder must not fill §1.1.15).
- **§13.23** `grep -cE 'DROP_5\.4|workflow/drops.*5\.4' SPEC.md` returns 0 (no workflow drop-IDs in SPEC diff).
- **§13.24** `grep -cE '\bHylla v2\b|\bHylla 2\b|next-gen Hylla' SPEC.md` returns 0 (no v2 framing).
- **§13.25** `grep -cE 'ObjectCall|ObjectMode|ObjectResult|NoObjectGeneratedError|NewAgentTool' SPEC.md` returns 0 (no fantasy library type names — §14.1 LOCK).
- **§13.26** `grep -cE '^- \*\*§1\.1\.13' SPEC.md` returns ≥1 AND `grep -cE '^- \*\*§1\.1\.14' SPEC.md` returns ≥1 (both §1.1.13 and §1.1.14 exist; §1.1.13 was not accidentally deleted).
- **§13.27** `grep -cE '^### §6\.10' SPEC.md` returns ≥1 AND `grep -cE '^### §6\.11' SPEC.md` returns ≥1 (both §6.10 and §6.11 exist; §6.10 was not accidentally overwritten).

### Cross-ref sentinels

- **§13.28** `grep -cE '§3\.1\.3' SPEC.md | grep -v '(existing)'` — verify §1.1.3 expansion cross-refs §3.1.3 for the sub-axis keypath (builder note: the expansion text in §3.2 explicitly says "(§3.1.3)").
- **§13.29** `grep -A 20 '§6\.11' SPEC.md | grep -cE '§1\.1\.17'` returns ≥1 (§6.11 body cross-refs §1.1.17).
- **§13.30** `grep -A 20 '§6\.11' SPEC.md | grep -cE '§7\b'` returns ≥1 (§6.11 body cross-refs §7).

### Mage verification

- **§13.31** `mage check` from `next/` exits 0. (SPEC.md + any adjacent markdown edits; trivially green for markdown-only changes.)

---

## §8 What 5.4 leaves open (forward-pointers)

- **§8.1** `capability_tier.linter_config` tuple sub-axis keypath for per-language linter commands — shape deferred to 5.5 (config cascade). §6.11 names the consumer-config mechanism without the keypath; 5.5 registers the keypath in §3.1.3 OR in the new §3.1.X config-cascade section.
- **§8.2** `hylla-applied-with-tests` addition to §3.1.3 enum — 5.2-owned table; whether this enum value is added is 5.5+ territory OR requires orch + dev call. Route to orch.
- **§8.3** OWNERSHIP_CONTRACT.md §6 — whether "shells out to linter" requires a new operation-path row → route to orch (orch adds if needed; §6.11 cross-refs §1.1.17/§7 regardless).
- **§8.4** Mode-3 per-language editor adapter drops — far-future (POST-MVP, 6–12 months post-rebuild). DROP_X+N+ scoped per Part VIII.2.
- **§8.5** `[FUTURE §6.11]` bracket-marker in §3.1.3 `file_write_mode` row — the existing §3.1.3 row text says "mode semantics defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop." After 5.4 lands, this forward-pointer resolves. DROP_5b absorbs retroactively OR orch updates §3.1.3 row note in place. Route to orch for tracking.

---

## §9 YAGNI rulings

- **§9.1 Linter command schema:** NOT specified in SPEC (keypath TBD by 5.5). No SPEC text needed here for the linter-command format — 5.5 owns the config cascade keypath definition.
- **§9.2 Formatter binary management protocol:** Tier B `hylla install formatter:<name>` syntax is named here as a behavioral hint only; the exact CLI surface is a future LSP-shipping drop analog. No SPEC section needed beyond §6.11's tier naming.
- **§9.3 Per-tenant linter config:** multi-tenant linter configuration is config-cascade territory (5.5). §6.11 declares linting is consumer-configurable; the per-tenant storage semantics are 5.5-owned.

---

## §10 Sentinel LOCK declarations

### §14.1 LOCK — No fantasy library type names in SPEC text

> **§14.1 LOCK:** SPEC.md MUST NOT name any library-specific types from `charm.land/fantasy` or any other LLM library (`ObjectCall`, `ObjectMode`, `ObjectResult`, `NoObjectGeneratedError`, `NewAgentTool`, `fantasy`, etc.) in the SPEC text produced by 5.4. SPEC §1.1.3 expansion describes BEHAVIOR (what modes do); builder Phase 4 implementation selects the library. Sentinel §13.25 verifies. **No override path.** (Inherited from DROP_5.7 SKETCH §14.14.)

### §14.2 LOCK — §1.1.3 existing text preserved verbatim

> **§14.2 LOCK:** The existing §1.1.3 bullet text (from `**§1.1.3 GDD primitives are core.**` through `*Falsifiable: a rebuild MCP surface that lacks the graph_edit + shadow tool families.*`) MUST appear unchanged in SPEC.md post-diff. The expansion is an APPEND-ONLY operation. Sentinel §13.26 (§1.1.13 and §1.1.14 both exist; §1.1.13 not deleted) is a proxy; builder additionally verifies §1.1.3 text is unchanged. **No override path.**

### §14.3 LOCK — §1.1.14 insert only; §1.1.15 untouched

> **§14.3 LOCK:** The §1.1.15 slot is reserved for 5.5 (config canonical TOML + git-trackable invariant). 5.4 MUST NOT author §1.1.15. Builder inserts §1.1.14 only and leaves the §1.1.15 slot vacant (it does not exist in SPEC until 5.5 builds). Sentinel §13.22 verifies. **No override path.**

### §14.4 LOCK — §6.11 cross-refs §1.1.17 AND §7

> **§14.4 LOCK:** §6.11 MUST contain explicit §-anchor cross-references to both §1.1.17 and §7 per OWNERSHIP_CONTRACT.md §6 mandate. Parse-error detection invokes structural parsing; mode-3 linter + formatter dispatch invokes algorithm-registry operations. These are covered operation paths. The cross-refs are mandatory, not optional. Sentinels §13.29 + §13.30 verify. **No override path.**

### §14.5 LOCK — §3.1.3 table not modified by 5.4

> **§14.5 LOCK:** §3.1.3 is 5.2-owned. 5.4 MUST NOT add rows to or modify the §3.1.3 sub-axis registry table. §6.11 references `§3.1.X config cascade` for the consumer-linter keypath (deferred to 5.5). Sentinel §13.23 (no DROP_5.4 markers in diff) is one guard; builder additionally confirms no §3.1.3 edits in diff. **No override path.**

---

## §11 Structural notes for plan-QA

- §1.1.3 expansion is APPEND-ONLY. Mode 1 and mode 2 semantics are plain prose + bullet list. Mode 3 is named-but-deferred. Cross-refs to §3.1.3 (sub-axis keypath) and §7 (dispatch semantics for mode-2 shadow operations). Part VIII forward-pointer captured as the "6–12 months estimate" + "Mode 3 is named in this invariant and registered in §3.1.3 so the tuple's API does not change when mode 3 ships."
- §1.1.14 is a single bullet in the §1.1.X list. Style mirrors §1.1.13 exactly: bold sentinel + plain invariant statement + italic falsifiable clause.
- §6.11 has three sub-sections (§6.11.1 Formatters, §6.11.2 Linters, §6.11.3 Responsibility boundary summary table). The table mirrors §6.8's LSP tier table structurally. Cross-refs in the §6.11 opener paragraph (not inside sub-section bodies individually) per §14.4 LOCK.
- §6.11 slot is immediately after §6.10. The `---` separator between §6 and §7 moves down (§6.11 inserts before it). Builder verifies no accidental duplication of the separator.

---

## §12 Builder quick-reference checklist

1. Read SPEC.md §1.1.3 bullet (line 19) — verify anchor.
2. Append §1.1.3 expansion text verbatim from §3.2 of this SKETCH.
3. Locate §1.1.13 bullet (line 29) — insert §1.1.14 bullet immediately after.
4. §1.1.14 text verbatim from §4.2 of this SKETCH.
5. Locate §6.10 section end — insert §6.11 section immediately before the `---` separator preceding §7.
6. §6.11 text verbatim from §5.2 of this SKETCH.
7. Run sentinel battery from §7 of this SKETCH (§13.1 through §13.31).
8. Run `mage check` from `next/` — must exit 0.
9. Confirm §14 LOCKs satisfied before declaring droplet done.
