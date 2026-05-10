# DROP_2 — SPEC Synthesis Build QA Falsification

## Synthesis — Round 1

Cold-read adversarial review of `main/SPEC.md` against `RESEARCH_HYLLA_INVENTORY.md`, `RESEARCH_HYLLA_INVENTORY_CLI.md`, `RESEARCH_HYLLA_INVENTORY_CONFIG.md`, `RESEARCH_VISION_DISTILLATION.md`, `RESEARCH_CONSUMER_CONTRACTS.md`, `GDD_IDEA.md`, DROP_1 `SKETCH.md`, DROP_2 `SKETCH.md`, and direct path:line spot-checks against the committed code on `main`.

Per SKETCH §6.4 the build-QA pair sees the SPEC cold (no chat history); attacks are run independently of the proof sibling. Per SKETCH §7.13 acceptance, this falsification additionally attacks placeholder content.

## Verdict

**fail** — three CONFIRMED counterexamples land on load-bearing acceptance criteria (§7.13 sketch acceptance directly contradicted by SPEC §3.8; §1.1.2 invariant evidence cite drifted from actual `ParserPort` shape; SPEC §2.4 method count off-by-one against committed source). Two further `pass-with-mitigations` counterexamples (F5 Tillsyn scope axes, F11 `scoped-chat` tier-vs-sub-axis ambiguity) and one acknowledged-but-not-explicit gap (F12 config-mutation enforcement boundary) raise the verdict from `pass-with-mitigations` to `fail` collectively.

The remaining 14 attack axes are REFUTED with evidence below — the SPEC survives F1, F2 (5/5 path:line spot-checks consistent), F3, F4, F6, F7, F8, F9, F13, F14, F15, F16, F17, F18, F19, F20.

---

## Counterexamples

### CE1 — `[CONFIRMED, severity: high]` SKETCH §7.13 acceptance directly contradicted by SPEC §3.8

**Attack axis (F20-adjacent, derived during F-sweep)**: SPEC commits to satisfying SKETCH §7 (per SPEC §12 last paragraph: "This SPEC commits to satisfying SKETCH §7.1 through §7.13 at drop close").

**Evidence**:

- SKETCH §7.13 (`workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md` line 179): *"**Config-field migration labels.** Every config field surfaced by Agent A's `RESEARCH_HYLLA_INVENTORY.md` (CLI flag, env var, `.hylla/config.toml` field) has an explicit 'carry forward as-is' / 'redesign keeping contract' / 'drop entirely' label in `SPEC.md` §3 (rebuild-target invariants). Catches silent config-field drops during the rebuild. Verifiable: per-field sentinel check."*
- SPEC §3.8 (`SPEC.md:208-209`): *"The rebuild commits to applying carry-forward / redesign / drop labels per config field at rebuild-drop time, with the per-field anchors captured in `RESEARCH_HYLLA_INVENTORY_CONFIG.md`. **No per-field labels are committed in this SPEC** (lighter-touch per dev decision). The §7.13 sentinel verifies labels are applied at SPEC-§3-ingest time during rebuild drops, not at this SPEC's authoring time."*

These are mutually exclusive readings of §7.13. SKETCH §7.13 says labels exist *in this SPEC §3 at drop close*; SPEC §3.8 says labels exist *at rebuild-drop time downstream*. The SPEC is asserting it satisfies §7.13 by re-defining what §7.13 means.

The SPEC §3 entries (3.1-3.8) classify *families* (CLI surface / MCP surface / TUI surface / Ports surface / Service entrypoints / Error contracts / Magefile + non-Go artifacts) — not individual config fields. `RESEARCH_HYLLA_INVENTORY_CONFIG.md` enumerates ~75+ config fields (TOML keys + env-var overrides + CLI flags); none are individually labeled in SPEC §3.

**Mitigation paths** (only orchestrator + dev can pick):
1. Update SPEC §3 to actually carry per-field labels (enumerate every field with one of three classifications) — SKETCH §7.13 honored as written.
2. Update SKETCH §7.13 to acknowledge the deferral pattern (and surface the deferral in `CLOSEOUT.md` § "Acceptance criteria adjusted").
3. Treat SPEC §3.8 + §11.10 as the explicit deferral and document in `CLOSEOUT.md`.

The dev sign-off referenced in SPEC's authoring header ("dev sign-off on 4 SPEC-content decisions during build-QA closeout") may have included this as a 5th decision; if so, the SPEC §3.8 deflection is intentional but the SKETCH §7.13 text was not retconned. Either way, two source-of-truth documents in this drop currently disagree on §7.13 — that is itself a falsification target.

**Severity rationale**: high. SKETCH §7 is the dev-facing acceptance contract for the entire drop; a load-bearing criterion (catches "silent config-field drops during the rebuild") is being deferred into rebuild drops where it no longer prevents what it was written to prevent. If a future rebuild planner looks for the labels and doesn't find them in SPEC, the lighter-touch deflection in §3.8 may be missed.

---

### CE2 — `[CONFIRMED, severity: medium]` SPEC §2.4 `ParserPort` description drifts from committed code

**Attack axis (F2 — drift between research and SPEC; F1 — missing surface attack)**:

**Evidence**:

- SPEC §2.4 (`SPEC.md:103`): *"`ParserPort` (`internal/ports/parser.go`) — 1 method (`Parse(...)` returning `internal/lang/go.File`). Same coupling as LSPPort."*
- Actual `internal/ports/parser.go:11-14`:
  ```go
  type ParserPort interface {
      // ParseFiles parses a set of files and returns per-file DTOs.
      ParseFiles(ctx context.Context, paths []string) ([]golang.File, error)
  }
  ```

The method is `ParseFiles`, not `Parse`. The return type is `[]golang.File` (slice), not `golang.File` (singular). Both axes drifted.

`RESEARCH_HYLLA_INVENTORY.md` line 274 states correctly: *"`ParseFiles(ctx, paths []string) ([]golang.File, error)` — `read`."* — research is right; SPEC paraphrased it inaccurately.

**Severity rationale**: medium. SPEC §2.4 is the rebuild's adapter-contract anchor; future builders writing the language-neutral `Parse[Files]` rebuild adapter will refer to this section. Wrong method name and wrong return-shape mid-cite is exactly the drift §1.1.5 invariant + the consumer-contract baseline are designed to prevent. Not high because the actual file is one `Read` away and a builder will see the truth — but the SPEC's role as truth-source is undermined when its cites don't match.

**Mitigation**: edit SPEC §2.4 to read *"`ParserPort` (`internal/ports/parser.go`) — 1 method (`ParseFiles(ctx, paths []string) ([]golang.File, error)`). Same coupling as LSPPort."*

---

### CE3 — `[CONFIRMED, severity: low-medium]` SPEC §2.4 `StoragePort` method count off-by-one (39 vs 38)

**Attack axis (F2 — drift between research and SPEC)**:

**Evidence**:

- SPEC §2.4 (`SPEC.md:99`): *"`StoragePort` (`internal/ports/storage.go`) — **39 methods** + the `LLMCallLedgerWriter` sub-interface."*
- Actual `internal/ports/storage.go:11-90` enumerates 38 methods on `StoragePort`. Manual count: `InstallSchema`, `Query`, `WriteStructural`, `LookupProjects`, `LookupProjectsIntroduced`, `PreviousSnapshot`, `LookupPackages`, `LookupPackagesIntroduced`, `PackageIDsForFilePaths`, `EmptyPackageIDs`, `ProjectIDsForPackageIDs`, `EmptyProjectIDs`, `LookupBlocks`, `LookupBlocksIntroduced`, `LoadOpenStructuralBatch`, `TouchOpenStructuralMetadata`, `CloseProjects`, `CloseProjectsDefinition`, `ClosePackages`, `ClosePackagesDefinition`, `CloseBlocks`, `CloseBlocksDefinition`, `DeleteRun`, `CloseFilePaths`, `CloseFilePathsDefinition`, `WriteEnrichment`, `LoadBlockEnrichmentInputs`, `LoadPackageEnrichmentInputs`, `LoadProjectEnrichmentInputs`, `LookupEnrichmentSnapshots`, `LoadArtifactMetadata`, `UpsertArtifactMetadata`, `LoadArtifactIndex`, `UpsertArtifactIndex`, `DeleteArtifactIndex`, `ClearRunID`, `CopyBranch`, `DeleteBranch` = 38 methods.

SPEC says 39, actual is 38. Note: DROP_1 SKETCH §11 (`workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md:388`) carries an even older "**95 methods**" count which is wildly wrong — neither cite is correct.

`RESEARCH_HYLLA_INVENTORY.md` lines 198-232 lists the methods; bullet-counting yields ≈38 across the read + mutation buckets. SPEC's "39" appears to be SPEC-original (not from research) and incorrect.

**Severity rationale**: low-medium. Numerical drift on its own is cosmetic, but in a SPEC document whose purpose is to be the rebuild's truth-source, a single-digit count miss against a port the rebuild commits to "carrying forward as-is" (SPEC §3.4) is a contract-fidelity issue. A future planner counting methods in the rebuild branch and finding 38 may hunt for a missing 39th.

**Mitigation**: change SPEC §2.4 line to "**38 methods** + the `LLMCallLedgerWriter` sub-interface".

---

### CE4 — `[CONFIRMED, severity: medium]` SPEC §8.4 misses Tillsyn-specific scope-binding axes named verbatim in research

**Attack axis (F5 — consumer-contract gap)**:

**Evidence**:

- SPEC §8.4 (`SPEC.md:543`): *"Per-kind capability tuple (`tools_allow`, `tier`, scope binding) per Tillsyn's drop_4c_6/4c.7/4c.8 plumbing."*
- `RESEARCH_CONSUMER_CONTRACTS.md` line 237: *"Dev's `agents.toml` declares per-cascade-kind a Hylla capability tuple: `tools_allow = [...]`, plus **Hylla-specific scope (`graph_ref`, `internal_mode`, `visibility_mode`, `test_mode`)**."*

These four scope axes are first-class search-result filters on the committed Hylla MCP tool surface (per `RESEARCH_HYLLA_INVENTORY.md` lines 112-116 — every search/refs/nav tool accepts `visibility_mode`, `test_mode`, `internal_mode`, plus `graph_ref` for cross-graph routing). Pre-binding them via the consumer's `agents.toml` is exactly the §5.1 "scope binding" axis applied to a real consumer.

The SPEC §5.1 row for "Scope binding" says: *"Pre-bound input values: `artifact_ref`, `branch`, `path_prefix`, `node_id`, `subtree_only`"* — but this list excludes the four Tillsyn-cited axes. Either the SPEC §5.1 list is incomplete (missing `graph_ref`, `visibility_mode`, `test_mode`, `internal_mode` as legitimate scope-binding values), OR §8.4's promise of "per-kind capability tuple ... scope binding" is unanchored to a SPEC §5 axis that actually models the four research-named axes.

**Severity rationale**: medium. Tillsyn is named a load-bearing consumer (SPEC §8.4 + DROP_1's primary cited integration point), and the consumer-contract research surfaced four scope axes that materially affect what an `agents.toml` row can express. The SPEC is the truth-source; the rebuild's SPEC §5 scope-binding model has to model the consumer's real shape. The current SPEC §5.1 list reads as a sample; the §8.4 cross-reference back to §5 is silent on which list is canonical.

**Mitigation**: extend SPEC §5.1 row "Scope binding" values to read *"Pre-bound input values: `artifact_ref`, `branch`, `path_prefix`, `node_id`, `subtree_only`, `graph_ref`, `visibility_mode`, `test_mode`, `internal_mode`"* (the four search-filter axes are part of the dynamic-config surface), OR add an explicit §5.1 sub-bullet pointing at §8.4 for Tillsyn's full list.

---

### CE5 — `[CONFIRMED, severity: medium]` SPEC §5.5 introduces `scoped-chat` as both a "tier" AND a "sub-axis" without resolving the contradiction; DROP_1 §8.2 LOCKED 3 tiers

**Attack axis (F19 — tier-name stability; F11 — schema-rewriting consistency)**:

**Evidence**:

- DROP_1 SKETCH §8.2 (`workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md:340`): *"**Capability tier names. [LOCKED: `scoped-read` / `scoped-edit` / `full`. NO `orch` alias.]** Tier names are pure-capability descriptors."*
- SPEC §5.1 row "Capability tier" (`SPEC.md:282`): *"`scoped-read` (default) / `scoped-edit` / `full` (DROP_1 §8.2 LOCKED — no `orch` alias)"* — 3 tiers, matching DROP_1 LOCKED.
- SPEC §5.5 (`SPEC.md:324`): *"Capability tier: a new **`scoped-chat`** sub-axis on `scoped-edit` tier (consumers explicitly opt agents into chat dispatch)."*
- SPEC §7.3 (`SPEC.md:469`): *"**Adding a capability tier** = SPEC-level decision (this SPEC names 3 + `scoped-chat` + the Config-Mutation exclusion); future tiers go in rebuild-drop SKETCHes."*

The two phrasings collide:
- §5.5 says `scoped-chat` is a *sub-axis on* `scoped-edit` — i.e. modifies an existing tier.
- §7.3 says the SPEC names "3 + `scoped-chat`" tiers — i.e. `scoped-chat` is a 4th tier alongside the other three.

A reader implementing the §5.2 join-validation rules cannot tell whether `--tier=scoped-chat` is valid (4-tier reading) or whether chat-dispatch needs a sub-flag like `--tier=scoped-edit --allow-chat=true` (sub-axis reading). DROP_1 §8.2 LOCKED 3 tiers explicitly; SPEC §5.5's "sub-axis" reading is LOCKED-decision-compatible (DROP_1 didn't lock that no future sub-axes exist), but SPEC §7.3's "3 + scoped-chat" reading is structurally a 4-tier model that re-opens the LOCKED decision.

**Severity rationale**: medium. The SPEC is the rebuild's truth-source for the §5 capability-tier model; the contradiction within SPEC means the rebuild planner has to pick a reading. Either reading is plausible — the contradiction is the falsification, not the choice.

**Mitigation**: pick one phrasing throughout. If sub-axis: §5.5 stands as written; §7.3 changes to *"this SPEC names 3 tiers + `scoped-chat` sub-axis on `scoped-edit` + Config-Mutation exclusion"*. If 4th tier: §5.5 changes to *"new tier **`scoped-chat`** above `scoped-edit`"*; the join-validation rules in §5.2 grow a row.

---

### CE6 — `[CONFIRMED, severity: low-medium]` SPEC §5.4 names config-mutation EXCLUDED but SPEC's interface-separation enforcement is silent (F12)

**Attack axis (F12 — config-mutation exclusion enforcement)**:

**Evidence**:

- SPEC §5.4 (`SPEC.md:309`): *"The Config-Mutation class stays on the in-process Go boundary. The rebuild's MCP NEVER advertises tools that mutate the user's Hylla configuration (`SetUpdatePolicy`, `UpsertEnvEntry`, `SaveTUISettings` and equivalents). The TUI keeps direct local control..."*
- SPEC §1.1.5 (`SPEC.md:21`): *"Hexagonal architecture, interface-first ports. Every external dependency goes through an `internal/ports/*` interface. ... Consumer fronts (CLI / TUI / MCP server) are thin frontends over services."*

The TUI today calls config-mutation methods through the `Service` interface (`internal/cli/tui/service.go:84-98` per the consumer-contracts research lines 105-109). If the rebuild's MCP server is *also* a "thin frontend over services" sitting on the same `Service` interface, the MCP server has access to the same `SetUpdatePolicy` / `UpsertEnvEntry` / `SaveTUISettings` methods the TUI calls — the §5.4 invariant ("MCP NEVER advertises tools that mutate the user's Hylla configuration") becomes a property of the *registration layer* (which tools are registered), not of the *service interface* (which methods exist).

The SPEC does not say HOW the boundary is enforced. Three structurally different enforcement options:
- (a) Different interface — MCP server consumes a `ReadOnlyService` interface that omits the 3 config-mutation methods. Compiler-enforced at MCP boundary.
- (b) Tool-list filtering — the same `Service` interface, but `mcp_tools.go`'s `registerTools` never wraps the config-mutation methods. Runtime-enforced.
- (c) Tier gating — registered but tier-gated, with tier always rejecting via the §5.2 join-validation. Runtime-enforced + advertised.

The SPEC says only "NEVER advertises" — implying (b) — but doesn't commit. A future builder implementing §5.4 may pick (b) — leaving the methods on the `Service` interface — and a separate code path (e.g. a tool-test fixture, a future `hylla.config.refresh` extension) could re-introduce the methods through the MCP. (c) has the worst boundary integrity (the methods exist on the wire, only the gate stops them); (a) is the strongest. The SPEC §1.1.5 hex-architecture invariant is silent on this.

**Severity rationale**: low-medium. §5.4's "MCP-EXCLUDED" is a load-bearing safety property (preventing agents from elevating their own gate by mutating config under-the-hood); leaving the enforcement mechanism unspecified means a builder could ship a structurally weak version of the property. Not high because the SPEC is ahead of the rebuild — picking the enforcement is rebuild-drop scope by reasonable reading; but the SPEC §1.1's "Hard invariants (each falsifiable)" framing reads as if §5.4 should itself be a falsifiable invariant, and "no MCP tool advertises config-mutation" is harder to falsify than "no `Service` interface used by MCP includes config-mutation methods."

**Mitigation**: SPEC §5.4 names the enforcement mechanism explicitly (recommend (a) for compiler-level integrity), OR adds the §5.4 boundary as a falsifiable §1.1 invariant (e.g. *"§1.1.X: MCP-facing service interface omits config-mutation methods. Falsifiable: a public method on the MCP-server's service-port that mutates `~/.hylla/.env` or `config.toml`."*).

---

## Counterexamples REFUTED with evidence

### CE-R1 — F1 missing-surface attack
Searched `RESEARCH_HYLLA_INVENTORY.md` (a)–(h) families against SPEC §2.1–§2.8. All eight families have entries. Per-family substantive content present (no TBD/TODO/stub). `dgraph reset / clean / help` mage targets surfaced as mage-only with no CLI peer (research §(g) + SPEC §2.7) — covered.

### CE-R2 — F2 path:line drift (5/5 spot-checks)
- SPEC §1.1.2 cites `internal/adapters/parser/treesitter/parser.go:12-13` — verified, lines 12-13 are the tree-sitter imports as claimed.
- SPEC §2.2 cites `internal/cli/mcp_tools.go:registerTools` lines 19-212 + 14 `AddTool` lines (24/28/33/46/56/63/69/77/85/112/131/148/161/175/187/208) — research line 64 confirms 16 `AddTool` calls, SPEC line 64 lists 14 lines + claims 16 tools. Counting SPEC's listed lines: 24, 28, 33, 46, 56, 63, 69, 77, 85, 112, 131, 148, 161, 175, 187, 208 = 16 lines. SPEC's prose "AddTool calls at lines 24/28/33/46/56/63/69/77/85/112/131/148/161/175/187/208" is 16 entries — consistent.
- SPEC §2.4 `LSPPort`: 4 methods. Verified `internal/ports/lsp.go:11-20` — `Definition`, `PackageInfo`, `References`, `Doc`. ✓
- SPEC §8.4 cites `tillsyn/main/internal/app/dispatcher/cli_claude/render/render.go:217-219` quote "Hylla awareness deliberately omitted per F.7.10" — verified, lines 217-219 of that file carry that exact comment.
- SPEC §2.7 says `dgraph_command.go:153` registers 5 dgraph subcommands — verified, `cmd.AddCommand(listCmd, startCmd, stopCmd, destroyCmd, logsCmd)` is at that exact line.

(Drift CE2 + CE3 above are picked up via this F2 sweep but report independently.)

### CE-R3 — F3 unsupported invariant on §1.1.4
Constructed scenario: a consumer's `agents.toml` carries per-kind tuples that effectively gate by agent kind (researcher → read-only; builder → graph_edit). Hylla's code reads the tuple and registers the gated surface — Hylla's code *does not branch on agent identity*; the consumer's config does. The §1.1.4 falsification criterion ("any rebuild code path that branches on agent kind") is preserved: Hylla code branches on tuple-content, not on the string "research" or "builder". Invariant survives.

### CE-R4 — F4 vision-claim drift (DAG / three-tier / versioning)
- SPEC §1.1.8 quotes "0.x.y forever" and cites `hylla-architecture.md §6.3` — preserves the load-bearing constraint.
- SPEC §4.4 names cross-repo dependency DAG citing `hylla-architecture.md §4` — preserves the framing.
- SPEC §4.5 names three-tier model citing `hylla-architecture.md §1.1` — preserves Platform / Tooling / Product split.
- SPEC §1.4 / §8 capture both build-order and primary-UI framings — preserves the two-framings rule.

No drift on these axes.

### CE-R5 — F6 capability-axis confusion
SPEC §5.1 NOTE explicitly addresses this: *"these 5 axes are dynamic-config knobs the consumer composes per spawn. They are ORTHOGONAL TO the 5 capability classes named in §5.3 below ... Same number — different concept. The §5.1 axes parameterize the §5.3 classes; do not conflate."* The disambiguation is in the SPEC body, exactly where a reader needs it. Not ambiguous.

### CE-R6 — F7 successor-framing leak
Grep over SPEC.md `\b[Vv][12]\b` / `successor` / `Mark II` / `version 2` / `revision 2` matches: SPEC §0 (the standalone pre-MVP advisory) names the banned phrases as a rule statement (allow-listed); SPEC §10.1 cites `feedback_no_v2_naming.md` (allow-listed); third-party references to `Charm v2`, `lipgloss/v2`, `bubbletea/v2`, `Astro 5`, `golangci-lint v2`, `GoReleaser v2`, `Dgraph v25`, `dgraph_v25.dql` all third-party (allow-listed per task-prompt). DROP_1 / DROP_2 / drop_4c_6 / 4c.7 / 4c.8 are Tillsyn drop numbers (allow-listed). No leaks in own-prose found.

### CE-R7 — F8 HTTP MCP target leak
SPEC §1.1.1 marks HTTP "dropped entirely (it lives only in §10 migration and §11 deferred, never as a target capability)". §3.2 marks HTTP as "Drop entirely". §10.5 covers the migration drop. §11 carries no HTTP-as-target deferral. §5.1 row "Transport" lists only `stdio` as a value. No HTTP leak as target capability.

### CE-R8 — F9 polyglot day-one verification (Go + Python + TS/JS + Rust)
SPEC §6.5 names the 4 languages as MVP. The "day-one" rule is invariant §1.1.2; the language list is rebuild-MVP scope. Whether 4 adapters land on day one of the rebuild or evolve through 4 successive rebuild drops is rebuild-drop scope, not SPEC scope — the SPEC names the contract (§6.1) and the initial set (§6.5). The "day one" framing in §1.1.2 refers to grammar-registration architecture being polyglot from the rebuild's start, not to all 4 languages shipping in one drop. SPEC §1.1.2 talks about polyglot grammar architecture, not polyglot binary release. Consistent.

### CE-R9 — F10 GDD primitives core
SPEC §1.1.3 names `hylla.graph_edit.{add_node, add_edge, update_metadata, remove_edge}` (DROP_1 §8.4 LOCKED) + `hylla.shadow.{copy, delete, diff, merge}`. DROP_1 SKETCH §7.3 (lines 307-315) names exactly these 4 graph_edit + 4 shadow tools. 1:1 match. No drift.

### CE-R10 — F13 algorithm-vs-quantitative-invariant tension
§4.3 commits to lighter-touch (consumers pick algorithms per relation_kind). §1.2.4 commits to "rebuild MCP must measurably beat raw Grep on the library-name-lookup axis." §5.9 names 4 concrete commitments to satisfy §1.2.4 (imports facet, qualified-ident tokenization, `hylla.imports.find` reverse-lookup tool, behavior-vs-data-carrier ranking bias). These commitments are about *search semantics*, not cross-artifact-edge algorithms — different scope. Cross-artifact algorithms (§4.3) stay open; search-semantics algorithms (§5.9) are committed because they're the consumer-facing primitives. No contradiction.

### CE-R11 — F14 storage-shape local-vs-hosted
SPEC §4.7 says edges live in DGraph schema (per `dgraph_v25.dql`) extended with §4.1 fields. SPEC §9.2 says hosted API "same logical operations as the stdio MCP ... re-exposed over HTTPS". §11.7 defers hosted Hylla HTTP+WS API implementation. The reader can infer hosted shares the local logical model; storage backing is not committed for hosted (deferred to that future drop). Fair deferral; not a falsification — the SPEC's commit-to-defer pattern (§11.7) is honest about the gap.

### CE-R12 — F15 `tillsyn/main` claim verification
SPEC §8.4 quotes `tillsyn/main/internal/app/dispatcher/cli_claude/render/render.go:217-219` "Hylla awareness deliberately omitted per F.7.10" — verified above (CE-R2). SPEC §1.4 cites `hylla-architecture.md §1.1` "Electron desktop app primary audience" — text matches the planning doc convention. SPEC §11.8 cites the same `render.go` lines — same quote, consistent.

### CE-R13 — F16 acceptance §7.10/§7.11 closeout-time commitment
SPEC §12 last paragraph says the SPEC commits to satisfying SKETCH §7.1-§7.13 "at drop close." SKETCH §7.10 (`mage check` green) + §7.11 (Hylla self-reingest) are closeout-time gates run by `WORKFLOW.md` Phase 6/7. The SPEC's job is to be authored such that those gates pass — it is not the SPEC's job to run them. SPEC §12 acknowledges this. Fair. No falsification.

### CE-R14 — F17 Dgraph version pin
SPEC §2.8 names `dgraph_v25.dql`; §3.7 says "carry forward as-is" with "Dgraph version-pin updates as needed". §11.7 + §11.4 are explicit about deferred items. The Dgraph version-pin commitment is appropriately scoped to the current pin (v25) and explicitly leaves room for updates as Dgraph evolves. The SPEC is not over-committing to a particular Dgraph future. Fair.

### CE-R15 — F18 Hylla self-reference / research proposal
SPEC §1.3 cites the research proposal verbatim ("a living multi-domain knowledge graph designed to accelerate cross-disciplinary discovery"); SPEC §12 references the file. The proposal's framing is captured at the mission level (§1) and the cross-artifact-graph level (§4 + §1.3 explicitly). No load-bearing constraint from the proposal that's missing from the SPEC has been surfaced.

### CE-R16 — F20 untouched attack axes (error-message migration; 19 mage targets)
- 19 mage targets — SPEC §2.7 names all 19 (9 unnamespaced + 2 ui:* + 8 dgraph:*); SPEC §3.7 classifies the magefile + non-Go artifacts surface as "carry forward as-is" + "redesign keeping contract" (mage checkLive rationalization) + "drop entirely: none". Family-level classification, but acceptable for §3 scope.
- Error-message contract migration — SPEC §3.6 commits 5 stringly-typed errors → typed sentinels (`ErrArtifactMetadataNotFound` etc.). The rebuild migration cost is contained: callers using `errors.Is` will work post-rebuild; callers string-matching error prose will break. SPEC could be more explicit about the migration cost for string-matching consumers, but the typed → typed migration commitment is unambiguous. Soft.

---

## Summary

- **3 CONFIRMED counterexamples at high+medium severity** — CE1 (SKETCH §7.13 vs SPEC §3.8 contradiction), CE2 (`ParserPort` method-name + return-type drift), CE3 (`StoragePort` count off-by-one).
- **2 CONFIRMED counterexamples at medium severity** — CE4 (Tillsyn-specific scope axes missing from §5.1 / §8.4), CE5 (`scoped-chat` tier-vs-sub-axis contradiction in §5.5 vs §7.3).
- **1 CONFIRMED counterexample at low-medium severity** — CE6 (config-mutation exclusion enforcement mechanism unspecified).
- **16 attack axes REFUTED** with evidence (CE-R1 through CE-R16).

**Verdict: fail.** CE1 alone is high-severity (load-bearing acceptance criterion contradicted); CE2 + CE3 are correctness drifts on the document the rebuild treats as truth-source; CE4 + CE5 are real ambiguities a builder cannot resolve from the SPEC alone. The drop should not close on this draft; one revision pass addressing CE1-CE6 should make the SPEC pass-with-mitigations.

Recommended cleanup order:
1. CE1 — orchestrator + dev decide: SPEC §3 grows per-field labels, OR SKETCH §7.13 retconned with deferral acknowledgment in CLOSEOUT.
2. CE2 — single-line edit to SPEC §2.4 (`Parse` → `ParseFiles`; `golang.File` → `[]golang.File`).
3. CE3 — single-line edit to SPEC §2.4 (39 → 38).
4. CE4 — extend SPEC §5.1 row "Scope binding" values OR add §8.4 cross-link.
5. CE5 — pick sub-axis OR 4th-tier reading; align §5.5 + §7.3.
6. CE6 — name the enforcement mechanism in SPEC §5.4 OR promote the boundary to a §1.1 falsifiable invariant.

---

## Hylla Feedback

- **Query**: `mcp__hylla__hylla_search_keyword(query="DROP_1 SKETCH LOCKED §8.4 graph_edit shadow", fields=["content"], limit=5)`.
- **Missed because**: Hylla returned five Tillsyn `internal/app/*` Go matches for keywords "LOCKED" / "shadow" / "graph_edit" — none from the Hylla repo's own DROP_1 SKETCH (Hylla doesn't index its own non-Go markdown). Expected: a hit on the DROP_1 SKETCH section §8.4. Hylla is Go-only today, so this miss is structural, not a search-quality bug.
- **Worked via**: `Read` on `workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md` lines 300-428 directly — single-shot, found the §8.4 LOCKED text on line 342.
- **Suggestion**: when an `artifact_ref=github.com/evanmschultz/hylla@main` query terms include filenames matching `*.md` known to live in the repo's `workflow/drops/`, Hylla could short-circuit to a "this content is non-Go, use Read directly" response instead of returning unrelated cross-artifact Go matches. Or expand ingest to cover repo-local markdown (the Tillsyn dogfooding axis already has this on its roadmap).
- **Other Hylla queries this round**: none (the rest of the falsification ran on direct `Read` of the in-repo markdown + Go source — Hylla is Go-only and the SPEC + research deliverables are markdown).
