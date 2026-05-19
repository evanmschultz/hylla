# DROP_7 — Plan QA Proof

## Round 1 (Proof)

**Verdict: PASS** — three droplets, sequential blocked_by chain, mirror-of-§2.9 structure for SPEC §2.10 pre-commit. All ACs are testable; all SPEC cross-refs ground out cleanly against current `SPEC.md`. One low-severity quoting inconsistency in A7.0.6's example list-number prefix (DROP_6 entry shown as `6.` rather than the actual `4.` in §11.10's numbered list); content of the comparison is correct and the AC's intent is unimpaired. Recommended absorption: tighten the quoted form in R2 if a re-round is otherwise triggered; otherwise carry to BUILDER_WORKLOG.md as a builder note and do not force a re-round on this alone.

### Premises (what must hold for PASS)

- **P1.** Droplet 7.0 is markdown-only, paths = `SPEC.md`, ACs are yes/no-verifiable, and §2.6–§2.9 slot integrity is protected.
- **P2.** SPEC §2.10's planned content mirrors §2.9's Logger structure (port interface shape + DTO list + Config struct + adapter locations + cross-ref note + fail-loud invariants).
- **P3.** The 7-method set (UpsertArtifact, DeleteArtifact, WriteNode, ReadNode, QueryNodes, WriteEdge, Close) is grounded in SPEC §4.7 + §3.1.1 + §3.1.2 + §4.1 + §3.1.13 + §1.1.17.
- **P4.** Blocked_by chain is strictly sequential: 7.0 (—) → 7.1 (7.0) → 7.2 (7.1).
- **P5.** Flat-structure convention (DROP_5c CE-2) is preserved: `internal/ports/storage.go`, NOT `internal/ports/storage/storage.go`.
- **P6.** `ArtifactRef` is imported from `internal/core`, not redefined in `internal/ports/`.
- **P7.** Mage gates are placed correctly: 7.0 has none (markdown), 7.1 + 7.2 each gate on `mage checkPkg github.com/evanmschultz/hylla/internal/ports`.
- **P8.** `## Planner` section has no R2 rollup narrative banner (per [[plan-docs-living-only]]).
- **P9.** Drop state = `planning`.
- **P10.** DROP_7's PLAN header `Blocked by:` references DROP_6.5 (closed 2026-05-18).

### Evidence

| Premise | Evidence | Source |
|---|---|---|
| P1 | A7.0.7 zero-Go-file check; A7.0.5 names exact slot (after §2.9's `Cross-reference:` line, before `---`); A7.0.1 `rg` returns exactly 1 match for `^### 2\.10 ` | `PLAN.md` lines 26–36 |
| P1 (slot verified empty) | `rg -n "^### 2\.(6\|7\|8\|9\|10) " SPEC.md` returns 4 hits at §2.6 line 182, §2.7 line 188, §2.8 line 200, §2.9 line 212; §2.10 NOT yet present | `SPEC.md:182,188,200,212` (live verification) |
| P1 (insertion point) | SPEC line 232 is §2.9's closing `Cross-reference:`; line 233 blank; line 234 `---`; line 236 `## 3.` — the slot between 232 and 234 is the planner's named insertion point | `SPEC.md:228–236` |
| P2 | §2.9 structure walked: 5-method port shape (Debug/Info/Warn/Error/With) → LoggerConfig → slog adapter + NoOp adapter → deferred handlers note → `Cross-reference: §1.1.19. Note: ... pre-committed in DROP_5b; implementation lands in DROP_6 per Part XII.2` | `SPEC.md:212–232` |
| P2 | Planner's §2.10 scope (PLAN.md:37–67) mirrors: 7-method port shape → 4 DTO types (Node, Edge, ArtifactMeta, NodeQuery) → StorageConfig → DGraph + memory adapter locations → cross-ref note → fail-loud invariants | `PLAN.md:37–67` |
| P3 | §4.7 storage shape ("Edges live in the existing DGraph schema...; Schema versioning per the existing `version_start/end` machinery") grounds `WriteNode`/`ReadNode`/`QueryNodes` + `WriteEdge` | `SPEC.md:685–687` |
| P3 | §3.1.1 ArtifactRef = (artifact_id, branch) grounds `UpsertArtifact`/`DeleteArtifact` first param | `SPEC.md:244` |
| P3 | §3.1.2 `version_start/version_end` time-travel schema grounds `ReadNode` default-to-current + `QueryNodes` snapshot semantics | `SPEC.md:245` |
| P3 | §3.1.13 forward-only ingest grounds `WriteNode` fail-loud-on-rewrite invariant | `SPEC.md:314` |
| P3 | §4.1 edge contract (source_node_id, target_node_id, relation_kind, algo_provenance, confidence, metadata, version_start/end) grounds `WriteEdge` | `SPEC.md:483–495` |
| P3 | §1.1.17 concurrent-by-construction grounds ctx-first parameter on every method | `SPEC.md:42` |
| P3 | §1.1.16 write-op symmetric filtering grounds the "out-of-scope-write returns structured error" invariant the planner documents for `WriteNode` | `SPEC.md:41` |
| P4 | 7.0 Blocked by: —; 7.1 Blocked by: 7.0; 7.2 Blocked by: 7.1 | `PLAN.md:26, 74, 116` |
| P5 | 7.1 Paths: `internal/ports/storage.go`; 7.2 Paths: `internal/ports/storage_fake.go`, `internal/ports/storage_test.go`; explicit reaffirmation at "Flat-structure convention enforced" | `PLAN.md:72, 114, 162–164` |
| P5 (precedent verified) | Existing ports flat layout confirmed: `internal/ports/logger.go`, `logger_fake.go`, `lsp.go`, `lsp_fake.go`, `parser.go`, `parser_fake.go`, `ports_test.go` — all at flat package level | `ls internal/ports/` |
| P6 | A2 of 7.1: "imports `github.com/evanmschultz/hylla/internal/core` for `core.ArtifactRef` — `ArtifactRef` is NOT redefined here" | `PLAN.md:77` |
| P6 (verified live) | `internal/core/artifact_ref.go:24` declares `type ArtifactRef struct` — already committed (DROP_3) | live `rg` |
| P7 | 7.0 line 27: "Mage gate: none (markdown-only droplet; repo-wide `mage check` runs at DROP_7 close per Phase 6)" — consistent with [[no-mage-gate-for-markdown-droplets]] | `PLAN.md:27` |
| P7 | 7.1 A6 + 7.2 A5: `mage checkPkg github.com/evanmschultz/hylla/internal/ports` | `PLAN.md:81, 122` |
| P8 | `## Planner` (line 19) goes directly into `### Droplet 7.0` (line 21) — no rollup banner; `## Notes` (line 148) contains forward-state structural rationale, not "R1 said X, R2 absorbed Y" narrative | `PLAN.md:19–21, 148–172` |
| P9 | `**State:** planning` | `PLAN.md:3` |
| P10 | `**Blocked by:** DROP_6.5 (closed 2026-05-18) — structural collapse...` matches `PLAN.md` root-index row "DROP_6.5 | ... | done | ... | 2026-05-18" | `PLAN.md:4`, root `PLAN.md:44` |
| FakeStorage pattern grounding | 7.2 A7 cites `parser_fake.go:29` and `lsp_fake.go:47-70` for `_`-parameter convention — verified live (e.g. `parser_fake.go:29` reads `func (f *FakeParser) ParseFiles(_ context.Context, _ []string) ([]ParsedFile, error)`) | live `Read` verification |
| `ports_test.go` line count | Planner cites "237 lines"; `wc -l` returns 236 — trivially off-by-one, not material | `wc -l internal/ports/ports_test.go` |

### Trace or cases

**Case 1 — Mage gate placement coherence.** Droplet 7.0 touches only `SPEC.md`; per [[no-mage-gate-for-markdown-droplets]] no per-droplet mage gate fires. Repo-wide `mage check` runs at DROP_7 close (Phase 6). Droplets 7.1 + 7.2 both touch `github.com/evanmschultz/hylla/internal/ports`; each gates on `mage checkPkg <pkg>`. Gate placement is correct.

**Case 2 — §2.9 mirror structural completeness.** §2.9 walks: port interface (5 methods) → Config struct (LoggerConfig) → default slog adapter location → NoOp adapter location → deferred-handlers note → cross-reference line ("pre-committed in DROP_5b; implementation lands in DROP_6"). Planner's §2.10 scope walks: port interface (7 methods) → 4 DTO types → StorageConfig → DGraph default adapter location → in-memory adapter location → cross-reference line ("pre-committed in DROP_7; implementation lands in DROP_11"). Structural parity holds; planner additionally enumerates fail-loud invariants — a strict superset of §2.9's content shape, justified because StoragePort writes are higher-risk than Logger writes (§3.1.13 forward-only + §1.1.16 out-of-scope-write).

**Case 3 — Method set vs §4.7 storage shape.** §4.7 is terse: "Edges live in the existing DGraph schema (per `resources/schema/dgraph_v25.dql`) extended with the §4.1 fields. Schema versioning per the existing `version_start/end` machinery handles edge evolution." The planner derives the 7-method set from this + §4.1 edge fields + §3.1.1 ArtifactRef + §3.1.2 version_start/end + §3.1.13 forward-only + §1.1.16/§1.1.17 + the existing-tree 38-method surface (explicitly NOT copied). The 7-method floor for `StoragePort` is justified — covers artifact lifecycle (upsert/delete), node CRUD (write/read/query), edge write, and adapter cleanup. The planner leaves the count slot at "≥5" with the proposed-7 as advisory + a builder-discretion clause to refine during §2.10 authoring with documented rationale; this preserves authority cleanly.

**Case 4 — `ArtifactRef` import direction.** §1.1.5 hexagonal invariant says "Concrete adapters in `internal/adapters/*`. Service layer in `internal/service/*`. ... Falsifiable: a rebuild service-layer file that imports an adapter package directly." Ports importing from `internal/core` for primitive shared types (like `ArtifactRef`) does NOT violate hex — `core` is the language-neutral type bedrock, not an adapter. Planner's direction is correct: ports may import core; adapters may not import ports (wait — that's actually the inverse of hex; adapters DO implement ports). Re-reading: §1.1.5 says "Every external dependency goes through an `internal/ports/*` interface. Concrete adapters in `internal/adapters/*`." Adapters depend on ports (they implement port interfaces); ports do NOT depend on adapters. Planner's A8 of 7.1 correctly forbids "No import of any adapter package from `internal/ports`" — consistent with hex direction.

**Case 5 — Drop sequence coherence.** PLAN.md root index shows: DROP_2 → DROP_3 → DROP_4 → DROP_5 (done) → DROP_6 (done) → DROP_6.5 (done 2026-05-18). DROP_7 is the next drop. DROP_7's `Blocked by:` correctly cites DROP_6.5. SPEC §11.10 list shows DROP_7 = "`StoragePort` interface (no implementation; sets contract for DGraph adapter)" — A7.0.6 correctly schedules an update to this entry to add `; §2.10` after the existing parenthetical. The Logger precedent at §11.10 item 4 carries "(slog-backed; §2.9 + §1.1.19)" — the same form A7.0.6 wants applied to DROP_7.

**Case 6 — No R2 rollup narrative.** `## Planner` heading (line 19) is followed immediately by `### Droplet 7.0` (line 21). No "absorbed from R1: ..." banner. `## Notes` (line 148) section contains forward-state subsections explaining the structural rationale for why droplet 7.0 exists, where `ArtifactRef` lives, why DROP_7 ≠ DROP_11, what the flat-structure convention requires, and what the verification target is. None of these are "what R1 found vs what R2 absorbed" rollups; all are forward-driving the builder. Compliant.

**Case 7 — A7.0.6 example list-number quoting.** Planner quotes the §11.10 DROP_6 line as `"6. **DROP_6**: \`Logger\` port (slog-backed; §2.9 + §1.1.19)."`. The actual SPEC §11.10 numbered-list entry for DROP_6 is `4. **DROP_6**: \`Logger\` port (slog-backed; §2.9 + §1.1.19). ...` — leading list-number is `4`, not `6` (because §11.10 starts at "1. DROP_3"; DROP_6 is the 4th entry). Substantive content of the comparison is correct; only the list-number prefix is wrong (and the prefix is only a list-marker, not part of the cross-ref content). The AC's intent — "DROP_7 entry in §11.10 references §2.10 analogously to how DROP_6 references §2.9" — is unimpaired. Low-severity quoting inconsistency.

### Conclusion

**PASS.** All 10 premises hold against current SPEC.md and committed-tree evidence. The planner's decomposition into three sequential droplets correctly absorbs dev's Option A pick, mirrors the §2.9 Logger pre-commit precedent, grounds the 7-method set in real SPEC invariants, preserves flat-structure convention + hex direction, places mage gates correctly per [[no-mage-gate-for-markdown-droplets]], and contains no rollup-narrative violation.

### Unknowns

- **U1.** Whether the builder will refine the method count downward (e.g. fold `DeleteArtifact` into `UpsertArtifact` semantics) or upward (e.g. split `WriteNode` into `CreateNode` + `UpdateNode`) during §2.10 authoring. The planner has explicitly granted the builder this authority with a documentation-in-BUILDER_WORKLOG.md clause. Falsification axis may probe this further.
- **U2.** Whether `StorageConfig` should include LSP-coupled fields (since DGraph schema embeds via `schemaassets.Default()` per §2.8 and the rebuild's DGraph schema lives at `resources/schema/dgraph_v25.dql`). The planner defers field enumeration to the builder + DROP_11. Acceptable forward-deferral.

### Findings

- **1.1 [Axis: spec-conformance] [severity: low]** A7.0.6 quotes the §11.10 DROP_6 list-prefix as `6.` but the actual SPEC §11.10 list-marker is `4.` (DROP_6 is the 4th entry in the rebuild drop-sequence list). → `PLAN.md:34` vs `SPEC.md:1717` → tighten R2 quote to drop the leading list-number ("the DROP_6 entry reads `**DROP_6**: \`Logger\` port (slog-backed; §2.9 + §1.1.19).`") or replace with the correctly-numbered `4.` prefix. **Recommendation:** do NOT force an R2 on this alone; absorb into BUILDER_WORKLOG.md as a builder reminder during 7.0 authoring (the builder writes the actual `5. **DROP_7**: ...; §2.10` line into SPEC §11.10, so the cosmetic example in A7.0.6 is informational only).

### Missing Evidence

None. Every AC is mapped to a verifiable check; every SPEC cross-ref resolves; every "verified" claim in the planner's prose matched live evidence (artifact_ref.go exists, fake pattern exact at parser_fake.go:29 and lsp_fake.go:47-70, ports_test.go line count off by 1 but cosmetic).

## Hylla Feedback

N/A — review touched only markdown (`PLAN.md`, `SPEC.md`). Hylla is Go-only today; non-Go content went through `Read` / `rg` / `Bash` directly per project Hylla Query Hygiene rules.
