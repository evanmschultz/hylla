# DROP_4 SKETCH QA — Falsification — Round 1

**Verdict:** pass-with-mitigations

**Reviewer:** go-qa-falsification-agent (sketch-QA, Phase 0 — pre-Phase-1 sketch review)
**Round:** 1
**Sketch under attack:** `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH.md` (authored 2026-05-12 by orch)
**Sibling pass output:** `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH_QA_PROOF.md` (already written; not consulted to keep this pass adversarial-independent)

---

## Summary

The sketch is structurally sound and the type-shape decision (typed `string` alias + `IsValid` + `String`, no Parse / AllModes / Validate / marshalers in DROP_4) is defensible. **Attacks 1, 2, 6-9, 13, 14, 17 land as counterexamples or warrant explicit mitigation** before the planner consumes SKETCH. None require rejecting the typed-string-enum choice; most ask for additional locks / clarifications in §9 or additional sentinels in §8.

Counterexample severity breakdown:

- **CONFIRMED, high-severity:** C1 (downstream string-coercion churn at boundary call sites — sketch claim "zero extra LOC for type safety" is incomplete), C7 (DROP_3 droplet 3.2.A1b explicit anti-lock on `EnrichmentMode` in `internal/core` not acknowledged by DROP_4 SKETCH).
- **CONFIRMED, medium-severity:** C2 (§8.2 sentinel fragile to docstring evolution), C3 (no `next/`-wide tree-shape sentinel that supersedes DROP_3 §8.2's "exactly 4 .go files"), C5 (no marshaler hook = silent invalid value through TOML/JSON parse; §2.5 documents the failure mode but no automated guard / no test asserts the failure surfaces at boundary), C6 (CLI flag deferral creates a near-term consumer count question).
- **REFUTED:** C4 (constant-name asymmetry), C8-C12 (smaller hypotheses that didn't survive evidence).
- **Unknowns routed:** U1 (clock skew — DROP_3 closed and DROP_4 sketch both dated 2026-05-12; today is 2026-05-11), U2 (whether the rebuild's `resolveEnrichmentMode` will land in `internal/core` or in the loader package, which affects §2.2 deferral mechanics).

---

## 1. Counterexamples

### C1 — `strings.TrimSpace(mode)` boundary downcast forces explicit `string()` conversions at every consumer (HIGH)

**Attack vectors covered:** 1 (type-shape attack), 6 (missing Parse attack).

**Claim under attack.** SKETCH §3 / §9.1 says the typed-string-enum choice has "zero extra LOC" for the type-safety benefit; SKETCH §10 frames missing `Parse` (§2.2 deferral) as "two lines in the loader package."

**Evidence (current-tree consumer pattern that the rebuild inherits the design surface from).** The current tree's `resolveEnrichmentMode` and its downstream switch establish the canonical boundary pattern. From `hylla_node_full` on `github.com/evanmschultz/hylla/internal/cli/resolveEnrichmentMode` (`internal/cli/mcp_ingest.go`):

```go
func resolveEnrichmentMode(value string, _ core.Config) (string, error) {
    mode := strings.TrimSpace(value)
    if mode == "" {
        mode = core.EnrichmentModeFull
    }
    switch mode {
    case core.EnrichmentModeStructuralOnly, core.EnrichmentModeEmbeddingsOnly, core.EnrichmentModeFull:
        return mode, nil
    default:
        return "", fmt.Errorf("invalid enrichment_mode %q", mode)
    }
}
```

And the call site at `internal/cli/mcp_ingest.go:385` (verified via Read line 385):

```go
switch strings.TrimSpace(mode) {
case core.EnrichmentModeEmbeddingsOnly:
    refreshUpdate.LastEmbeddingCommit = commit
case core.EnrichmentModeFull:
    refreshUpdate.LastEnrichmentCommit = commit
default:
    refreshUpdate.LastStructuralCommit = commit
}
```

**Failure case under DROP_4's typed shape.** In the rebuild, the canonical consumer would have `mode core.EnrichmentMode`. Calling `strings.TrimSpace(mode)` is a **compile error**: `strings.TrimSpace` takes `string`, and Go does NOT implicitly convert named string types. Every consumer must either:

  (a) write `strings.TrimSpace(string(mode))` — explicit downcast, returns `string`, which then cannot match against typed `case core.EnrichmentModeFull:` arms without re-casting (`case string(core.EnrichmentModeFull):`); OR
  (b) drop `strings.TrimSpace` at the consumer site and require boundary parsers to normalize before constructing the typed value; OR
  (c) add an `EnrichmentMode.TrimSpace()` method (re-implements `strings.TrimSpace` for the named type).

Option (b) is the right answer architecturally — typed enums imply normalization-at-boundary — but it **requires** a `Parse` or `ParseEnrichmentMode` function to land in DROP_4 (or wherever the first user-input consumer ships), not deferred indefinitely.

**Why sketch §10's "two lines in the loader package" understates the cost.** The rebuild has zero current consumers in `next/`, but the design surface the rebuild promises to recreate has at least three call sites in the current tree that lean on `strings.TrimSpace(stringMode)` directly without going through a typed Parse (`resolveEnrichmentMode`, the switch at `mcp_ingest.go:385`, and likely the TUI's `inspectScreen.buildRuntimeForm` per refs-find result above). Each becomes an explicit `string(mode)` or a re-thought boundary discipline.

**Recommended mitigation (M1).** Add to §9 a new lock making the boundary discipline explicit:

> **§9.X Boundary discipline.** Consumers of `EnrichmentMode` MUST normalize raw input (trim, lowercase) BEFORE constructing the typed value. The pattern is: `raw := strings.TrimSpace(s); mode := EnrichmentMode(raw); if !mode.IsValid() { ... }`. Once typed, the value never goes through `strings.TrimSpace` again. Consumers needing to compare against typed constants in a `switch` statement use the typed value directly: `switch mode { case core.EnrichmentModeFull: ... }`. This makes the deferred `Parse` function a 5-line helper rather than a "decide later" placeholder, and signals to the first loader-drop builder that landing `Parse` is small enough to bundle with the first config-loader drop.

Alternative: land `Parse` in DROP_4 itself (reverses §2.2 deferral). Less invasive; ~10 LOC of helper + ~15 LOC of test. The sketch can decline this and accept M1's boundary discipline lock instead.

### C2 — §8.2 sentinel "`grep -E '"structural_only"|"embeddings_only"|"full_enrichment"' ... returns exactly 3 matches`" is fragile to docstring evolution (MED)

**Attack vector covered:** 11 (`grep -E` regex correctness).

**Claim under attack.** SKETCH §8.2 says the regex `'"structural_only"|"embeddings_only"|"full_enrichment"'` against `enrichment_mode.go` returns **exactly 3 matches** — one per const line.

**Failure case.** The sketch's locked shape in §3 godocs the constants like:

```
// EnrichmentModeStructuralOnly skips all LLM enrichment. Ingest runs only the
// structural parsing layer; no summaries, no embeddings.
EnrichmentModeStructuralOnly EnrichmentMode = "structural_only"
```

The godoc text does NOT currently quote the wire string. But a perfectly defensible builder enhancement — e.g. godoc that says `// EnrichmentModeStructuralOnly maps to the wire value "structural_only"` — adds the literal `"structural_only"` to the file, breaking the "exactly 3" expectation. The sentinel fires false negative on a docstring improvement, not a code regression. Sentinels should be regression-detectors, not docstring-style-detectors.

**Recommended mitigation (M2).** Tighten §8.2 to either:

  (a) anchor the regex to the const-line shape: `grep -E '^\s*EnrichmentMode(StructuralOnly|EmbeddingsOnly|Full)\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"$'` — exactly 3 matches, one per const, no docstring noise; OR
  (b) lower the bar from "exactly 3" to "≥ 3" and rely on §8.3 (which already constrains the const-line shape) to catch missing constants. (a) is preferred — it surfaces a regression precisely.

### C3 — DROP_3 §8.2 drop-end sentinel "`find next/ -type f -name '*.go'` returns exactly 4 .go files" is silently violated by DROP_4 without replacement (MED)

**Attack vectors covered:** 1 (type-shape attack via continuity), 10 (sentinel feasibility).

**Claim under attack.** SKETCH §8.10 says "`find next/internal/core -type f -name '*.go'` returns exactly 4 files" — scoped to `internal/core` only. The sketch does NOT mention the **drop-end** DROP_3 sentinel that constrains the whole `next/` tree.

**Evidence.** From `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md` line 127 (verbatim, verified via Read):

> **§8.2** Tree shape: `find next/ -type f -name '*.go'` returns exactly 4 `.go` files (`magefile.go`, `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `internal/core/artifact_ref_test.go`). `go.mod` is not counted (not a `.go` file).

**Failure case.** DROP_4 adds two `.go` files to the rebuild tree. The `next/`-wide count becomes 6. If a future restart-and-recovery flow re-runs DROP_3's drop-end sentinels (e.g. as part of a regression-gate sweep), the DROP_3 sentinel will fail factually-correctly — but the failure indicates an evolution gap, not a regression. There is no DROP_4-level sentinel that authoritatively supersedes DROP_3's count.

**Recommended mitigation (M3).** Add a sentinel to §8 (e.g. §8.10b or §8.14):

> **§8.14 Drop-end tree-shape evolution.** DROP_4 supersedes DROP_3 §8.2's "exactly 4 .go files in `next/`" count. The new authoritative count is **exactly 6 .go files** (`magefile.go`, `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `internal/core/artifact_ref_test.go`, `internal/core/enrichment_mode.go`, `internal/core/enrichment_mode_test.go`). Each future drop that adds production+test files at this layer increments the count and authors a similar succession sentinel.

This is a small process-discipline lock: drop-end tree-shape sentinels evolve, not preserve verbatim.

### C5 — TOML/JSON silent-acceptance failure mode is documented but not test-asserted (MED)

**Attack vector covered:** 9 (no marshaler hooks attack).

**Claim under attack.** SKETCH §2.5 + §9.5 + §10 say boundary loaders MUST call `IsValid` after parsing; the typed `string` alias will silently accept any string via `encoding/json` / `pelletier/go-toml/v2` because both libraries serialize/deserialize named string types as plain strings by default.

**Evidence (Go std library contract).** `encoding/json.Unmarshal` documentation states that named types with underlying type `string` are unmarshaled as JSON strings without value validation. The same holds for `pelletier/go-toml/v2` — its default behavior for named string types is bytewise round-trip into the underlying value, no `IsValid` check unless the type implements `encoding.TextUnmarshaler`.

**Failure case.** A future builder writes:

```go
type IngestConfig struct {
    EnrichmentMode core.EnrichmentMode `toml:"enrichment_mode"`
}
```

A config file containing `enrichment_mode = "foo"` parses successfully into `IngestConfig{EnrichmentMode: "foo"}`, and the invalid value flows into downstream code. The contract requires the loader to call `cfg.EnrichmentMode.IsValid()` post-parse, but the contract is **cultural-only** — there is no compile-time guarantee, no runtime panic, no automated sentinel that catches a loader forgetting to call `IsValid`.

**Sketch §2.5 acknowledges this**: "When a config loader needs strict parse-time rejection, that drop adds the hooks (likely co-located with the config-loader implementation, not in `internal/core`)." Defensible architectural call.

**What's missing in DROP_4 specifically.** The sketch should require at least ONE table-driven test that asserts the failure surfaces — i.e. a test that confirms a boundary deserialization round trip does NOT validate, so a future builder reading the test file sees the failure mode literally. The §5 test list mentions "invalid values reject" via direct construction (`EnrichmentMode("foo").IsValid() == false`), but does NOT include a JSON round-trip case demonstrating the silent-acceptance failure.

**Recommended mitigation (M5).** Add to §5 a test case:

> **§5.X Silent-acceptance failure mode (load-bearing for future loader drops).** A table-driven case that JSON-unmarshals `{"mode":"foo"}` into a struct field of type `EnrichmentMode` and asserts (a) unmarshal succeeds, (b) the field has value `"foo"`, (c) `field.IsValid() == false`. This makes the contract surface visible in the test file, not just in godoc. The first config-loader drop that lands `MarshalText`/`UnmarshalText` hooks can then re-target this test against the rejecting variant.

Severity: med because the contract IS documented; the gap is enforcement scaffolding, not absent design.

### C6 — Near-term consumer count for the deferred `Parse` and `AllEnrichmentModes` warrants a count-the-consumers note (MED)

**Attack vectors covered:** 6, 7 (Parse + AllEnrichmentModes deferrals).

**Claim under attack.** SKETCH §2.2 + §2.3 + §10 frame the deferrals as YAGNI — "nothing in `next/` consumes user strings yet."

**Evidence (near-term plausible consumer count).** SKETCH itself, the project-root `PLAN.md`, and the rebuild's SPEC §3.1.3-§3.1.5 trace the plausible-near-term `EnrichmentMode` consumer surface. From current-tree refs-find (`github.com/evanmschultz/hylla/internal/core/EnrichmentModeFull` inbound refs): **30 callers** in the current tree (verified via `hylla_refs_find`; tests + production combined, includes `internal/cli/Runner.runInspectEnrichment`, `internal/cli/mcpServer.runIngestCore`, `internal/update/Service.planMetadata`, `internal/cli/lastCommitForMode`, `internal/cli/duplicateCommitRefreshSnapshot`, `internal/cli/tui/inspectScreen.buildRuntimeForm`, etc.). Even a 10% port-over from current tree → rebuild yields 3+ consumers in the first non-DROP_4 drop that ingests user input.

**Failure case.** If the rebuild's first config-loader drop (likely DROP_5 or DROP_6) lands BOTH the TOML adapter AND the MCP-tool-param parser AND the CLI flag parser in the same drop, all three loaders will write the same `mode := EnrichmentMode(strings.TrimSpace(raw)); if !mode.IsValid() { return err }` pattern. That's 3 duplications in one drop, not "the first loader writes it; later loaders cut-paste."

**Recommended mitigation (M6).** §2.2 / §2.3 add a forward-looking note:

> **§2.2 (addendum).** Concrete deferral landing rule: when ANY drop is observed to introduce a third construction of the boundary pattern `EnrichmentMode(strings.TrimSpace(raw))` + `IsValid()`, the next subsequent drop **must** land `Parse(s string) (EnrichmentMode, error)` in `internal/core` and refactor all existing call sites to use it. The "three" threshold is the YAGNI escape hatch trigger — until then, the deferral holds.

Same rule for §2.3 (`AllEnrichmentModes`) at the second enumeration consumer.

This converts a vague "deferred to first need" into a specific count threshold the planner can hold accountable. Severity: med because the deferral itself is defensible; the mitigation just prevents lossy-YAGNI growth.

### C7 — DROP_3 droplet 3.2.A1b explicitly forbids `EnrichmentMode` in `internal/core`; SKETCH does not acknowledge the precedent override (HIGH)

**Attack vectors covered:** 1, 17 (cascade-discipline + continuity attack).

**Claim under attack.** SKETCH §1 / §3 / §4 land `EnrichmentMode` in `next/internal/core/`. No mention of DROP_3's exclusion lock on that exact symbol.

**Evidence (DROP_3 PLAN.md droplet 3.2.A1b).** Verbatim from `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md` line 82 (verified via Read):

> **3.2.A1b** — `internal/core` package surface contains **only** the symbols this drop declares: `ArtifactRef` (struct), `Version` (struct), `OpenVersionEnd` (const), and the methods listed in 3.2.A2 + optional helpers per YAGNI rulings below. No other exported or package-private types, no other exported funcs, no other exported vars. Specifically NOT permitted: `ArtifactKind`, `IngestMode`, **`EnrichmentMode`**, `Logger`, `ArtifactRefStore`, any storage / port / interface declarations. _(R2-mitigation M25 per plan-QA falsification C25 — axis-based scope lock, not name-based.)_

**Failure case (cascade-discipline).** DROP_4 is silently overriding a DROP_3 plan-QA-locked exclusion. The sketch does not acknowledge that prior lock, does not justify why DROP_4 is the right drop to relax it, and does not invoke the planner-up re-QA rule from `AGENT_CASCADE_DESIGN.md` §7. A reader of just SKETCH.md cannot tell that DROP_3 ever excluded the symbol — this is an audit-trail gap.

**Why this matters even though the outcome is correct.** Adding `EnrichmentMode` to `internal/core` IS the right call (SPEC §3.1.5 literally names the symbol + its file `internal/core/ingest_modes.go`). The problem is the audit trail — DROP_3 locked it out, DROP_4 lets it in, and the SKETCH should explicitly cite the predecessor lock and frame its expiry.

**Recommended mitigation (M7).** Add to §1 or §9.X:

> **§9.X Predecessor-lock release.** DROP_3 droplet 3.2.A1b ("internal/core package surface contains only ArtifactRef, Version, OpenVersionEnd... Specifically NOT permitted: ... EnrichmentMode ...") was scoped to DROP_3's bootstrap discipline (axis-based scope lock, not name-based — per DROP_3 R2 plan-QA C25 mitigation). DROP_4 releases the EnrichmentMode portion of that lock because SPEC §3.1.5 names the symbol's home as `internal/core/ingest_modes.go`. The remaining DROP_3 exclusions (`ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage/port/interface declarations) stay locked out and land in their respective later drops.

Severity: high — not because adding `EnrichmentMode` is wrong, but because silent override of a plan-QA-locked predecessor decision violates the cascade's audit-integrity discipline. The mitigation is a one-paragraph lock note in §9; cost trivial.

### C8 — Help-string-vs-Go-identifier asymmetry (`EnrichmentModeFull` ↔ `"full_enrichment"`) is correctly inherited from current tree (REFUTED)

**Attack vector covered:** 4 (constant-name asymmetry attack).

**Investigation.** The asymmetry is real (`Full` ↔ `full_enrichment` is a word-order reversal + truncation), but the rebuild does not have a deserializer or reflection-based parser that depends on `name == value`. The wire-string round-trip uses VALUES, not constant names. Refactoring to `EnrichmentModeFullEnrichment` would gain only readability (debatable: "Full" already reads as "the full mode") at the cost of friction with every human reader who has internalized the current-tree name.

**REFUTED.** The asymmetry is a low-severity readability quirk inherited from current tree; the sketch's §9.3 lock is defensible. No mitigation needed.

### C9 — Zero-value-invalid contract is enforceable enough across the codebase (REFUTED)

**Attack vector covered:** 5 (zero-value-invalid attack).

**Investigation.** The sketch's §9.5 + godoc framing ("zero value is invalid; callers MUST check `IsValid` before promoting") is culturally-enforced, not compile-time-enforced. Same enforcement bar as `time.Time.IsZero()`, `uuid.Nil` checks, and many idiomatic Go enums. The attack constructs a case where `MyStruct{}` produces an invalid `EnrichmentMode` field, which is true — but it is identical to the contract for `*url.URL`, `time.Time`, `json.RawMessage`, etc. that ship with Go's stdlib. Not a Hylla-specific failure surface.

The C5 mitigation (table-driven JSON-unmarshal silent-acceptance case) covers the most realistic surfacing of this in practice. The general "humans must call `IsValid`" rule is acceptable cultural discipline at Hylla's scale.

**REFUTED.** No mitigation required beyond C5's M5.

### C10 — Bundling `EnrichmentMode` + `EmbeddingMode` into one drop is not better than the §2.1 split (REFUTED)

**Attack vector covered:** 13 (bundling attack).

**Investigation.** SPEC §3.1.5 names ONLY `EnrichmentMode` as a load-bearing contract. `EmbeddingMode` does not appear in SPEC §3.1; verified via Read of SPEC.md line 196-210 (`§3.1` concept list — `EmbeddingMode` not enumerated). The current tree's `ingest_modes.go` bundles them because (a) both are "modes," (b) the file was small enough to share. Neither rationale is principled — they are different axes (`EnrichmentMode` = input, `EmbeddingMode` = output telemetry of what was actually computed).

The sketch's §2.1 + §9.6 split is defensible. Bundling them would also drag in the question of whether `EmbeddingMode("")` (the current-tree value for `EmbeddingModeNone`) should be the zero-value-invalid pattern — which conflicts directly with `EnrichmentMode`'s "zero is invalid" lock. Two enums with opposing zero-value semantics in the same file is more confusing than separating them.

**REFUTED.** §2.1 split holds.

### C11 — External `package core_test` vs internal `package core` test position is acceptable for an enum (REFUTED)

**Attack vector covered:** 14 (external `core_test` package).

**Investigation.** `EnrichmentMode` is a public surface intended for cross-package consumers (config / CLI / MCP loaders). External-package testing (`package core_test`) is appropriate for public-surface testing — it forces tests to use only exported symbols, which mirrors real consumers. The DROP_3 precedent (`artifact_ref_test.go` uses `package core_test`) is consistent.

The attack constructs the case where an internal-package test would catch a regression an external one misses — e.g. an unexported `mode4` constant added in a future drop. But because `EnrichmentMode` is a public API, any genuine 4th valid value would be public; an unexported "secret mode" would be a design smell, not a bug to catch in tests. External-package testing aligns with the public-API contract.

**REFUTED.** §9.7's external-test-package lock is correct.

### C12 — DROP_3-DROP_4 same-day close+start dates raise a clock-skew flag, not a workflow bug (UNKNOWNS-ROUTED → see U1)

**Attack vector covered:** 15 (date sequencing).

**Investigation.** DROP_3 closeout dates: 2026-05-12. DROP_4 PLAN.md "Started: 2026-05-12". This is a CLOSED-DAY-FOLLOWED-BY-OPENED-DAY pattern — same day is fine (one short drop closes, the next short drop opens before sleep). Not procedurally a bug. **But** the system reminder says today is 2026-05-11 — the dates in the project artifacts are FUTURE-dated by one day relative to wall-clock time visible to this falsification pass. Cannot tell whether the project uses a different calendar, the orchestrator has a date-bump bug, or the dates are stylized placeholders. Routes to **Unknown U1**.

Not blocking the sketch — even if dates are wrong, the planner doesn't depend on them for ordering. But worth flagging.

### Additional smaller findings (no severity escalation)

- **§7's "1-droplet-drop pattern" + §10's acceptance-bullet-ID scheme.** SKETCH §10 says "1-droplet drop uses `4.1.A1` / `4.1.A2` / `4.1.A3` for multiple acceptance bullets." DROP_3 PLAN.md droplet 3.1 / 3.2 use `3.1.A1`/`3.1.A2`/... / `3.2.A1`/`3.2.A1b`/`3.2.A2`/... — that's the established convention. Sketch §7.1 lists acceptance criteria as bullets without explicit IDs (just `-`). When the planner fills `## Planner` in PLAN.md, it should attach `4.1.A1`-style IDs to each acceptance bullet so sentinels and QA can reference them — established precedent. Worth a forward note in §7.1 to head off planner ambiguity.

- **No mention of `mage check` from `next/` at drop-end.** Sketch §6 reuses DROP_3 targets unchanged; §8.11 mentions `mage checkPkg internal/core` for per-droplet; §8 doesn't list a drop-end `mage check` from `next/` (WORKFLOW.md Phase 6 requires it). DROP_3 PLAN.md droplet 3.2 has `3.2.A8` for the cumulative `mage check`. DROP_4 plan should similarly carry a drop-end `mage check` acceptance for the single droplet. Small process-completeness gap.

## 2. SKETCH-phase procedural smell — non-blocking

**Attack vector covered:** 17 (cascade-discipline attack on SKETCH phase).

WORKFLOW.md does not enumerate a SKETCH phase. Verified via Read: WORKFLOW.md phase list is Plan → Plan-QA → Discuss + Cleanup → Build → Build-QA → Verify → Closeout; no "Sketch" or "Phase 0". The SKETCH.md artifact lives in the dir, the SKETCH_QA_PROOF.md + SKETCH_QA_FALSIFICATION.md round files live in the dir, but the file-lifecycle table in WORKFLOW.md (§ "File Lifecycle") does NOT list any `SKETCH*.md` row. This means SKETCH is procedurally an off-book addition codified ad-hoc by DROP_3 and inherited by DROP_4.

For a 1-droplet drop with ~70 LOC scope, running a SKETCH pass (~200 LOC of markdown) + sketch-QA proof + sketch-QA falsification + planner Phase 1 + plan-QA proof + plan-QA falsification + builder + build-QA proof + build-QA falsification is **9 LLM invocations** for ~70 LOC of Go. The cascade-discipline question CLAUDE.md raises ("If a phase looks redundant for a particular drop, return the question to the dev — do not unilaterally drop it") cuts in both directions: the orchestrator should NOT silently drop SKETCH for a tiny drop, but the orchestrator also should NOT silently ADD a non-WORKFLOW.md-codified phase without raising it.

This is a process-discipline observation, **not a sketch-content counterexample**. The sketch is internally sound. The question is whether the SKETCH phase scales down. Routing to the dev for decision; no mitigation required of the sketch itself.

## 3. Hylla Feedback

One Hylla miss this turn worth recording:

- **Query**: `hylla_node_full(node_id="github.com/evanmschultz/hylla/internal/cli/TestResolveEnrichmentMode_Default", detail_mode="raw")`.
- **Missed because**: response payload (~122 KB / 30 k tokens) exceeded the tool's max-tokens limit; the response was spilled to a tool-results file and the tool refused to return inline content. For a test function with one or two short table-driven blocks, this is enormous — the node payload appears to include exhaustive cross-references (commit_membership, callers, ID lists) rather than the focused test-content cell.
- **Worked via**: pivot to `hylla_search_keyword(query="resolveEnrichmentMode", fields=["content","summary","docstring"], visibility_mode="include_private")` which returned the summary + docstring directly, then `hylla_node_full(node_id=".../resolveEnrichmentMode", detail_mode="normal")` for the production function returned the `content` field inline (well under limits).
- **Suggestion**: `detail_mode="raw"` for test functions appears to balloon the payload via callers/commit_membership lists. Consider a `detail_mode="content_only"` or `fields=["content","docstring"]` projection that returns the focused cell payload without metadata bloat. Today's `detail_mode="normal"` works for production functions but I cannot tell if it works for tests; that's a discoverability gap.

No other misses. The keyword-search + refs-find + node-full pivot pattern worked cleanly for everything else.

## 4. Verdict

**pass-with-mitigations.**

The sketch is structurally sound. The typed-string-enum + `IsValid` + `String` design is defensible. The deferrals in §2.2-§2.7 are individually defensible. The 1-droplet decomposition is the right granularity.

But it should not enter Phase 1 (planner) without absorbing **at least** C1, C3, C5, C7 (HIGH severity findings). C2, C6 are MED-severity and should also land as §9 lock additions. C8-C11 are REFUTED. U1 + U2 route to orchestrator + dev.

Recommended sketch R2 cycle:

1. Add boundary-discipline lock (M1) addressing C1.
2. Add docstring-resilient §8.2 regex (M2) addressing C2.
3. Add `next/`-wide tree-shape evolution sentinel (M3) addressing C3.
4. Add JSON silent-acceptance test case (M5) addressing C5.
5. Add forward-looking "three-call threshold" note for Parse + AllEnrichmentModes (M6) addressing C6.
6. Add DROP_3 §3.2.A1b predecessor-lock release acknowledgment (M7) addressing C7.
7. Surface "is SKETCH the right phase for a 1-droplet drop" to dev (Section 2 above); no sketch-content edit required.

After R2, the planner can consume SKETCH for Phase 1 PLAN.md fill-in.

## 5. Unknowns

- **U1.** DROP_3 closeout date and DROP_4 sketch authoring date are both 2026-05-12; today is 2026-05-11 per system signal. Cannot resolve from sketch evidence alone. Route to orchestrator to decide whether the project is operating on a forward-dated calendar or whether the dates are stylized placeholders. Non-blocking for sketch acceptance.

- **U2.** Whether the rebuild's first `Parse`-equivalent function will land in `next/internal/core/` (alongside the typed enum) or in the first loader package (`internal/config` or similar). Affects whether the §2.2 deferral is "internal-core has the helper" or "each loader writes the pattern locally." Not a sketch-blocker, but the M1 boundary-discipline lock's wording differs slightly between the two. Route to dev sign-off.

---

End of falsification round 1.
