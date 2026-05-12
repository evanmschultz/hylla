# DROP_4 SKETCH QA — Proof — Round 2

**Verdict:** pass
**Reviewer:** go-qa-proof-agent (subagent), 2026-05-12
**Sketch under review:** `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH.md` (R2 — 2026-05-12)
**Round:** 2 — first re-review after R2 absorbed sketch-QA R1 mitigations. Prior round file: `SKETCH_QA_PROOF.md` (R1 verdict `pass-with-notes`, N1-N3 deferred); falsification sibling R1: `SKETCH_QA_FALSIFICATION.md` (verdict `pass-with-mitigations`, 7 confirmed, 5 dev-accepted: C1 → §9.10, C7 → §9.11, C2 → §8.2 rewrite, C3 → §8.14, C5 → §5 JSON test bullet).

## Scope

R2 proof verifies that **each of the 5 dev-accepted mitigations is evidence-grounded, internally coherent, and does not regress any R1-locked decision (§9.1–§9.9)**. Rejected mitigations (M6, N1–N3) are checked for explicit accounting in the R2 source line. Cross-reference citations (`C1` / `C7` / `C2` / `C3` / `C5`) are verified pointing to the correct counterexamples.

## Evidence sources consulted this round

- R2 SKETCH — `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH.md` (read in full).
- R1 sketch-QA durable artifacts — `SKETCH_QA_PROOF.md` (N1-N3 inventory + F-IDs), `SKETCH_QA_FALSIFICATION.md` (M1a / M2 / M3 / M5 / M6 / M7 wording + C1-C12 mappings).
- SPEC §3.1.5 — `polyglot-foundation/SPEC.md:202` (verbatim re-read this round).
- Current-tree reference — `main/internal/core/ingest_modes.go` (lines 5-12 quoted below).
- DROP_3 droplet 3.2.A1b — `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md:82` (verbatim re-read this round).
- DROP_3 SKETCH R2 reconciliation — `workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH.md:5,23` (R2 deferral of `EnrichmentMode`).
- DROP_4 PLAN.md row — `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/PLAN.md` (scope statement consistent with SKETCH §1).
- DROP_3 drop-end tree state — directly listed `next/`, `next/cmd/hylla/`, `next/internal/core/` via shell: `magefile.go`, `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `internal/core/artifact_ref_test.go` — exactly 4 `.go` files at start of DROP_4.
- Go stdlib `encoding/json.Unmarshal` semantics — verified via `go doc encoding/json Unmarshal` this round.
- WORKFLOW.md file-lifecycle table — `workflow/drops/WORKFLOW.md:33-51` (durable, round-suffix discipline for plan-QA / sketch-QA round-2 files).

## Findings

### F1 — §9.10 boundary-discipline lock (R2 absorption of M1a per C1) — **supported**

- **R2 lock under review (SKETCH §9.10):**

  > §9.10 Boundary discipline — raw-string promotion happens at parse, not downstream — NEW R2 (per falsification C1 / M1a): callers that receive a raw string from an untyped boundary (TOML config field, CLI flag value, JSON body, MCP tool param) MUST `strings.TrimSpace` + cast + `IsValid()` AT the parse site, then promote the validated `EnrichmentMode` value to downstream code. Downstream consumers receive typed `EnrichmentMode` and MUST NOT re-cast to `string` for re-trim or re-validation — the typed value is trusted once it crosses the parse boundary.

- **Cross-citation correctness:** R1 falsification C1 (HIGH severity) attacked sketch's "zero extra LOC" claim by showing current-tree's `resolveEnrichmentMode` + downstream `strings.TrimSpace` switch pattern at `mcp_ingest.go:385` becomes a compile error under the typed alias. M1a was the dev-accepted answer (R1 falsification §1.C1, R1 closes recommending boundary-discipline lock). The §9.10 cite (`C1 / M1a`) is correct.

- **Coverage of the failure surface:** C1 enumerated three callers (a) explicit `strings.TrimSpace(string(mode))`, (b) drop trim at consumer + push to parse boundary, (c) add `EnrichmentMode.TrimSpace()` method. §9.10 selects path (b) explicitly — "MUST normalize at parse" — closing the architectural ambiguity. The lock names the four loader axes (TOML / CLI / JSON / MCP param), covering the realistic boundary surface enumerated in C1's evidence.

- **Coherence with §5 JSON test (F5):** §5 adds a test bullet that JSON-unmarshals an invalid value into `EnrichmentMode`-typed field and asserts (a) unmarshal succeeds, (b) `IsValid() == false`. This is the executable assertion of the §9.10 contract. Test exercises the SAME failure surface the contract addresses — coherent.

- **No uncovered boundary loader.** The four named axes (TOML / CLI / JSON / MCP param) are an exhaustive list of plausible-near-term untyped-string-input sources per current-tree behavior and SPEC §3.1.5 (the SPEC wire contract is string-valued for all four). Any future axis (env variable, query string, etc.) inherits the same discipline by reading the rule.

- **SPEC §3.1.5 wire-format claim re-verified:** SPEC.md line 202 reads verbatim:

  > **§3.1.5 The `EnrichmentMode` axis** (`structural_only` / `embeddings_only` / `full_enrichment`) per `internal/core/ingest_modes.go`.

  The three values are SPEC-locked as string values. §9.10's "raw `string` from untyped boundary" framing is consistent with the SPEC contract.

- **Verdict:** supported. M1a evidence-grounded; §9.10 absorbs the full failure surface C1 attacked without leaving boundary loaders uncovered.

### F2 — §9.11 DROP_3 §3.2.A1b lock-release (R2 absorption of M7 per C7) — **supported**

- **R2 lock under review (SKETCH §9.11):**

  > §9.11 DROP_3 droplet 3.2.A1b lock release — `EnrichmentMode` lands in `internal/core` as scheduled — NEW R2 (per falsification C7 / M7): DROP_3 droplet 3.2.A1b (PLAN.md line 82) forbade `EnrichmentMode` (and `ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, any storage / port / interface declarations) from `internal/core` for the scope of DROP_3, noting the lock was an "axis-based scope lock, not name-based" mitigation per its R2 plan-QA falsification. DROP_3's intent was to keep its workflow shakedown narrow; the lock was scoped to DROP_3's drop-end state only. DROP_4 is the legitimate "later drop that re-introduces `EnrichmentMode` per SPEC §3.1.5" — exactly the path DROP_3's axis-based scope lock anticipated. No SPEC change, no contract violation. The other DROP_3 §3.2.A1b forbiddances (`ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage / port / interface declarations) remain forbidden in DROP_4; each lands in its own later drop on its own SPEC-anchored axis.

- **Verbatim DROP_3 source verified this round** — `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md` line 82:

  > **3.2.A1b** — `internal/core` package surface contains **only** the symbols this drop declares: `ArtifactRef` (struct), `Version` (struct), `OpenVersionEnd` (const), and the methods listed in 3.2.A2 + optional helpers per YAGNI rulings below. No other exported or package-private types, no other exported funcs, no other exported vars. Specifically NOT permitted: `ArtifactKind`, `IngestMode`, **`EnrichmentMode`**, `Logger`, `ArtifactRefStore`, any storage / port / interface declarations. _(R2-mitigation M25 per plan-QA falsification C25 — axis-based scope lock, not name-based.)_

  Byte-for-byte: §9.11's quote ("axis-based scope lock, not name-based") matches the DROP_3 parenthetical exactly. The list of remaining forbiddances (`ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage/port/interface declarations) matches DROP_3's source verbatim.

- **"Axis-based scope lock, not name-based" claim verified:** DROP_3 PLAN.md line 82 literally tags 3.2.A1b's R2 mitigation as `M25 per plan-QA falsification C25 — axis-based scope lock, not name-based`. §9.11's characterization is faithful — the lock's stated intent was scope-bound, not symbol-permanent.

- **DROP_3 SKETCH cross-evidence:** `workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH.md:23` reads:

  > **R2 deferral.** `EnrichmentMode` (SPEC §3.1.5) was in draft 1 §5.2 / droplet 3.3. R2 defers it — it is unreachable in DROP_3's scope (no ingest pipeline, no enrichment, no storage). It lands in whichever later drop first needs it. See §9.2 / §9.6 lock notes.

  This is DROP_3's own SKETCH explicitly anticipating the deferral landing in a successor drop. §9.11's "exactly the path DROP_3's axis-based scope lock anticipated" framing is supported by DROP_3's own R2 source line.

- **Other forbiddances correctly NOT released:** §9.11 explicitly preserves the locks on `ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, and storage/port/interface declarations. None of those appear in SKETCH §3 (the locked-shape Go source), §4 (tree shape adds only `enrichment_mode.go` + `_test.go`), or §7.1 (droplet acceptance — no other types named). The §3.2.A1b lock is correctly released ONLY for `EnrichmentMode`. No silent over-release.

- **DROP_4 PLAN.md scope alignment:** PLAN.md scope reads "Deferred from DROP_3 per its §2.11 / §9.6 YAGNI lock (no ingest pipeline existed yet, so the enum was unreachable). DROP_4 brings it in as a typed string enum in `next/internal/core/` alongside the DROP_3-landed `ArtifactRef` + `Version` types." Coherent with §9.11's lock-release framing.

- **Verdict:** supported. §9.11 accurately characterizes DROP_3 PLAN.md line 82 (verbatim cross-check passed); releases only `EnrichmentMode` without disturbing the other forbiddances; aligns with DROP_3's own R2 anticipation.

### F3 — §8.2 const-line-anchored regex (R2 absorption of M2 per C2) — **supported**

- **R2 sentinel under review (SKETCH §8.2):**

  > §8.2 String values match SPEC verbatim — const-line-anchored. `grep -E '^\s*EnrichmentMode\w+\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"\s*$' next/internal/core/enrichment_mode.go` returns exactly 3 matches anchored on the const-line shape. The const-line anchor prevents docstring evolution (godoc mentioning the strings in prose) from inflating the count above 3. (R2 per falsification C2 / M2 — round-1 regex `'"structural_only"|"embeddings_only"|"full_enrichment"'` matched anywhere in the file and was fragile to docstring authoring.)

- **Cross-citation correctness:** R1 falsification C2 (MED) attacked the round-1 regex `'"structural_only"|"embeddings_only"|"full_enrichment"'` as fragile to docstring evolution; M2 proposed the anchored regex shown above (R1 falsification C2 "Recommended mitigation (M2)" reads literally `(a) anchor the regex to the const-line shape: 'grep -E '^\s*EnrichmentMode(StructuralOnly|EmbeddingsOnly|Full)\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"$'`). The §8.2 R2 regex is **functionally equivalent but more permissive** in two places:
  - Uses `\w+` instead of `(StructuralOnly|EmbeddingsOnly|Full)` for the identifier suffix — allows any `EnrichmentMode`-prefixed identifier with a typed `EnrichmentMode` annotation. §8.3 separately constrains identifier names to the exact three; §8.2 + §8.3 together exactly bind the 3 lines without double-counting. This is a sensible factorization — §8.2 verifies value-binding shape, §8.3 verifies identifier-name set; their intersection is the const block.
  - Adds `\s*$` end-of-line anchor (instead of `$` directly after `"`) — allows trailing whitespace, which `gofmt` would strip anyway but is a defensible defensive permissiveness.

  The cite (`C2 / M2`) is correct and the absorbed regex preserves M2's intent (anchored, deterministic 3 matches).

- **Character-by-character walk against the §3 const block** (verifying all three const lines match, no docstring lines accidentally match):

  §3 const lines (gofmt-indented inside `const ( ... )`, 4-space leading indent per the SKETCH §3 sample):

  ```
      EnrichmentModeStructuralOnly EnrichmentMode = "structural_only"
      EnrichmentModeEmbeddingsOnly EnrichmentMode = "embeddings_only"
      EnrichmentModeFull EnrichmentMode = "full_enrichment"
  ```

  Walk for line 1 (`    EnrichmentModeStructuralOnly EnrichmentMode = "structural_only"`):
  - `^\s*` matches the 4 leading spaces. ✓
  - `EnrichmentMode\w+` matches `EnrichmentModeStructuralOnly` (`\w+` = one-or-more word chars; `StructuralOnly` is 14 word chars). ✓
  - `\s+` matches the single space between identifier and type. ✓
  - `EnrichmentMode` matches the type annotation literally. ✓
  - `\s*=\s*` matches ` = `. ✓
  - `"(structural_only|embeddings_only|full_enrichment)"` matches `"structural_only"`. ✓
  - `\s*$` matches end-of-line. ✓
  - **Match.**

  Same walk applies to lines 2 and 3 mutatis mutandis (`EmbeddingsOnly` / `embeddings_only`; `Full` / `full_enrichment`). All three const lines match.

  Walk for a hypothetical hostile godoc line (`// EnrichmentModeStructuralOnly EnrichmentMode = "structural_only" — wire string per SPEC §3.1.5`):
  - `^\s*` matches leading spaces (could be 0 or more). ✓
  - `EnrichmentMode\w+` requires `EnrichmentMode` immediately after `\s*`. The next chars after `\s*` on a godoc line are `//`. `/` is NOT in `\w`, and `/` is not in `\s` either, so `\s*` stops before `//`. Then `EnrichmentMode\w+` must match starting at `/`, which fails. **No match.** ✓

  Walk for the type declaration line (`type EnrichmentMode string`):
  - `^\s*` matches no leading space. ✓
  - `EnrichmentMode\w+` requires `EnrichmentMode` followed by 1+ word chars. The line has `type ` first, so `EnrichmentMode\w+` cannot match starting at position 0 (`t` is not `E`). **No match.** ✓

  Walk for the `IsValid` switch line (`case EnrichmentModeStructuralOnly, EnrichmentModeEmbeddingsOnly, EnrichmentModeFull:`):
  - `^\s*` matches leading whitespace. ✓
  - `EnrichmentMode\w+` requires `EnrichmentMode` immediately after — the line starts with `case `, so `EnrichmentMode\w+` cannot match. **No match.** ✓

  The regex matches exactly the 3 const lines under the §3 locked shape and rejects every other plausible line in the file (godoc, type decl, switch case, comment). Deterministic 3 matches.

- **Verdict:** supported. M2 evidence-grounded; regex correctly admits the 3 const lines and rejects godoc / type-decl / switch lines.

### F4 — §8.14 tree-shape successor sentinel (R2 absorption of M3 per C3) — **supported**

- **R2 sentinel under review (SKETCH §8.14):**

  > §8.14 Tree-shape successor sentinel (post-DROP_4). `find next/ -type f -name '*.go'` returns exactly 6 files at end of DROP_4: the 4 from DROP_3 (`magefile.go`, `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `internal/core/artifact_ref_test.go`) plus the 2 added by DROP_4 (`internal/core/enrichment_mode.go`, `internal/core/enrichment_mode_test.go`). Note: DROP_3 SKETCH §8.2 sentinel ("exactly 4 .go files at end of DROP_3") referenced DROP_3's drop-end state and is now obsolete — successor drops bump the count. Future-drop sentinel-authoring discipline: any drop that lands new `.go` files updates the next drop's tree-shape sentinel count.

- **Cross-citation correctness:** R1 falsification C3 (MED) attacked the absence of a `next/`-wide tree-shape sentinel that supersedes DROP_3's drop-end count. M3 proposed `§8.10b or §8.14` with the wording above. The R2 absorption chose `§8.14`, content matches M3 verbatim (counts, file list, discipline note).

- **DROP_3 starting state verified this round:** Direct listing of `next/`, `next/cmd/hylla/`, `next/internal/core/` returned exactly these `.go` files:

  | Path | File |
  |---|---|
  | `next/` | `magefile.go` |
  | `next/cmd/hylla/` | `main.go` |
  | `next/internal/core/` | `artifact_ref.go` |
  | `next/internal/core/` | `artifact_ref_test.go` |

  Total: **4 `.go` files** — matches DROP_3's drop-end count exactly (DROP_3 SKETCH §8.2 / DROP_3 PLAN.md line 127 verified in R1 falsification C3 evidence: `find next/ -type f -name '*.go'` returns exactly 4 `.go` files).

- **DROP_4 addition count:** SKETCH §4 tree-shape diagram + §7.1 paths name exactly 2 new files: `next/internal/core/enrichment_mode.go` + `next/internal/core/enrichment_mode_test.go`. 4 (DROP_3) + 2 (DROP_4) = 6. Arithmetic correct.

- **File-enumeration accuracy in §8.14:** The 4-file list (`magefile.go`, `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `internal/core/artifact_ref_test.go`) matches the direct-listing verification byte-for-byte. The 2-file additions (`internal/core/enrichment_mode.go`, `internal/core/enrichment_mode_test.go`) match §4 + §7.1.

- **§8.10 (per-directory) vs §8.14 (whole-tree) consistency:** §8.10 says `find next/internal/core -type f -name '*.go'` returns exactly 4 — `artifact_ref.go` + `artifact_ref_test.go` (DROP_3) + `enrichment_mode.go` + `enrichment_mode_test.go` (DROP_4). §8.14 adds the `magefile.go` + `cmd/hylla/main.go` (DROP_3-landed files outside `internal/core`) to reach 6 whole-tree. Internally consistent.

- **Future-drop discipline framing:** §8.14's closing sentence ("any drop that lands new `.go` files updates the next drop's tree-shape sentinel count") is the M3-recommended process lock for "drop-end tree-shape sentinels evolve, not preserve verbatim." Closes the audit-discipline gap C3 raised.

- **Verdict:** supported. M3 evidence-grounded; counts verified against live `next/` tree state; succession discipline correctly framed.

### F5 — §5 JSON silent-acceptance test bullet (R2 absorption of M5 per C5) — **supported**

- **R2 test bullet under review (SKETCH §5, last bullet):**

  > JSON silent-acceptance reject (boundary safety). `json.Unmarshal([]byte(`{"mode":"foo"}`), &dst)` against a struct with `Mode EnrichmentMode` field succeeds at parse (no error returned), AND `dst.Mode.IsValid() == false` on the populated struct. Proves the typed alias passes `encoding/json` unmarshal silently AND the `IsValid` boundary check catches the invalid value — the explicit assertion of the §9.10 boundary-discipline contract. (R2 per falsification C5 / M5.)

- **Cross-citation correctness:** R1 falsification C5 (MED) attacked the absence of a test exercising the silent-acceptance failure surface. M5 proposed a JSON round-trip test asserting (a) unmarshal succeeds, (b) field value populated, (c) `IsValid() == false`. The §5 R2 bullet folds in (a) + (c) directly and implies (b) via "populated struct" — slightly more compact than M5's explicit three-assertion enumeration but equivalent in coverage. Cite (`C5 / M5`) is correct.

- **Go stdlib `encoding/json` behavior verification:** `go doc encoding/json Unmarshal` (run this round) returned the canonical contract:

  > To unmarshal JSON into a value implementing Unmarshaler, Unmarshal calls that value's Unmarshaler.UnmarshalJSON method, including when the input is a JSON null. Otherwise, if the value implements encoding.TextUnmarshaler and the input is a JSON quoted string, Unmarshal calls encoding.TextUnmarshaler.UnmarshalText with the unquoted form of the string.

  `EnrichmentMode` (a `type EnrichmentMode string` per SKETCH §3) does NOT implement `Unmarshaler` (no `UnmarshalJSON` method declared in §3 locked shape) and does NOT implement `TextUnmarshaler` (no `UnmarshalText` method declared in §3 locked shape; §2.5 explicitly defers the marshaler hooks). Therefore `json.Unmarshal` will use the default `string`-kind handling: the JSON string `"foo"` is copied into the underlying `string` value of the typed alias without value validation. `dst.Mode` becomes `EnrichmentMode("foo")`. The unmarshal returns `nil` error (no syntax error, no type-mismatch). Subsequent call `dst.Mode.IsValid()` evaluates the `switch` in §3's locked shape against the three valid constants; `"foo"` matches none; returns `false`.

  Both assertions in the §5 R2 bullet hold under documented `encoding/json` semantics.

- **Coherence with §9.10:** The §5 R2 bullet explicitly self-describes as "the explicit assertion of the §9.10 boundary-discipline contract." The test reaches the same failure surface §9.10 describes (untyped string flowing through a boundary loader without `IsValid` check), making §9.10's narrative contract executable. Coherent pair.

- **Doesn't crowd the §5 100%-coverage target:** §5 already enumerates valid-set / invalid / zero-value / String-round-trip / String-cast-round-trip cases. The JSON case adds one more table-driven entry exercising the same `IsValid()` method on a struct-field-typed value. Coverage target stays achievable (100% on the small exported surface).

- **Verdict:** supported. M5 evidence-grounded; `encoding/json` silent-acceptance behavior verified against Go stdlib `go doc` output; test bullet is a coherent executable assertion of the §9.10 contract.

### F6 — R2 absorption completeness — **supported**

- **All 5 dev-accepted mitigations folded:** F1-F5 above each verified one. Mapping confirmed:
  - C1 / M1a → §9.10 (F1).
  - C7 / M7 → §9.11 (F2).
  - C2 / M2 → §8.2 rewrite (F3).
  - C3 / M3 → §8.14 added (F4).
  - C5 / M5 → §5 JSON test bullet (F5).

- **Rejected items explicitly accounted for in R2 source line (SKETCH:4):**

  > Rejected: M6 quantitative "three-call threshold" rule (M1a boundary lock absorbs the failure mode without fiat threshold). Proof N1-N3 deferred (planner-absorbable / cosmetic / subsumed by M1a). Unknowns U1 (date skew) resolved forward to 2026-05-12 for lineage consistency; U2 (where `Parse` lives) deferred to the loader drop that lands it.

  - M6 (the three-call threshold for forcing `Parse` to land) — REJECTED with rationale (M1a's boundary lock makes the failure mode addressable without a fiat numeric threshold). Defensible: §9.10's discipline-based mitigation does cover the failure surface C6 raised (loaders writing the same `EnrichmentMode(TrimSpace(raw))` + `IsValid()` pattern) by codifying the pattern itself as the contract; M6's count-based escalation rule would add policy weight without behavioral benefit while the loader drop is far enough out to make the count speculative.
  - N1 (sentinel-error variable not explicitly named in §2.4 deferral) — DEFERRED as planner-absorbable. Defensible: N1 was R1 proof's own observation, marked non-blocking; the planner can fold it into droplet 4.1's acceptance prose.
  - N2 (`String()` Stringer claim could be tightened) — DEFERRED as cosmetic. Defensible: N2 explicitly noted "either way the locked behavior is unchanged."
  - N3 (`IsValid` zero-value contract documentation depth) — DEFERRED as subsumed by M1a. Defensible: §9.10's parse-site `IsValid` discipline IS the enforcement scaffolding N3 asked about; the boundary lock answers N3's "future caller will end up duplicating logic" concern by making the duplication itself the contract.
  - U1 (date skew between system date and project dates) — RESOLVED forward to 2026-05-12. Today's wall-clock is 2026-05-12, consistent with the resolution. No skew remaining.
  - U2 (where `Parse` lives) — DEFERRED to the loader drop. Defensible: per §2.2 deferral + §9.10 boundary discipline, the question of central `Parse` location is downstream of an actual loader needing it. No DROP_4-scope decision required.

- **Verdict:** supported. R2 source line accounts for every dev-accepted absorption, every rejected mitigation, every deferred note, and both unknowns. No orphaned R1 findings.

### F7 — Cross-reference integrity — **supported**

Each new R2 lock cites its source counterexample. Verified:

| R2 lock | Cited C-ID | Verified against R1 falsification text |
|---|---|---|
| §9.10 | `C1 / M1a` | C1 = boundary downcast HIGH; M1a = boundary-discipline lock recommendation. Match. |
| §9.11 | `C7 / M7` | C7 = DROP_3 §3.2.A1b lock not acknowledged HIGH; M7 = predecessor-lock-release acknowledgment recommendation. Match. |
| §8.2 (rewrite) | `C2 / M2` | C2 = §8.2 sentinel fragile to docstring evolution MED; M2 = anchored regex recommendation. Match. |
| §8.14 (new) | `C3 / M3` | C3 = no `next/`-wide tree-shape sentinel MED; M3 = drop-end tree-shape evolution sentinel recommendation. Match. |
| §5 (new bullet) | `C5 / M5` | C5 = TOML/JSON silent-acceptance documented but not test-asserted MED; M5 = JSON-unmarshal silent-acceptance test recommendation. Match. |

Every R2 citation points to the correct C-ID and the correct M-ID in the R1 falsification artifact.

- **Verdict:** supported. No mis-citation.

### F8 — No regression on R1 verdicts (§9.1 through §9.9) — **supported**

Re-read each R1-locked decision against the R2 SKETCH state. No silent weakening introduced by R2 absorption.

- **§9.1 Typed string enum** — R2 unchanged. §3 locked shape preserved verbatim from R1.
- **§9.2 String values match SPEC + current-tree behavioral contract** — R2 unchanged. Strings verified against `main/internal/core/ingest_modes.go:7,9,11` this round:

  ```go
  const (
      // EnrichmentModeStructuralOnly skips all LLM enrichment.
      EnrichmentModeStructuralOnly = "structural_only"
      // EnrichmentModeEmbeddingsOnly runs embeddings without summaries.
      EnrichmentModeEmbeddingsOnly = "embeddings_only"
      // EnrichmentModeFull runs summaries and embeddings.
      EnrichmentModeFull = "full_enrichment"
  )
  ```

  All three string values + identifier names match SKETCH §3 byte-for-byte. SPEC §3.1.5 wire format verified (F1).
- **§9.3 Constant names** — R2 unchanged. `EnrichmentModeStructuralOnly` / `EnrichmentModeEmbeddingsOnly` / `EnrichmentModeFull` match current-tree exactly.
- **§9.4 Methods landed** — R2 unchanged. Only `String()` + `IsValid()`. R2 did not introduce any new methods (no `Parse`, no `MarshalText`, no `UnmarshalText`). §9.10's boundary-discipline lock is a contract, not a method addition — preserves §9.4 lock.
- **§9.5 Zero value is invalid** — R2 unchanged. §3 godoc still states `EnrichmentMode("").IsValid() == false`. §5 JSON test bullet (F5) reinforces this by exercising `IsValid` on populated invalid value; does not introduce a special zero-value sentinel.
- **§9.6 No `EmbeddingMode` constants in this drop** — R2 unchanged. R2 absorption did not introduce `EmbeddingMode*` references in §3, §4, or §7.1.
- **§9.7 File paths** — R2 unchanged. §4 tree-shape diagram and §7.1 paths preserve `next/internal/core/enrichment_mode.go` + `_test.go` exactly. §8.14's whole-tree count (6 files) is consistent with §9.7's file-path lock — no path drift.
- **§9.8 No magefile changes** — R2 unchanged. §6 still says "no changes." R2 did not introduce any magefile-target reference.
- **§9.9 Single droplet** — R2 unchanged. §7 still names one droplet (4.1). R2 absorption added §9.10 + §9.11 (new locks) and modified §8.2 / added §8.14 (new sentinels) and added one §5 test bullet — none of these changes droplet count.

R2 absorption is **additive on locks and sentinels** (§9.10, §9.11, §8.14, one §5 bullet) and **substitutive on one sentinel** (§8.2 regex tightened, no scope change). No locked decision is weakened, no scope is silently expanded.

- **Verdict:** supported. R1 verdicts intact; R2 additions strictly extend the lock surface.

## Notes (non-blocking)

No new notes this round. The R1 N1-N3 notes are explicitly deferred in the R2 source line (F6); the R2 absorption did not introduce new gaps that would warrant N4+.

## Coverage of attack vectors

The R2 SKETCH preserves §10's 10 attack-vector list from R1. R2 absorbs the 5 confirmed counterexamples (C1, C2, C3, C5, C7) into §9 locks + §8 sentinels + §5 test cases; R1 already verified C8-C12 as refuted; M6 / N1-N3 explicitly accounted for. The R2 round adds no new attack vectors to §10 itself (the list is forward-looking attacks for the planner / falsification sibling, not absorbed mitigations). Coherent.

## Conclusion

**Verdict: pass.**

- All 5 dev-accepted mitigations (M1a → §9.10, M7 → §9.11, M2 → §8.2 rewrite, M3 → §8.14, M5 → §5 bullet) are evidence-grounded against R1 falsification source text + verified against the live tree state + verified against Go stdlib semantics (for the JSON test case).
- DROP_3 droplet 3.2.A1b lock-release in §9.11 verified byte-for-byte against DROP_3 PLAN.md line 82; "axis-based scope lock, not name-based" is faithful to the source.
- §8.2 R2 regex character-by-character verified against §3 const shape: matches all 3 const lines, rejects every plausible godoc / type-decl / switch line.
- §8.14 tree-shape count (4 DROP_3 + 2 DROP_4 = 6) verified by direct listing of `next/`, `next/cmd/hylla/`, `next/internal/core/`.
- §5 JSON silent-acceptance test claim verified against `go doc encoding/json Unmarshal` — typed string alias without `UnmarshalText` / `UnmarshalJSON` passes invalid values silently, and §3's `IsValid()` correctly rejects.
- R2 source line accounts for every R1 finding: 5 absorbed, 1 rejected (M6), 3 deferred (N1-N3), 2 unknowns resolved/deferred (U1, U2).
- Cross-reference citations (`C1`, `C2`, `C3`, `C5`, `C7`) verified pointing to correct counterexamples.
- §9.1–§9.9 R1 locks re-read; no regression introduced by R2 absorption.

R2 absorbs every blocking finding from R1 falsification cleanly without weakening any R1 lock. Sketch is ready for the planner to consume in Phase 1 (PLAN.md fill-in) once the parallel R2 falsification round also clears.

## Unknowns routed to orchestrator

- **U1 — Falsification pair's R2 verdict.** This R2 proof pass declares evidence completeness on the R2 absorption; the parallel R2 falsification pair (`SKETCH_QA_FALSIFICATION_R2.md`) may surface new counterexamples introduced by R2's additions or attack the absorption shape itself. Final close depends on both R2 rounds clearing per WORKFLOW.md round-suffix discipline.
- **U2 — Dev sign-off on §9.10 + §9.11 wording.** R2 source line says R2 mitigations "signed off 2026-05-12," but the orchestrator should confirm dev has read the verbatim §9.10 + §9.11 prose (not just the M-ID acceptances) before Phase 3 closes and Phase 4 build starts. Non-blocking for this R2 review.

## Hylla Feedback

None — this review touched only non-Go files (SKETCH.md, SKETCH_QA_PROOF.md, SKETCH_QA_FALSIFICATION.md, PLAN.md files, SPEC.md, DROP_3 PLAN.md + SKETCH.md, WORKFLOW.md) plus one short reference read of `main/internal/core/ingest_modes.go` for the §9.2 byte-for-byte re-verification. Hylla is Go-only today; non-Go review work bypasses Hylla by design (CLAUDE.md § Code Understanding Rules item 3). The single Go reference read was a spot-check where `Read` is the canonical tool. Go stdlib semantics verified via `go doc` (`encoding/json.Unmarshal`), which is the canonical tool per CLAUDE.md § Evidence Sources item 3. No Hylla queries attempted this round; no fallback misses to record.
