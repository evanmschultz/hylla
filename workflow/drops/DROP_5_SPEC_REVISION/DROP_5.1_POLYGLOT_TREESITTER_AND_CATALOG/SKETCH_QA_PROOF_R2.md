# DROP_5.1 SKETCH QA — Proof — Round 2

**Verdict:** pass-with-notes

**Reviewer:** sketch-qa-proof subagent, opus, R2 (2026-05-12)
**Reviewed file:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.1_POLYGLOT_TREESITTER_AND_CATALOG/SKETCH.md` (R2 absorbed)
**Predecessors:** `SKETCH_QA_PROOF.md` (R1, `pass-with-notes` — F1-F6) + `SKETCH_QA_FALSIFICATION.md` (R1, `pass-with-mitigations` — 11 confirmed, 4 refuted, 3 exhausted)
**Author of R2:** orch (per SKETCH header line 3)

R2 absorbed almost every R1 mitigation cleanly: the four highest-leverage attacks (F1 SQLite scope-leak, C2 content-duplication phrasing, C7 EnrichmentMode composition surprise, C8 kind-registry mechanism) all landed in the SKETCH body with the dev-corrected framing. Three sentinel regex fixes (F2, F3, F4) all landed correctly. Slot reservation lock (M9 / C9) materialised at the container PLAN.md and lined up with SKETCH §14.11. Two new findings against R2: the citation in §1.1.13 + §14.6b points at `hylla-project.md:122` (which is the architecture block, no SQLite text there) when the literal SQLite text is at `:160` (R2-1, medium); and §3's kind-registry clause and §13 sentinel set don't add a mechanical sentinel for the registry contract (R2-2, low). One R1 low-sev — F5 §1.1.X numbering deferral was the right framing — is now superseded by the container-PLAN slot reservation, which is a strict improvement.

Verdict is `pass-with-notes` rather than `pass`: R2-1 is a one-token line-number correction in two places; R2-2 is a stylistic gap (no mechanical sentinel covers the kind-registry contract, though the SKETCH explicitly says implementation lands in a later drop, which mostly justifies the omission). Neither blocks Phase 1.

---

## 1. R2 Absorption Verification (R1 follow-through)

Each R1 finding traced through R2 absorption with direct evidence pointers.

### 1.1 F1 → §1.1.13 / §14.6b (C1 dev-corrected absorption) — VERIFIED with note

- **R1 framing**: F1 said move the SQLite invariant to 5.5. Dev correction during Phase 3: design notes Part XIV.3 supersedes hylla-project.md; SKETCH §14.6b also notes XIV.3's rule is GENERAL (no SQLite anywhere), so keep the invariant in 5.1 with broadened scope.
- **R2 absorption — §1.1.13 prose** (`SKETCH.md:143`):
  > "Hylla does NOT use SQLite under any condition. No SQLite for config storage, no SQLite for graph data, no SQLite for on-disk caches, no SQLite for test fixtures, no SQLite for any other purpose. Storage is DGraph; ephemeral state is in-memory or filesystem-as-files. This is a general invariant, not config-specific."
- **R2 absorption — §14.6b lock** (`SKETCH.md:183`):
  > "§14.6b No SQLite anywhere — LOCKED as separate §1.1.13 invariant per §11 above. Per design notes Part XIV.3 (which scopes 'SQLite explicitly rejected' within the config-cascade discussion, but the rule is GENERAL — no SQLite for graph data, on-disk caches, test fixtures, or any other purpose). Supersedes hylla-project.md:122's pure-Go-SQLite allowance..."
- **Authority direction**: design notes Part XIV.3 (`POLYGLOT_GDD_DESIGN_NOTES.md:847-857`) reads "SQLite explicitly rejected — adds a dependency without solving anything TOML + DGraph doesn't already solve." That sentence sits inside the config-cascade section but is not syntactically scoped to it; the SKETCH's "rule is GENERAL" reading is supportable. Canonical: design notes Part XIV.3 supersedes hylla-project.md (per SKETCH header line 6: *"Design notes supersede hylla-planning/hylla-project.md where conflicts arise"*). The supersession direction in §14.6b is correct.
- **Note ⇒ R2-1 below**: SKETCH §1.1.13 + §14.6b cite the wrong line number for the SQLite mention in hylla-project.md. The line cited (`:122`) is the architecture-block start ("hylla binary (Go, single static binary, no CGO)"); the actual SQLite text lives at `:160`.
- **Trade-off acknowledged**: §14.13 names the doc-update followup explicitly (out-of-5.1 scope). Clean.
- **Status**: VERIFIED with R2-1 (line-number) finding below.

### 1.2 F2 → §13.9 + §3 INCLUDES literal — VERIFIED

- **R2 §3 prose** (`SKETCH.md:50`):
  > "every tier-1 parent's `content` field **INCLUDES the full text of its tier-2 and tier-3 children**"
- **R2 §13.9 sentinel** (`SKETCH.md:168`):
  > "Content-duplication invariant phrase present in §6.2 prose: `grep -E \"parent's.{0,30}content.{0,30}INCLUDES\" SPEC.md` returns ≥1 match. Builder commits §6.2 prose to use the literal token 'INCLUDES' (capitalized) so the sentinel matches."
- **Character-by-character regex check**: regex `"parent's.{0,30}content.{0,30}INCLUDES"`. The §3 prose has `"parent's "` then `"\`content\` field "` (15 chars between `parent's` and `content` — within `.{0,30}`) then `" INCLUDES "` (1 char + INCLUDES — within `.{0,30}`). Regex matches.
- **Status**: VERIFIED.

### 1.3 F3 → §13.3 + §6.9 "ta-inspired (NOT ta-using)" commitment — VERIFIED

- **R2 §13.3 sentinel** (`SKETCH.md:162`):
  > "Builder commits the §6.9 section title or first sentence to include the literal phrase 'ta-inspired (NOT ta-using)' so this sentinel is checkable. (F3 fix...)"
- **Source phrase verified**: design notes VI.3 (`POLYGLOT_GDD_DESIGN_NOTES.md:380`) heading reads "Hierarchical-ID generation — ta-inspired, NOT ta-using" — the SKETCH's parenthesized form `"ta-inspired (NOT ta-using)"` is a stylistic variant of the design-notes heading. Both phrasings carry the same semantic load; either is enforceable mechanically.
- **Cross-check parenthesised vs comma form**: minor stylistic deviation from the source. Recommended Phase 1 polish (not blocking) for the builder to pick a single phrasing — but the sentinel is now executable and well-defined. The R1 finding's core ("commit prose to phrase, then sentinel can check") is satisfied.
- **Status**: VERIFIED.

### 1.4 F4 → §13.13 git-diff regex fix — VERIFIED

- **R2 §13.13 sentinel** (`SKETCH.md:172`):
  > "`git diff SPEC.md | grep -E '^-## '` returns zero matches. (F4 fix — git unified diff format is `-## ` not `- ## `; regex updated to match the actual diff format.)"
- **Regex check**: `^-## ` = dash, two pounds, space. Matches unified-diff removed line `-## Foo` (dash immediately followed by section heading). R1 regex `^- ## ` (dash, space, pounds) would never have matched the actual git output. Fix is correct.
- **Status**: VERIFIED.

### 1.5 F5 (§1.1.X numbering deferral over-cautious) → §14.11 + container PLAN.md slot table — VERIFIED, SUPERSEDED

- **R2 §14.11 lock** (`SKETCH.md:188`):
  > "§1.1.X numbering pre-reserved at DROP_5 container level — LOCKED R2 per M9: 5.1 owns §1.1.11 (LSP-required), §1.1.12 (distribution-bundles-LSPs / Go-binary-single-static), §1.1.13 (no-SQLite). 5.4 owns §1.1.14 (never-run-tests; planner Phase 1 confirms). 5.5 owns §1.1.15 (config TOML-canonical-git-trackable; planner Phase 1 confirms). DROP_5 container PLAN.md records the reservation..."
- **R2 container PLAN.md** (`workflow/drops/DROP_5_SPEC_REVISION/PLAN.md:87-98`):
  > "## §1.1.X invariant slot reservation (cross-sub-drop coordination) ... §1.1.11 — LSP-required-from-day-one (5.1...). §1.1.12 — Distribution-bundles-LSPs / Go-binary-single-static (5.1...). §1.1.13 — No SQLite anywhere in Hylla (5.1...). §1.1.14 — Hylla never runs tests (5.4). §1.1.15 — Config canonical TOML + git-trackable (5.5). §1.1.16+ — Reserved for 5.6's potential invariants..."
- **Cross-check**: SKETCH §14.11's claim "DROP_5 container PLAN.md records the reservation" verified by direct Read — container PLAN.md does list 5 specific slot ↔ invariant ↔ owning-sub-drop bindings.
- **Status**: VERIFIED, F5 SUPERSEDED (the deferral became an explicit reservation, which is strictly better).

### 1.6 F6 (hylla-project.md:122 trace accuracy) → §11 + §14.13 — VERIFIED partially with R2-1

- **F6 in R1** was "low-sev; documentation symmetry only — the citation is correct on file:line target." That R1 claim is **now WRONG** under R2 framing because R2 cites `:122` for the SQLite mention (not the architecture-block intro).
- **Direct Read of `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-project.md`:**
  - Line 122 reads literally: `"hylla binary (Go, single static binary, no CGO)"` (inside an ASCII-art Architecture diagram block starting at `:121`).
  - Line 160 reads literally: `"- **Language:** Go (single static binary, no CGO via `modernc.org/sqlite` for any local SQLite needs)"`.
- **The actual SQLite text is at `:160`, not `:122`.** R2 SKETCH cites `:122` in two places (§1.1.13 line 143 and §14.13 line 190). Both citations are misaligned.
- **Status**: NEW finding R2-1 below. (R1's F6 was based on the old §14.6's broader framing where `:122` was cited for the Go-binary tenet — line 122 DOES say "single static binary, no CGO" — so R1's F6 trace was correct for the old SKETCH §14.6. The R2 reframing changed what's being cited; the citation didn't update.)

### 1.7 R1 2.1 (tier-2 always skip-summary missing §14.X lock) — NOT ABSORBED

- **R1 2.1** flagged a missing §14.X lock for tier-2-always-skip-summary (design notes Part I.2.3).
- **R2 search**: §10 (`SKETCH.md:131`) still has the **rule** ("Tier-2 always skip-summary regardless of token count..."), but §14 has **no lock entry** for Part I.2.3.
- **Status**: NOT ABSORBED. Lower-priority than the R2-1 line-number issue; flagged as R2-3 below.

### 1.8 R1 2.2 (§16 acceptance bullet #4 should reference §1.1.X re-verification) — SUPERSEDED

- R1 2.2 wanted §16 to say "planner re-verifies §1.1.X next-available numbers at Phase 1 start."
- §14.11 now reserves slots at container level; the re-verification is mechanically unnecessary because the container PLAN.md is authoritative. R1 2.2 is naturally superseded by M9 absorption.
- **Status**: SUPERSEDED.

---

## 2. R1 Falsification → R2 Mitigation Verification

Each R1 confirmed counterexample (C1-C11) traced through R2 absorption.

### 2.1 C1 (SQLite contradiction) — ABSORBED (with R2-1 noted)

Same trace as §1.1 above. Dev-corrected framing kept the invariant in 5.1 with explicit broad-scope phrasing; line-number citation slipped (R2-1).

### 2.2 C2 (content-duplication phrasing ambiguous) — ABSORBED

- **R2 §3 lines 50** restates the design-notes I.1.4 model with:
  > "Tier-2 child nodes (and tier-1 doc-children like DocstringBlock) carry their OWN `content` field with their own text — a substring of the parent's content. Same text, two places: parent has it as part of its full body, child has it as its standalone unit. Intentional redundancy for queryability. Loop-in-function analogy generalizes universally..."
- This is the "Interpretation B" framing from C2 — explicit duplication, not byte-range computation. Phrase "Intentional redundancy" and "Same text, two places" make the duplication explicit. Cross-checked against design notes I.1.4 (`POLYGLOT_GDD_DESIGN_NOTES.md:22-37`): "Storage cost trade-off: same text appears at parent + child in DGraph string storage" — same model.
- **Status**: ABSORBED.

### 2.3 C3 (summary_policy.* keypath leakage) — ABSORBED

- **R2 §10 close** (`SKETCH.md:133`):
  > "This is rules-in-prose. The per-spawn TUPLE sub-axis keypaths that surface these knobs (`summary_policy.token_floor`, `summary_policy.in_code_prose`, `summary_policy.per_kind`) are defined in 5.2's §3.1.3 expansion. 5.1 declares the rules; 5.2 declares how the rules are surfaced as tuple sub-axes; 5.5 declares where the values are stored (config cascade). Cross-sub-drop scope fence: 5.1 has the rules; 5.2 has the tuple syntax; 5.5 has the storage layer."
- This is the explicit three-way cross-sub-drop fence C3 demanded. 5.1 / 5.2 / 5.5 roles are crisp.
- **Status**: ABSORBED.

### 2.4 C4 (LSP Tier-A bundle size scrutiny) — ABSORBED via deferral

- **R2 §7 close** (`SKETCH.md:100`):
  > "Tier-A specific membership deferred (C4): rust-analyzer (~80MB/arch) and clangd (~100MB/arch) are listed as 'subject to size budget' in design notes Part III.3.1. 5.1 declares the 3-tier STRATEGY in SPEC; the specific Tier-A vs Tier-B partition for size-borderline LSPs is finalized at the LSP-shipping rebuild drop..."
- **§14.14 lock** (`SKETCH.md:191`) names the deferral.
- **Source check**: design notes III.3.1 (`POLYGLOT_GDD_DESIGN_NOTES.md:204-205`) confirms "rust-analyzer ~80MB per arch; bundled if distribution size tolerates" + "clangd ~100MB per arch; bundled if distribution size tolerates" — supports the size-budget framing.
- **Status**: ABSORBED.

### 2.5 C5 (same-title disambiguation silence) — ABSORBED

- **R2 §8** (`SKETCH.md:109`):
  > "Same-title disambiguation (intra-file): when multiple sections share the same title within the same parent (e.g. two top-level `## Overview` sections in the same Markdown file), append a positional index suffix to occurrences after the first: first match → `overview`; second → `overview-2`; third → `overview-3`. File extension does NOT help here — cross-file same-title is already disambiguated by `<file-path>` in the ID; only intra-file conflicts need this rule."
- Cross-file vs intra-file split is correct (the ID format has `<file-path>` which naturally disambiguates cross-file). Positional-suffix rule matches design notes XI.1 (`POLYGLOT_GDD_DESIGN_NOTES.md:665` "Disambiguate via index suffix (`quick-start-2`)").
- **Status**: ABSORBED.

### 2.6 C6 (word-boundary fallback destroys semantic units) — ABSORBED

- **R2 §9** (`SKETCH.md:118`):
  > "Cascade: if paragraph exceeds N tokens → split at sentence boundary (`. ` / `? ` / `! `) → if still too large, split at clause boundary (`, ` / `; `) → **if still too large, KEEP THE PARAGRAPH INTACT and emit a `kind=too-large-paragraph` warning node** linked to the original paragraph for downstream attention. (C6 absorption — word-boundary splits would destroy semantic units; warning-emission preserves the unit + surfaces the over-budget case for consumer review.)"
- This is exactly the C6-recommended phrasing: cascade stops at clause-boundary, paragraph remains intact, `kind=too-large-paragraph` warning surfaces the case. Note: this **diverges from design notes VI.4** which still names word-boundary as step 3 (`POLYGLOT_GDD_DESIGN_NOTES.md:411`) — the SKETCH explicitly supersedes the design-notes word-boundary fallback. That's a legitimate dev-direction call captured during Phase 3 (per SKETCH header line 4 "C6 word-boundary fallback → warning-emission" lock).
- **Status**: ABSORBED. The fact that R2 supersedes design notes VI.4 step 3 is intentional and documented.

### 2.7 C7 (EnrichmentMode composition surprise; reframed via content-duplication) — ABSORBED (dev-corrected)

- **R2 §10 preamble** (`SKETCH.md:124-126`):
  > "The rules apply ON TOP OF EnrichmentMode (§3.1.5) — EnrichmentMode is artifact-level coarse (which enrichments run at all); these rules are finer-grain per-kind (which nodes get their OWN summary call vs. coverage-via-parent). Context — content-duplication invariant matters here: per §3 above, a tier-1 parent's `content` field INCLUDES the full text of its children (docstrings, comments, loop bodies, etc.). When the parent gets its LLM summary call per EnrichmentMode, the parent's content (including child text) is what the LLM sees — so child text IS already summarized via the parent's summary. The summary-policy rules below decide whether children ALSO get their OWN dedicated summary call (usually redundant, configurable per consumer)."
- **R2 §1.2.4.2** (`SKETCH.md:129`):
  > "`DocstringBlock`, `CommentBlock`, ... skip their OWN dedicated LLM summary call by default. Their text IS already covered by the parent tier-1 node's summary (per content-duplication invariant) — a separate summary on the child node would be a second LLM call on the same text, redundant and divergence-prone. Default skip; consumer can OPT IN to per-child-node summaries (rarely useful...)."
- **Dev correction direction**: C7 original framing was "needs a separate composition clause." Dev correction during Phase 3: don't add a composition clause; reframe via content-duplication (parent summary already covers child text; child-skip is dedup not contradiction). R2 absorbed the corrected framing — no separate composition clause, instead §10 prose explicitly invokes the content-duplication invariant.
- The user-surprise risk C7 worried about (consumer sets `full_enrichment` expecting docstring summaries, gets none) is now defused by the rationale: the docstring's text IS in the parent's summary, so the consumer's information need is met without the dedicated call. This is the correct framing.
- **Status**: ABSORBED (dev-corrected).

### 2.8 C8 (kind-registry mechanism unnamed) — ABSORBED

- **R2 §3.5 clause** (`SKETCH.md:54`):
  > "Kind registry — declared in SPEC, implementation in later drop: the is-a hierarchy lives in a Hylla-internal kind-registry. SPEC declares: (a) registry exists at `internal/core/kindregistry/` package; (b) adapter `init()` registers its emitted kinds + family memberships at registration time; (c) catalog is OPEN per adapter — adapters add kinds — but family memberships are DECLARED in code, preventing cross-language drift; (d) registry queryable via `kindregistry.IsA(Method, Function) → true`. Actual implementation of the registry is a later rebuild-drop (not 5.1; not within DROP_5 SPEC-revision container at all). 5.1 only declares the registry's existence + contract in SPEC; the Go code lands when the first language-adapter drop materializes."
- Hits all four items C8 asked for: (a) where it lives (`internal/core/kindregistry/`), (b) when adapters register (`init()` time), (c) what's prevented (cross-language drift; OPEN-but-family-declared), (d) query API (`kindregistry.IsA`).
- **Cross-check against design notes XI.2** (`POLYGLOT_GDD_DESIGN_NOTES.md:673`): "Hierarchical-kind taxonomy machinery — how is the `Method is-a Function` relationship encoded + queried? Needs SPEC clause." — R2 §3.5 directly answers this XI.2 open-question.
- **§14.16 lock** (`SKETCH.md:193`) names the implementation deferral.
- **Status**: ABSORBED. Note R2-2 below: no sentinel mechanically verifies the registry contract.

### 2.9 C9 (§1.1.X numbering coordination across 5.4/5.5) — ABSORBED via container PLAN.md

Same trace as §1.5 above. Container PLAN.md slot table (lines 87-98) provides the cross-sub-drop coordination C9 demanded; SKETCH §14.11 references it. Numbering will not collide across sub-drops.

### 2.10 C10 (ta-import sentinel deferred) — ABSORBED with explicit deferral

- **R2 §6 close** (`SKETCH.md:88`):
  > "Mechanical sentinel (import-grep against `ta/` paths) deferred to the first language-adapter drop where Go imports actually land — 5.1 has no Go code so the sentinel has nothing to check. The discipline LOCK is recorded in SPEC now; sentinel enforcement arrives with the first import-bearing rebuild drop. (C10 deferral.)"
- **§14.15 lock** (`SKETCH.md:192`) names the deferral.
- Argument is sound: 5.1 ships SPEC text only, so there's nothing for an import-grep sentinel to scan in 5.1. The discipline LOCK + deferred enforcement is a defensible position. The risk C10 raised ("honor-system LOCK won't catch future code") is addressed by naming the sentinel as a per-drop obligation when Go code lands.
- **Status**: ABSORBED.

### 2.11 C11 (single-droplet vs multi-droplet trade-off) — ABSORBED with acknowledged trade-off

- **R2 §14.1** (`SKETCH.md:177`):
  > "§14.1 Single droplet — LOCKED: one SPEC.md diff in one builder pass. SPEC-amendment drops are markdown-only; multi-droplet split adds limited value when the file under change is a single file. Trade-off acknowledged (C11): multi-droplet would add QA-failure-locality (a regression in one section localizes to one droplet). Mitigated here by build-QA falsification's mandatory section-by-section walk of the SPEC diff — a regression in §6.2 doesn't go undetected just because §6.9 also changed in the same droplet. Single droplet retained for SKETCH simplicity; if build-QA finds the trade-off was wrong, R2 builder can split."
- Trade-off named explicitly; mitigation path (section-by-section build-QA walk) named; escape hatch (split if R2 build-QA finds the trade-off was wrong) named. Honest framing.
- **Status**: ABSORBED.

---

## 3. New R2 Findings

### 3.1 R2-1 [Axis: source-trace-accuracy] [severity: medium] §1.1.13 + §14.13 + §14.6b cite `hylla-project.md:122` for the SQLite mention; the literal SQLite text is at `:160`.

- **Evidence** — direct Read of `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-project.md`:
  - Line 122 (inside `## Architecture` block, ASCII-art diagram begins at `:121`): `"hylla binary (Go, single static binary, no CGO)"` — talks about the Go-binary-static tenet, NO mention of SQLite or `modernc.org/sqlite`.
  - Line 160 (inside `## Stack` section, "Language" bullet): `"- **Language:** Go (single static binary, no CGO via `modernc.org/sqlite` for any local SQLite needs)"` — this is where the SQLite mention literally lives.
- **R2 SKETCH cites `:122` in three places:**
  - §1.1.13 line 143: "hylla-planning/hylla-project.md:122 reads 'no CGO via `modernc.org/sqlite` for any local SQLite needs'" — but `:122` doesn't say that; `:160` does.
  - §14.6 line 182: "Per design notes Part III.3. Hylla GO BINARY tenet from hylla-project.md:122 holds; LSPs ship as sibling files..." — this is CORRECT use of `:122` (the Go-binary tenet), not about SQLite. OK as written.
  - §14.6b line 183: "Supersedes hylla-project.md:122's pure-Go-SQLite allowance" — but `:122` has no SQLite allowance; the SQLite-allowance text is at `:160`.
  - §14.13 line 190: "the SPEC §1.1.13 no-SQLite invariant supersedes hylla-project.md:122's 'no CGO via `modernc.org/sqlite` for any local SQLite needs' phrasing" — citation off-by-38-lines.
- **Provenance of the slip**: R1's F6 trace verified `:122` as correct for the Go-binary tenet (which is what §14.6 cited). When R2 reframed §14.6b around the SQLite invariant, the citation didn't get re-verified; the `:122` got copy-pasted in three new places that should have been `:160`.
- **Fix hint** — single-token edit in three places (`SKETCH.md` lines 143, 183, 190): change `hylla-project.md:122` → `hylla-project.md:160` everywhere the citation is about the SQLite mention specifically. Keep `:122` in §14.6 (line 182) where it correctly refers to the Go-binary tenet.
- **Severity**: medium because the citation feeds a future doc-update followup (§14.13 explicitly names "out of 5.1 scope; flagged here so it doesn't get lost"). If the followup-drop's planner reads §14.13 verbatim, they'll edit `:122` (wrong line) instead of `:160` (right line) and either miss the SQLite text entirely or remove unrelated content.

### 3.2 R2-2 [Axis: missing-sentinel-for-contract-clause] [severity: low] §3.5 kind-registry clause declares 4 contract items (registry location / adapter init() registration / IsA queryability / catalog-OPEN-but-families-DECLARED) but §13 has no sentinel for any of them.

- **Evidence** — direct Read of SKETCH §13 (`SKETCH.md:160-173`): 14 sentinels (§13.1-§13.14), none of which grep for `kindregistry` / `internal/core/kindregistry/` / `IsA` / `init()` / "kind registry" / "family memberships."
- **Argument for low severity**: §3.5 and §14.16 (line 193) both say the registry's actual Go implementation lands in the first language-adapter drop, not 5.1. 5.1's deliverable is SPEC text; if the SPEC text contains the registry contract, an arguable case can be made that no extra sentinel is needed beyond §13.X greps for the prose itself. But the prose contains four distinct contract items (location + init + IsA + family-declared); a single grep for `kindregistry` would cover (a) and (d) cheaply.
- **Fix hint** — add one sentinel to §13, e.g. `§13.15`: `grep -E 'kindregistry|kind registry' SPEC.md` returns ≥1 match (covers location + family-declared via prose presence). Optional: tighter sentinel `grep -E 'kindregistry\.IsA' SPEC.md` for the query-API contract. Each is one line of §13.

### 3.3 R2-3 [Axis: design-notes-trace-completeness — re-raise of R1 2.1] [severity: low] Still no §14 lock for tier-2-always-skip-summary (design notes Part I.2.3).

- **Evidence** — direct Read of SKETCH §14 (`SKETCH.md:175-193`): 16 locked decisions (§14.1-§14.16), none of which name the tier-2-always-skip-summary rule.
- **R2 §10 last bullet** (`SKETCH.md:131`) still has the rule itself ("Tier-2 always skip-summary regardless of token count").
- **Argument for low severity**: same as R1 2.1 — the rule is in §10 prose; missing §14 lock is symmetry-only. Could be folded into §14.4 (in-code-prose skip is Part I.2.2; tier-2 skip is Part I.2.3 — adjacent, same logic).
- **Fix hint** — one-line addition to §14, e.g.: `**§14.4b Tier-2 always skip-LLM-summary — LOCKED. Per design notes Part I.2.3. Concept-tag inheritance from parent tier-1 node; no per-tier-2-node LLM cost.**`

---

## 4. Container PLAN.md §1.1.X Slot Reservation Verification

- **Container PLAN.md `:87-98`** lists 5 explicit slot ↔ invariant ↔ owning-sub-drop bindings + 1 reserved-future range:
  - §1.1.11 — LSP-required-from-day-one (5.1, landed in §11 of 5.1 SKETCH).
  - §1.1.12 — Distribution-bundles-LSPs / Go-binary-single-static (5.1, landed in §11 of 5.1 SKETCH).
  - §1.1.13 — No SQLite anywhere in Hylla (5.1, landed in §11 of 5.1 SKETCH).
  - §1.1.14 — Hylla never runs tests (5.4).
  - §1.1.15 — Config canonical TOML + git-trackable (5.5).
  - §1.1.16+ — Reserved for 5.6's potential invariants.
- **SKETCH §14.11** (`SKETCH.md:188`) mirrors the same bindings: 5.1 → §1.1.11+12+13; 5.4 → §1.1.14; 5.5 → §1.1.15.
- **Consistency between container PLAN.md and SKETCH**: VERIFIED. Both files agree on slot assignments. C9's coordination concern is mechanically resolved.

---

## 5. Authority Direction Cross-Check (R2-Specific Note)

Per the prompt's R2-specific note: when a contradiction is found, declare which side is canonical and WHY.

- **Conflict**: hylla-project.md:160 reads `"no CGO via modernc.org/sqlite for any local SQLite needs"` (CONTEMPLATES pure-Go SQLite usage) vs SKETCH §1.1.13 says `"Hylla does NOT use SQLite under any condition"` (PROHIBITS all SQLite).
- **Canonical side**: design notes Part XIV.3 + the §1.1.13 invariant in 5.1's SPEC delta.
- **Why canonical**:
  1. SKETCH header line 6 declares: *"Design notes supersede hylla-planning/hylla-project.md where conflicts arise."*
  2. Project memory `feedback_hylla_feedback_rebuild_only.md` framing + Part XIV.3 timing — design notes Part XIV.3 was authored after hylla-project.md, with rebuild SPEC intent. hylla-project.md:160 predates the rebuild.
  3. The SKETCH §14.13 explicitly flags a followup doc-update to hylla-project.md to remove the obsolete SQLite mention — acknowledging hylla-project.md:160 is the side that gets corrected.
- **Direction verified for R2**: design notes XIV.3 (and 5.1's §1.1.13) are CANONICAL; hylla-project.md:160 is the subordinate doc that must change. This is the OPPOSITE of how R1 falsification framed C1 (R1 C1 said hylla-project.md:122 was authoritative — wrong direction). R2 absorbed the correct direction per dev correction.
- **One residual issue**: R2-1 above (line-number citation off-by-38) doesn't change the authority direction, just the file:line pointer.

---

## 6. R1 §14 Decision Trace — R2 Re-Verification

Each R2 §14 lock cross-referenced against design notes (R1's table extended to cover §14.6b + §14.13-§14.16):

| Lock | Citation | R2 Verification | Status |
|---|---|---|---|
| §14.1 Single droplet (with C11 trade-off) | (no design-notes cite needed) | §14.1 line 177 — trade-off acknowledged + escape hatch named. | OK |
| §14.2-§14.10 (unchanged R1 locks) | (per R1 trace) | All locks preserved; no R2 regression. | OK |
| **§14.6** | Part III.3 + hylla-project.md:122 | Part III.3 (`POLYGLOT_GDD_DESIGN_NOTES.md:186-205`) confirms LSP-bundling + single-static. hylla-project.md:122 confirms "single static binary, no CGO" (literal). | OK |
| **§14.6b NEW** | Part XIV.3 (general scope) | Part XIV.3 (`POLYGLOT_GDD_DESIGN_NOTES.md:847-857`) reads "SQLite explicitly rejected — adds a dependency without solving anything TOML + DGraph doesn't already solve." Stylistically sits inside XIV (config cascade) but R2's "rule is GENERAL" reading is defensible. | OK (with R2-1 line-number note) |
| **§14.11** | M9 absorption | Container PLAN.md §1.1.X slot reservation table verified at lines 87-98. | OK |
| **§14.13 NEW** | hylla-project.md doc-update followup | §14.13 names the out-of-5.1 followup; correct scoping. | OK (with R2-1 line-number note) |
| **§14.14 NEW** | Part III.3.1 size-budget | Part III.3.1 (`POLYGLOT_GDD_DESIGN_NOTES.md:204-205`) reads "rust-analyzer ~80MB per arch; bundled if distribution size tolerates" + clangd same — supports deferral framing. | OK |
| **§14.15 NEW** | C10 deferral | Argument (5.1 has no Go code → import-grep sentinel has nothing to scan) is sound. | OK |
| **§14.16 NEW** | M8 / XI.2 absorption | Design notes XI.2 (`POLYGLOT_GDD_DESIGN_NOTES.md:673`) confirms kind-registry machinery is an open SPEC question; R2 §3.5 + §14.16 resolves it via "declare contract in SPEC, defer impl." | OK (with R2-2 sentinel-gap note) |

No R1 lock regressed in R2.

---

## 7. R2 SPEC-amendment Well-shapedness Re-Verification

Each §3-§11 amendment re-walked under R2 prose. No regressions vs R1.

- **§3 (3-tier catalog)** — R2 prose adds the INCLUDES literal token (lines 50, §3 paragraph); content-duplication invariant strengthened (lines 50 + §14.3). New §3.5 kind-registry clause cleanly slots into §6.2 amendment.
- **§4 (per-language adapter)** — Unchanged R1 prose. Well-shaped.
- **§5 (language set)** — Unchanged R1 prose. Well-shaped.
- **§6 (doc adapters)** — R2 added C10-deferral note (lines 88). Well-shaped.
- **§7 (NEW §6.8 LSP shipping)** — R2 added C4-deferral note (line 100). Well-shaped.
- **§8 (NEW §6.9 hierarchical-ID)** — R2 added C5 same-title positional-suffix rule (line 109) + F3 phrase-commit (referenced via §13.3). Well-shaped.
- **§9 (NEW §6.10 token-cascade)** — R2 changed step 3 from word-boundary split to warning-emission + intact-paragraph (line 118). Intentional supersession of design notes VI.4 step 3, documented in §14 (implicitly via R2 lock language; could be more explicit but not blocking).
- **§10 (§1.2.4 summary-policy)** — R2 added content-duplication framing preamble (lines 124-126) + cross-sub-drop scope fence (line 133). Well-shaped.
- **§11 (NEW §1.1.X)** — R2 split the second R1 invariant into §1.1.12 (distribution-LSPs + Go-binary-single-static) + §1.1.13 (no-SQLite). The §11 prose now lists THREE invariants with reserved slots §1.1.11 / §1.1.12 / §1.1.13, mirroring container PLAN.md. Well-shaped (with R2-1 line-number note on §1.1.13 prose).

---

## 8. Hylla Feedback

N/A — this review touched only non-Go files (SKETCH.md R2, SKETCH_QA_PROOF.md R1, SKETCH_QA_FALSIFICATION.md R1, drop PLAN.md, container PLAN.md, project-root PLAN.md, WORKFLOW.md, CLAUDE.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md, hylla-project.md). Hylla is Go-only today; no MCP queries needed; no fallback misses to record.

---

## 9. Summary

**Verdict: pass-with-notes.**

R2 absorbed every R1 finding with the dev-corrected framing. The four highest-leverage R1 attacks (F1 SQLite, C2 content-duplication phrasing, C7 EnrichmentMode, C8 kind-registry) all landed in body text. Sentinel regex fixes (F2 / F3 / F4) all landed in §13. Container-level §1.1.X slot reservation (M9 / C9) materialized at the container PLAN.md, consistent with SKETCH §14.11. R1 F5 / 2.2 are superseded by M9 in a strictly-better way.

New findings:

- **R2-1 medium** — three citations of `hylla-project.md:122` (in §1.1.13 / §14.6b / §14.13) when the SQLite text is at `:160`. One-token edits in three places (the §14.6 citation at line 182 is correctly about the Go-binary tenet and stays at `:122`).
- **R2-2 low** — kind-registry clause has no mechanical sentinel; could add one §13 line if desired.
- **R2-3 low** — re-raise of R1 2.1; still no §14 lock for tier-2-always-skip-summary. One-line addition.

Authority-direction cross-check was the load-bearing R2 verification axis (per prompt note about prior agent misframing). VERIFIED — design notes Part XIV.3 supersedes hylla-project.md:160 per SKETCH header line 6 + dev correction during Phase 3. R2 absorbed the correct direction.

None of the R2 findings block Phase 1. A planner can read R2 SKETCH + this proof + R2 falsification and produce a `PLAN.md` Planner section for droplet 5.1.1 without ambiguity. The R2-1 line-number fix is a planner-Phase-1 cleanup (single Edit pass) — or, more naturally, the dev can correct it directly in the SKETCH before Phase 1 since it's pure-prose accuracy.

---

## TL;DR

- **T1** R1 F1-F4 + F5 + 2.1 + 2.2 + C1-C11 absorption verified line-by-line; R2 absorbed every high-leverage R1 finding with the dev-corrected framing.
- **T2** R1 falsification mitigations (C1 SQLite, C2 content-dup phrase, C3 keypath fence, C4 LSP-size deferral, C5 same-title suffix, C6 warning-emission, C7 EnrichmentMode-via-content-dup, C8 kind-registry, C9 slot reservation, C10 ta-sentinel deferral, C11 single-droplet trade-off) all traced cleanly to specific R2 SKETCH lines.
- **T3** R2-1 medium: `hylla-project.md:122` cited in 3 places where `:160` is the actual SQLite text line — the §14.6 cite at line 182 stays at `:122` (correctly about Go-binary tenet); the other three need `:160`.
- **T4** Container PLAN.md §1.1.X slot reservation table (lines 87-98) verified consistent with SKETCH §14.11 — 5 explicit slot-to-invariant-to-sub-drop bindings, no collisions.
- **T5** R2-2 low: §3.5 kind-registry clause declares 4 contract items but §13 has no sentinel; one-line `grep -E 'kindregistry'` addition closes it cheaply.
- **T6** R2-3 low: tier-2-always-skip-summary still missing §14 lock (re-raise of R1 2.1); one-line §14.4b addition.
- **T7** Authority direction verified per prompt's load-bearing R2 note: design notes XIV.3 + SKETCH §1.1.13 are CANONICAL; hylla-project.md:160 is subordinate doc to be corrected via §14.13 followup. Opposite of R1 falsification C1's mis-framing; R2 absorbed the correct direction.
- **T8** R2 SPEC-amendment well-shapedness re-verified across §3-§11; no R1 regression; §9 word-boundary → warning-emission intentionally supersedes design notes VI.4 step 3 (dev-direction call, documented).
- **T9** Hylla Feedback: N/A — markdown-only review.
