# Plan QA Proof — Round 2

**Verdict:** `pass`
**Round:** 2 (post-R3 absorption)
**Reviewing:** R3 absorption of 9 R1 falsification findings + 4 design picks (commit `d2778d7`)

R3 cleanly absorbed every R1 falsification finding. Every previously-loose AC is now tight; every prior cross-ref miscite is corrected; every prior deferred-to-builder decision is now committed; the 4 dev-approved design picks (batch methods, version-on-Node, composition Node, drop StorageConfig from port) all surface coherently in both droplet 7.0's `§2.10 content scope` block and droplet 7.1's `DTO types to introduce` block. The drop's 3-droplet sequential shape (7.0 SPEC author → 7.1 interface + DTOs → 7.2 fake + tests) is structurally sound and acceptance-criterion-tight against current `SPEC.md`.

## Premises (what must hold for PASS)

- **P1.** B.1 absorption: every place the plan names the method set, it commits exactly 9 methods (`UpsertArtifact`, `DeleteArtifact`, `WriteNode`, `WriteNodes`, `WriteEdge`, `WriteEdges`, `ReadNode`, `QueryNodes`, `Close`) — no "≥5", no soft count.
- **P2.** B.2 absorption: `Version core.Version` lands on both `NodeCore` and `Edge`; node + edge identity carries version explicitly per §3.1.2 + §3.1.13.
- **P3.** D.1 absorption: `Node` is a composition struct with 4 typed extension pointers (`CodeExt *CodeNodeExt`, `DocExt *DocNodeExt`, `ConceptExt *ConceptNodeExt`, `PaperExt *PaperNodeExt`); fail-loud invariant on `Core.Kind` prefix ↔ ext-pointer-set is documented; 7.1 A3 lists all 9 DTO types; 7.2 A4 requires mixed-extension test data.
- **P4.** D.2 absorption: every `NodeQuery` SPEC cite reads `§1.1.16 + §4.7` (the correct query-contract anchors); no surviving `§3.1.3` mis-cite.
- **P5.** F absorption: A7.0.2 reads "exactly 9 methods" verbatim — tightened from R1's "≥5" lower-bound.
- **P6.** L.1 + L.2 absorption: no `StorageConfig` at port level. A7.0.3 reads "NO `StorageConfig` struct at port level — adapter constructors own their own config types." Old StorageConfig-named AC slot is gone; AC list renumbers cleanly A7.0.1 → A7.0.6 with no gaps.
- **P7.** M absorption: `NodeQuery` field set committed verbatim as `{ArtifactRef core.ArtifactRef, Kind string, Limit int, Cursor string}` in both droplet 7.0's §2.10-scope block and droplet 7.1's quick-reference block; no builder-deferral hedge.
- **P8.** N absorption: §2.10 scope item 7 contains the explicit LLM-call-ledger deferral note routing the surface to a future `LLMLedgerPort`.
- **P9.** Proof 1.1 (R1 low-severity cosmetic) absorption: A7.0.5's example list-prefix for the DROP_6 §11.10 entry reads `4.` — matches the actual SPEC §11.10 list position for DROP_6.
- **P10.** SPEC cross-refs ground out against current `SPEC.md` content for §1.1.16, §1.1.17 (d), §3.1.1, §3.1.2, §3.1.13, §4.1, §4.2.1, §4.2.2, §4.7, §11.10 DROP_6 entry.
- **P11.** Droplet shape is coherent: 3 droplets with sequential `blocked_by` chain 7.0 → 7.1 → 7.2; each AC is yes/no verifiable.
- **P12.** Hexagonal compliance: interface lands in `internal/ports/storage.go`; DTOs live in `internal/ports/`; no DGraph-specific types leak into the port package.

## Evidence

| Premise | Evidence | Source |
|---|---|---|
| P1 | "§2.10 names exactly 9 methods on `StoragePort`: `UpsertArtifact`, `DeleteArtifact`, `WriteNode`, `WriteNodes`, `WriteEdge`, `WriteEdges`, `ReadNode`, `QueryNodes`, `Close`." | `PLAN.md:30` (A7.0.2) |
| P1 | All 9 methods enumerated with signatures + groundings in droplet 7.0's `§2.10 scope` block | `PLAN.md:41–49` |
| P1 | 7.1 reference block re-enumerates the same 9 split into 5 groups | `PLAN.md:105–109` |
| P1 | FakeStorage shape hint cites all 9 (one `*Err` per write + lifecycle, one `*Result+*Err` pair per read) | `PLAN.md:147–160` |
| P1 | "Builder adapts field names to the final 9-method set from 7.1." | `PLAN.md:163` |
| P2 | `NodeCore` row: "Carries `Version core.Version` as part of node identity per §3.1.2 + §3.1.13 — every write commits a `version_start`." | `PLAN.md:52` |
| P2 | `Edge` row: "carrying `Version core.Version` as part of edge identity per §3.1.2" | `PLAN.md:58` |
| P2 | 7.1 reference block: `NodeCore` "including `Version core.Version` field. Carries `version_start` for every write per §3.1.2 + §3.1.13." | `PLAN.md:113` |
| P2 | 7.1 reference block: `Edge` "carrying `Version core.Version`. Builder derives from SPEC §4.1 edge-level fields per §2.10 guidance." | `PLAN.md:116` |
| P3 | `Node` row: "composition struct: `Core NodeCore` plus four optional extension-pointer fields (`CodeExt *CodeNodeExt`, `DocExt *DocNodeExt`, `ConceptExt *ConceptNodeExt`, `PaperExt *PaperNodeExt`). ... Extension-pointer-set MUST match `Core.Kind` prefix; mismatch is an explicit error at boundary (per [[fail-loud-always]])." | `PLAN.md:57` |
| P3 | All 4 `*Ext` types declared individually with kind-prefix predicates: `CodeNodeExt` (code.*), `DocNodeExt` (doc.*), `ConceptNodeExt` (concept.*), `PaperNodeExt` (paper.*) | `PLAN.md:53–56` |
| P3 | Fail-loud invariant restated in §2.10 fail-loud section: "`Node.Core.Kind` prefix must match the set extension pointer: e.g. `Core.Kind = \"code.Block\"` requires `CodeExt != nil` and `DocExt == ConceptExt == PaperExt == nil`. Mismatch at port boundary MUST return an explicit error — never silently ignore the inconsistency." | `PLAN.md:73` |
| P3 | 7.1 A3 enumerates all 9 DTO types: `NodeCore, CodeNodeExt, DocNodeExt, ConceptNodeExt, PaperNodeExt, Node, Edge, ArtifactMeta, NodeQuery` | `PLAN.md:88` |
| P3 | 7.2 A4: "Tests include at least one case with mixed `CodeExt`/`DocExt` populated nodes to exercise the composition pattern." | `PLAN.md:137` |
| P3 | 7.2 FakeStorage shape hint footer: "must include test data using mixed extension types (e.g. one `Node` with `CodeExt` populated and one with `DocExt` populated) to exercise the composition pattern." | `PLAN.md:163` |
| P4 | `QueryNodes` row: "grounded in §1.1.16 + §4.7" | `PLAN.md:48` |
| P4 | `NodeQuery` DTO row: "Grounded in §1.1.16 + §4.7." | `PLAN.md:60` |
| P4 | 7.1 ReadNode/QueryNodes reference block: "(§3.1.2 version-pinned read; §1.1.16 + §4.7)." | `PLAN.md:108` |
| P4 | 7.1 NodeQuery reference block: "Grounded in §1.1.16 + §4.7." | `PLAN.md:118` |
| P4 | Zero matches for `§3.1.3` anywhere in `PLAN.md` (live `rg -n "§3\.1\.3" PLAN.md` returns no hits) | live `rg` |
| P5 | A7.0.2 reads "exactly 9 methods" — verbatim exact-match wording, not "≥5" | `PLAN.md:30` |
| P5 | Zero matches for `≥5 \|≥ 5` anywhere in `PLAN.md` (live `rg`) | live `rg` |
| P6 | A7.0.3: "NO `StorageConfig` struct at port level — adapter constructors own their own config types." | `PLAN.md:31` |
| P6 | §2.10 scope item 3: "NO `StorageConfig` at port level — adapter constructors carry their own concrete configuration. `dgraphstorage.New(cfg dgraphstorage.Config) ports.StoragePort` owns DGraph-specific fields (address, schema path) in the adapter package... Logger's `LoggerConfig` does not transfer as precedent: its fields (Level/Output/AddSource/Component) are stdlib-generic; storage has no equivalent generic cross-adapter config surface." | `PLAN.md:62` |
| P6 | AC list runs A7.0.1, A7.0.2, A7.0.3, A7.0.4, A7.0.5, A7.0.6 — six ACs, contiguous, no gap | `PLAN.md:29–34` |
| P7 | §2.10 scope item 2 commits the field set verbatim: "`NodeQuery{ArtifactRef core.ArtifactRef, Kind string, Limit int, Cursor string}`. Grounded in §1.1.16 + §4.7. Future filters extend via sub-fields without breaking the interface." | `PLAN.md:60` |
| P7 | 7.1 reference block re-commits identical shape: "`{ArtifactRef core.ArtifactRef, Kind string, Limit int, Cursor string}`. Grounded in §1.1.16 + §4.7." | `PLAN.md:118` |
| P7 | `QueryNodes` interface signature in §2.10 commits "(ctx context.Context, q NodeQuery)" — accepts the typed struct, not a builder-deferred shape | `PLAN.md:48` |
| P8 | §2.10 scope item 7: "**LLM-call-ledger deferral note**: \"LLM-call-ledger persistence (current-tree `LLMCallLedgerWriter`) is deferred to a separate future `LLMLedgerPort`; it is NOT part of `StoragePort` scope.\"" | `PLAN.md:77` |
| P9 | A7.0.5: "mirrors how the DROP_6 entry references §2.9: `\"4. **DROP_6**: \`Logger\` port (slog-backed; §2.9 + §1.1.19).\"`" — prefix `4.` matches SPEC §11.10 actual list position | `PLAN.md:33` |
| P9 | SPEC §11.10 line 1717: "4. **DROP_6**: `Logger` port (slog-backed; §2.9 + §1.1.19). ..." — confirms DROP_6 is the 4th entry | `SPEC.md:1717` |
| P10 | §1.1.16 declares "Write-op symmetric filtering ... a write attempt on a node of a disallowed kind raises a structured `out-of-scope-write` error" — exactly the contract §2.10 fail-loud item documents | `SPEC.md:41` |
| P10 | §1.1.17 (d) declares "any DB write path that serializes writes when batching is safe" — falsifiable that PLAN.md fail-loud invariant block translates into the §2.10 contract | `SPEC.md:42` |
| P10 | §3.1.1 declares "`ArtifactRef = (artifact_id, branch)` as the foundation key" — grounds `UpsertArtifact`/`DeleteArtifact` first param | `SPEC.md:244` |
| P10 | §3.1.2 declares "`version_start` / `version_end` time-travel schema. Reads default to current (`version_end IS NULL`)..." — grounds `ReadNode` default-to-current | `SPEC.md:245` |
| P10 | §3.1.13 declares "an `(artifact_ref, branch)` snapshot moves FORWARD only — once a commit is ingested, you cannot ingest an EARLIER commit." — grounds forward-only write fail-loud invariant | `SPEC.md:314` |
| P10 | §4.1 enumerates edge fields: `source_node_id`, `target_node_id`, `relation_kind`, `algo_provenance`, `confidence`, `metadata`, `provenance.*`, `version_start/end` — grounds `Edge` DTO derivation | `SPEC.md:485–495` |
| P10 | §4.2.1 declares four type families: `doc.*`, `concept.*`, `paper.*`, `code.*` — exactly the 4 extension namespaces `Node` composes | `SPEC.md:534–578` |
| P10 | §4.2.2 declares "Language-neutral core (`code.Block`)" + "Per-language extension types" — exactly the composition pattern §2.10 scope item 2 mirrors | `SPEC.md:582–597` |
| P10 | §4.7 declares "Edges live in the existing DGraph schema ... extended with the §4.1 fields. Schema versioning per the existing `version_start/end` machinery handles edge evolution." — grounds `Node`/`Edge` storage shape | `SPEC.md:685–687` |
| P10 | §11.10 list line 1718: "5. **DROP_7**: `StoragePort` interface (no implementation; sets contract for DGraph adapter)." — A7.0.5's update target | `SPEC.md:1718` |
| P11 | 7.0 `Blocked by: —`; 7.1 `Blocked by: 7.0`; 7.2 `Blocked by: 7.1` | `PLAN.md:26, 84, 132` |
| P11 | Each AC is a yes/no rg / file-existence / interface-satisfaction / mage-target / structural-content check | `PLAN.md:29–34, 86–94, 134–140` |
| P12 | 7.1 Paths: `internal/ports/storage.go`; 7.1 A8: "No import of any adapter package (`internal/adapters/*`) from `internal/ports` — hexagonal invariant §1.1.5." | `PLAN.md:82, 93` |
| P12 | 7.2 Paths: `internal/ports/storage_fake.go`, `internal/ports/storage_test.go` — both in `internal/ports/`, flat-structure per DROP_5c CE-2 | `PLAN.md:130` |
| P12 | §2.10 scope item 3: DGraph-specific fields explicitly excluded from port-level types | `PLAN.md:62` |
| P12 | §2.10 scope item 4: "Default DGraph adapter: `internal/adapters/storage/dgraph/`" — adapter package, separate from port package | `PLAN.md:64–66` |
| P12 | "Flat-structure convention enforced" Notes subsection confirms | `PLAN.md:179–181` |

## Trace or cases

**Case 1 — R1 finding B.1 (batch-write primitive missing) is closed.** R1 falsification: "`WriteNode(ctx, node Node) error` is singular — no `WriteNodes(ctx, nodes []Node) error` and no batch-write doc." R3 now declares 9 methods including `WriteNodes(ctx context.Context, nodes []Node) error` and `WriteEdges(ctx context.Context, edges []Edge) error` at PLAN.md:44 + 46. Both rows explicitly cite "concurrent-batchable per §1.1.17 (d). Adapter MAY fan-out to parallel DGraph mutations; serializing when batching is safe is a violation of §1.1.17 (d)." Fail-loud invariant block also documents the §1.1.17 (d) constraint: "`WriteNodes`/`WriteEdges` implementations MUST NOT serialize writes when concurrent fan-out is safe — §1.1.17 (d) falsifiable invariant." (PLAN.md:75). 7.2 A4 explicitly requires tests for both singular AND batch write methods (PLAN.md:137 + 163). Closed.

**Case 2 — R1 finding B.2 (version coordinate dropped from write signatures) is closed.** R1 falsification: "`WriteNode(ctx, node Node) error` signature does NOT take a `Version` parameter ... `Node` field set [is] deferred ... ambiguous." R3 commits to design option (a) — Node carries Version — via two binding statements: (i) `NodeCore` carries `Version core.Version` per §3.1.2 + §3.1.13 (PLAN.md:52 + 113); (ii) `Edge` carries `Version core.Version` per §3.1.2 (PLAN.md:58 + 116). Both statements appear in both the §2.10 scope block (droplet 7.0's authoritative source) AND in droplet 7.1's reference block (builder-facing). Version commitment is mirrored consistently across both blocks. Closed.

**Case 3 — R1 finding D.1 (Node cannot represent §4.2.1 four type families) is closed.** R1 falsification listed four mitigation paths (a) open `map[string]any`; (b) discriminated union; (c) per-family methods; (d) universal-fields + composition. R3 picks (d) — composition struct with 4 typed extension pointers. The composition shape is fully specified: `Node` row at PLAN.md:57 declares all 4 pointers by name with full type names. All 4 `*Ext` types are independently declared at PLAN.md:53-56 with kind-prefix predicates (CodeExt → code.*; DocExt → doc.*; ConceptExt → concept.*; PaperExt → paper.*). Fail-loud rule on Core.Kind prefix ↔ ext-pointer-set is documented twice — once in the DTO row at PLAN.md:57 and once in the fail-loud invariant block at PLAN.md:73. 7.1 A3 lists all 9 DTO types (PLAN.md:88). 7.2 A4 explicitly requires mixed-extension test data (PLAN.md:137 + 163). The composition design mirrors §4.2.2's own decomposition pattern at SPEC.md:582-597 (language-neutral core + per-language extensions). Closed.

**Case 4 — R1 finding D.2 (NodeQuery shape pointer wrong domain) is closed.** R1 falsification: "Pointing `NodeQuery` at §3.1.3 is a category error. ... Fix: change the planner's citation to `§1.1.16 + §4.7`." R3 grounds every NodeQuery cite as `§1.1.16 + §4.7` — at PLAN.md:48 (`QueryNodes` row), :60 (NodeQuery DTO row), :108 (7.1 reference block), :118 (7.1 NodeQuery reference). Live `rg -n "§3\.1\.3" workflow/drops/DROP_7_STORAGE_PORT/PLAN.md` returns zero matches. Closed.

**Case 5 — R1 finding F (A7.0.2 ≥5 too loose) is closed.** R1 falsification: "DROP_7 enforces only a lower bound. A builder could legitimately ship §2.10 with 5 / 6 / 7 / 12 / 30 methods and pass A7.0.2." R3 tightens A7.0.2 to "exactly 9 methods on `StoragePort`: `UpsertArtifact`, `DeleteArtifact`, `WriteNode`, `WriteNodes`, `WriteEdge`, `WriteEdges`, `ReadNode`, `QueryNodes`, `Close`." (PLAN.md:30). Exact-method-set enumeration matches the DROP_6 droplet 6.1 A2 precedent ("`Logger` interface declares exactly 5 methods..."). Live `rg -n "≥5\|≥ 5" workflow/drops/DROP_7_STORAGE_PORT/PLAN.md` returns zero matches. Closed.

**Case 6 — R1 findings L.1 + L.2 (StorageConfig hexagonal leak) are closed.** R1 falsification: "Putting `dgraph_addr + schema_path` (DGraph-specific!) into a port-level `StorageConfig` couples the port layer to DGraph. ... Mitigation paths: Drop `StorageConfig` from the port package entirely..." R3 picks the drop-StorageConfig-from-port option. A7.0.3 reads: "NO `StorageConfig` struct at port level — adapter constructors own their own config types." (PLAN.md:31). §2.10 scope item 3 (PLAN.md:62) reinforces with the full design rationale: DGraph adapter owns its own `dgraphstorage.Config` struct in `internal/adapters/storage/dgraph/`; Logger's `LoggerConfig` does NOT transfer as precedent because its fields are stdlib-generic while storage has no equivalent generic-cross-adapter config surface. ACs renumbered cleanly A7.0.1 → A7.0.6 (6 ACs, no gaps) compared to R1's A7.0.1 → A7.0.7 (7 ACs including the StorageConfig slot). Closed.

**Case 7 — R1 finding M (NodeQuery field set deferred to builder) is closed.** R1 falsification: "Plan defers `NodeQuery`'s field set to builder ... Risk: builder picks a query shape that doesn't map cleanly to DROP_11's DQL query patterns ... A minimal commitment: `NodeQuery{ ArtifactRef core.ArtifactRef; Kind string; Limit int; Cursor string }`." R3 commits the exact suggested shape verbatim in both droplet 7.0's §2.10 scope block (PLAN.md:60) and droplet 7.1's reference block (PLAN.md:118). Field set is identical character-for-character across both surfaces. No builder-deferral hedge survives. Closed.

**Case 8 — R1 finding N (LLM-call-ledger silently dropped) is closed.** R1 falsification: "Plan currently doesn't note this. Recommend §2.10 closing prose include: 'LLM-call ledger persistence is owned by a separate `LLMLedgerPort` in a future drop; not part of StoragePort.'" R3 adds the deferral note at §2.10 scope item 7 (PLAN.md:77): "LLM-call-ledger persistence (current-tree `LLMCallLedgerWriter`) is deferred to a separate future `LLMLedgerPort`; it is NOT part of `StoragePort` scope." Routing surfaces the gap explicitly per [[fail-loud-always]] discipline — no silent inheritance. Closed.

**Case 9 — Proof R1 finding 1.1 (A7.0.6 list-prefix typo) is closed.** R1 proof finding: planner quoted DROP_6's §11.10 line with prefix `6.` but the actual SPEC §11.10 list-marker is `4.`. R3 absorption: the prior A7.0.6 (§11.10-reference AC) is renumbered to A7.0.5, and the quoted prefix is corrected to `4.` matching SPEC §11.10's actual numbering. Live SPEC line 1717 reads "4. **DROP_6**: `Logger` port (slog-backed; §2.9 + §1.1.19)." — verbatim match to A7.0.5's quote. Closed.

**Case 10 — SPEC cross-ref grounding spot-check.** Sampled 6 cross-refs (the most load-bearing for §2.10):
- **§1.1.16**: SPEC.md:41 declares write-op symmetric filtering invariant. §2.10 fail-loud item 1 (PLAN.md:71) translates into the §2.10 contract: "Any `WriteNode`/`WriteNodes` that attempts to write a node of a kind outside the caller's scope MUST return a structured error (per §1.1.16 write-op symmetric filtering)." Grounded.
- **§1.1.17 (d)**: SPEC.md:42 declares "any DB write path that serializes writes when batching is safe" as falsifiable. §2.10 fail-loud item 5 (PLAN.md:75) restates: "`WriteNodes`/`WriteEdges` implementations MUST NOT serialize writes when concurrent fan-out is safe — §1.1.17 (d) falsifiable invariant." Grounded.
- **§3.1.1**: SPEC.md:244 declares `ArtifactRef = (artifact_id, branch)`. PLAN.md:41-42 routes `UpsertArtifact` and `DeleteArtifact` first param through `core.ArtifactRef`. Grounded.
- **§3.1.2**: SPEC.md:245 declares `version_start/version_end` time-travel + default-to-current read semantic. PLAN.md:47 `ReadNode` row: "version-pinned default to current (`version_end IS NULL`) per §3.1.2." Grounded.
- **§3.1.13**: SPEC.md:314 declares forward-only ingest. PLAN.md:72 fail-loud item 2: "Forward-only ingest (§3.1.13): if `WriteNode`/`WriteNodes` detects an earlier version being re-written for the same `(ArtifactID, Branch, id)`, it MUST return a structured error." Grounded.
- **§4.2.2**: SPEC.md:582-597 declares "Language-neutral core (`code.Block`)" + "Per-language extension types." PLAN.md:53 `CodeNodeExt` row cites "per §4.2.2 code-block decomposition pattern." PLAN.md:57 `Node` composition: "Mirrors §4.2.2's core + per-language extension pattern." Grounded — the SPEC's decomposition pattern is exactly what §2.10's NodeCore + ext-pointer design mirrors.

All 6 spot-checked cross-refs ground out against current SPEC content. No fabrication detected.

**Case 11 — Droplet shape coherence.** Three droplets:
- **7.0** — markdown-only (SPEC §2.10 author); paths `SPEC.md`; mage gate none (per [[no-mage-gate-for-markdown-droplets]]); 6 ACs each yes/no verifiable (rg match, exact-method-count, structural-content, slot-integrity, §11.10-update-target, git-diff-stat-zero); blocked_by `—`.
- **7.1** — port interface + DTOs in `internal/ports/storage.go`; mage gate `mage checkPkg github.com/evanmschultz/hylla/internal/ports`; 9 ACs each yes/no verifiable; blocked_by `7.0` (must read §2.10 before authoring).
- **7.2** — `FakeStorage` + tests in `internal/ports/storage_fake.go` + `storage_test.go`; mage gate same; 7 ACs each yes/no verifiable (including compile-time assertion `var _ ports.StoragePort = (*ports.FakeStorage)(nil)`, ≥9 table-driven test functions, mixed-extension test data, `_`-parameter fake convention); blocked_by `7.1` (shared package; FakeStorage implements 7.1's interface).

Chain is sequential, gates are sized for the work, ACs are verifiable. Coherent.

**Case 12 — Hexagonal compliance.** Per §1.1.5, ports may import core; adapters depend on ports; nothing in `internal/` depends on adapters from inside `internal/ports/`.
- Interface file lands at `internal/ports/storage.go` (PLAN.md:82). NOT in `internal/adapters/storage/dgraph/`.
- DTOs live in `internal/ports/` per droplet 7.1 A3 (PLAN.md:88) and §2.10 scope item 2 (PLAN.md:51).
- §2.10 scope item 3 explicitly excludes DGraph-specific fields from port-level types and cites the §3.2.2 hexagonal anti-pattern as the rationale (PLAN.md:62).
- 7.1 A8 forbids imports of `internal/adapters/*` from `internal/ports` (PLAN.md:93).
- §2.10 scope item 4 plants `internal/adapters/storage/dgraph/` as DROP_11 landing site — adapter package, separate from port package (PLAN.md:64-66).
- "Flat-structure convention enforced" Notes subsection (PLAN.md:179-181) reaffirms `internal/ports/` flat layout per DROP_5c CE-2.

No DGraph-specific type leaks into `internal/ports/`. Hexagonal direction (ports → core; adapters → ports) preserved. Compliant.

## Conclusion

**PASS.** All 12 premises hold. R3 cleanly absorbed every R1 falsification CE (B.1, B.2, D.1, D.2, F, L.1, L.2, M, N — 9 findings across 7 CE classes) and the R1 proof's single low-severity cosmetic finding (1.1). No new drift introduced; no contradictions surfaced between droplet 7.0's `§2.10 content scope` block and droplet 7.1's `DTO types to introduce` block; cross-reference grounding holds for every spot-checked SPEC section. The 4 dev-approved design picks (batch methods, version-on-Node, composition Node, drop StorageConfig from port) are coherently implemented across droplet 7.0's authoritative source, droplet 7.1's interface acceptance criteria, and droplet 7.2's test acceptance criteria. The drop is ready to proceed to Phase 4 (build).

## Findings

None. All R1 findings closed; no new findings surfaced in R2.

## Missing Evidence

None. Every AC maps to a verifiable check; every SPEC cross-ref resolves against current `SPEC.md`; every claim about R3 absorption matched live `PLAN.md` content via `rg` + `Read` verification.

## Unknowns

- **U1.** Whether the builder will encounter friction during 7.1 implementation that surfaces a need to refine the `NodeCore` or `*Ext` field sets (specific predicate enumeration is appropriately deferred to builder + per-format adapter drops per §4.2.1's stub-namespace pattern). Not a planner-scope concern; would surface during build-QA.
- **U2.** Whether DROP_11's eventual DGraph adapter implementation will fit cleanly into the 9-method shape without retrofit (especially `QueryNodes` with the committed `{ArtifactRef, Kind, Limit, Cursor}` field set). The field set is minimal and DGraph-pagination-friendly, so risk is low; future-filters-via-sub-fields clause (PLAN.md:60) provides forward-compat. Acceptable forward-deferral.

## Hylla Feedback

N/A — review touched only markdown (`PLAN.md`, `SPEC.md`). Hylla is Go-only today; non-Go content went through `Read` + `rg` directly per project Hylla Query Hygiene rules.
