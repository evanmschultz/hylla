# R2 — SPEC.md (770 lines)

Slice: `SPEC.md`. Access date 2026-08-26. Graph rebuilt 16798 nodes; used to locate, every hit
read as real bytes. Every `file:line` below was byte-verified this session (see SEARCHES I RAN).

## Headline

**SPEC.md is not the stale document this exercise assumes.** It was REBUILT under DL-220 and
installed at `58d612b4 docs: install the rebuilt SPEC (154 invariants, DL-226 gates)`. It carries
155 `INV-nnn` blocks and 39 `DES-nnn` blocks, every one with an `*F:*` falsifier and a `*G:*` gate,
and **all 52 `file:line` citations in it byte-verify.** It is the highest-integrity document in the
consolidation set. The consolidation value here runs almost entirely OUTWARD: SPEC is the DL-203
home for normative detail, and `HYLLA.md` §1 is a second, older copy of ~21 of its invariants.

Two real defects inside SPEC: one repealed ruling (INV-077) and one misattributed standards clause
(DES-143). Everything else is either correct, correctly `PLANNED`, or a duplicate held elsewhere.

---

## Rows

| doc:line | claim | verdict | disposition | note |
|---|---|---|---|---|
| SPEC.md:211-212 | INV-077 — "Ingest reconciles stranded GDD working rows before mutating — reported and cleaned before any apply." | STALE | FIX | **DL-234 (2026-08-23, `docs/MVP_DECISIONS_LOG.md:8040`) REPEALS the auto-clean half.** Verbatim: *"REPEALS the auto-clean half of the MVP reconcile contract; the fail-loud-REPORT half SURVIVES"* (`:8042-8043`), and DL-234 names `SPEC.md:211-212 (INV-077)` itself as one of five documents that *"MANDATE the repealed behaviour"* (`:8043-8044`). `docs/HANDOFF.md:84-90` independently records the same, and adds the precise scope: the falsifier at `:212` *"survives DL-234 intact while the cleaning half does not. INV-077 needs rewording, not deletion."* **Correct to:** ingest REFUSES on GDD working rows and REPORTS; cleanup happens only under an explicit override, inside the candidate-apply transaction; band-mutation authority is the named gate `GATE-BAND-AUTHORITY`. |
| SPEC.md:459 | DES-143 — "Cite §3.3 S1, §5.3 S10/S13, §5.4 S14 — never bare 'SKOS'." | REFUTED (partial) | FIX | **PRIMARY: W3C SKOS Reference, W3C Recommendation 18 August 2009, `https://www.w3.org/TR/skos-reference/`, retrieved 2026-08-26.** S1 §3.3 ✅ *"`skos:Concept` is an instance of `owl:Class`."* · S10 §5.3 ✅ *"`skos:prefLabel`, `skos:altLabel` and `skos:hiddenLabel` are each instances of `owl:AnnotationProperty`."* · **S13 is in §5.4, NOT §5.3** ❌ *"`skos:prefLabel`, `skos:altLabel` and `skos:hiddenLabel` are pairwise disjoint properties."* · S14 §5.4 ✅ *"A resource has no more than one value of `skos:prefLabel` per language tag."* The two CONTENT claims SPEC makes in the same sentence ("S13's pairwise-disjoint label properties", "S14's at-most-one-`prefLabel`-per-language-tag") are both VERIFIED verbatim. **Correct to:** `Cite §3.3 S1, §5.3 S10, §5.4 S13/S14`. |
| SPEC.md:28-29 | INV-006 — "every production search path applies the same veracity/trust/activation/UCB blend"; falsifier names "a `veracity` 0.0 node suppressed on one surface and surfaced on another" | CONTRADICTED (by code) | KEEP | The falsifier fires today. MCP: `hylla_search::search_weighted(...)` at `crates/hylla-mcp/src/tools/search.rs:348`. FE: plain `.search(...)` at `crates/hylla-fe-api/src/api.rs:614` and `:921` — no blend, no activation. `rg -n "search_weighted" crates/ app/src-tauri/src` returns exactly one call site outside `hylla-search`. Normative MUST, code is the defect (README rule 2). Same fact is duplicated at `HYLLA.md:635` (hylla-search crate cell). |
| SPEC.md:265 | INV-003 / INV-148 rest on a token-budget enforcer | ORPHANED (enforcer) | KEEP | `apply_token_budget` (`crates/hylla-search/src/rank.rs:265`) is documented at `rank.rs:18` as *"the NO SILENT CAPS discipline"*. Proof of orphan: `rg -n "apply_token_budget" crates/` returns only the definition, its own three tests (`:353,:364,:378`), the doc comment, and the `lib.rs:42` re-export — **zero production callers.** Duplicated at `HYLLA.md:635`. INV-003 stays KEEP; it is correctly `GATE-OWED`. |
| SPEC.md:700-701 | "The inverse gate must be DELETED IN CODE… a compiled-enum assertion pinning the `Node` variant count at SEVEN is green precisely while the defect stands" | VERIFIED (self-refuting clause is accurate) | KEEP | `crates/hylla-workflow/src/def.rs:535` `fn schema_node_kind_enumerates_seven_variants()` still exists and still executes. SPEC's own `*F (this clause):*` — *"a green CI run in which a seven-variant assertion still executes"* — is currently satisfied. SPEC is honest about it; this is a CODE unit, not a doc row. Duplicated at `HYLLA.md:637`. |
| SPEC.md:5 | "Ids are stable and never renumber — cite `INV-nnn`/`DES-nnn`, **never a section number**." | VERIFIED, and mass-violated OUTSIDE SPEC | ASK | `grep -c '^## [0-9]' SPEC.md` = **0** — SPEC has no numbered sections at all. Yet `rg -no "SPEC §[0-9][0-9.]*" crates/ xtask/ app/src-tauri/src` = **602 hits**, and `rg -no "SPEC §[0-9][0-9.]*" HYLLA.md docs/*.md` = **74 hits** (11 in `HYLLA.md` alone: `:54,:69,:133,:149,:182,:199,:213,:222,:239,:631,:635`). **Every one of the 676 is dangling.** Migration has begun — `crates/hylla-fe-api/src/bin/devserver.rs:50` correctly cites `` `SPEC.md` `DES-154` `` — but 602 code comments and 74 doc lines still point at an abolished scheme. Worst specimen: `HYLLA.md:133` cites "SPEC §2197", a LINE number formatted as a section. This is the single largest SPEC-adjacent defect in the repo and it needs a developer ruling on scope (code sweep is roadmap RM24 territory). |
| SPEC.md:13-14 | INV-001 — Hylla hardcodes no policy | DUPLICATE | CONSOLIDATE -> SPEC.md | Second copy at `HYLLA.md:47-64` (18 lines), which itself points back: *"This is SPEC §1.1.4 primitives-not-policy generalized…"* (`HYLLA.md:53-55`) — a dangling section ref. DL-203 home for normative detail is SPEC. |
| SPEC.md:22-23 | INV-004 — provider not decider in the core | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:69-72`, which cites "SPEC §1.1.20" (dangling). |
| SPEC.md:484-491 | INV-146/147/148 — skill primitive, two finding classes, context budget | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:73-76`. |
| SPEC.md:410-438 | INV-120..129 — concept identity, lookup, prefilter+verdict, phases | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:77-88` (12 lines). |
| SPEC.md:310-326 | INV-090/092/095 — ready-NOW feed, child-completeness gate, generation via harness spawn | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:89-93`. |
| SPEC.md:60-91 | INV-020/021/003/030/110 — one seam one adapter, two write bands, no silent caps, no libsql leakage | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:94-106` (13 lines). SPEC's version is strictly richer: it carries the trait line numbers (`traits.rs:1787/1889/1941/1998/2122`), all byte-verified. |
| SPEC.md:97-128 | INV-040..050 — snapshot≠version, mint authority, semver bitpack, git ordinal, forward-only | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:107-117` (11 lines). |
| SPEC.md:397-401 | INV-117/118 — three weights, UCB, activation never through `apply()` | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:118-121`. |
| SPEC.md:527-609 | INV-160..187 — the whole GDD leg | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:122-134` (13 lines). `HYLLA.md:133` is the "SPEC §2197" specimen. `HYLLA.md:134` is one of DL-234's five auto-clean defects. |
| SPEC.md:697-707 | INV-209/210/211 — five primitives, hooks capability-scoped, FE is a viewer | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:135-148` (14 lines). |
| SPEC.md:670-686 | INV-200..205 — RunDir isolation, lagom seal, no silent substitution, argv, env-value refusal | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:149-181` — **33 lines, the largest single duplication in the repo.** SPEC's version is tighter and carries verified anchors (`harness.rs:304`, `tests/secret_on_disk.rs`). |
| SPEC.md:712-716 | INV-213/214 — durable audit store, settable reported retention | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:182-185`, citing "SPEC §1.1.31, §14.5" (both dangling). |
| SPEC.md:41-45 | INV-010/011 — one config reader, path resolution before any store opens | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:186-189`. |
| SPEC.md:214,328,566,575 | INV-078/096/173/176 — the three crash-recovery legs | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:190-194`. |
| SPEC.md:343-358 | INV-101/102 — per node-TYPE×ACTION templates, no generic fallback, fence-with-clause-first | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:195-197`. |
| SPEC.md:16-20,394,469,13,376 | "SEVEN INVARIANTS" list | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:198-201` enumerates seven names; all seven have INV homes (INV-002/003, search-first INV-124, agent-driven INV-095, per-model INV-116, generated docs INV-141, enforce-the-declaration INV-001, embeddings INV-110). The HYLLA list adds no content SPEC lacks. |
| SPEC.md:376-380,403 | INV-110/111/119 — embeddings graph-validity, structural-phase embedding, probe rule | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:202-219` (18 lines). |
| SPEC.md:382-389,277 | INV-112/113/114, INV-085 — token guard, per-item isolation, typed fallback event, split reserved from agent profiles | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:220-227`, citing "SPEC §6.3.2 / §6.10 / §7.7 / §5.4 / §6.14" — five dangling refs in one bullet. |
| SPEC.md:637-641 | INV-190/191 — two trust surfaces; no LSP on untrusted | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:228-239`, citing "SPEC §12.24" (dangling; the real home is DES-171 at `SPEC.md:660`). |
| SPEC.md:31-32 | INV-007 — paper posture on every outward claim | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:240-242`. |
| SPEC.md:643-644 | INV-192 — vulnerability is the cross-surface JOIN, never re-detection | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:243-244`. |
| SPEC.md (H, all) | Embedding batch budget | PLANNED (absent) | ASK | **SPEC lags the decisions log.** Highest DL cited anywhere in SPEC is DL-226; `docs/MVP_DECISIONS_LOG.md` runs to DL-238. DL-227 (`:7723`) and its amendment DL-231 (`:7908`) rule the aggregate embedding batch budget a DECLARED value with a shipped default DEFINITION at an algo-independent keypath, never a compiled constant — a textbook INV-001 instance with no INV in §H. Needs a ruling on whether it becomes an INV or stays a DL-only fact. |
| SPEC.md (E/G, all) | T0 eviction; `file_root_kinds` | PLANNED (absent) | ASK | DL-228 (`:7776`, eviction FK-1/FK-2 in declaration-driven form) and DL-233 (`:7996`, `file_root_kinds` a REQUIRED constructor parameter on the authoritative-walk path) have no SPEC representation. Both are product contract, not process. |
| SPEC.md:5 | "SPEC is the product contract only: it prescribes no model, dispatch, or QA process." | VERIFIED | KEEP | Correctly explains why DL-235/236/237/238 (QA-twin relations, severity gating, QA sandbox boundary) are ABSENT from SPEC. Their absence is conformance, not lag. Do not "fix" it. |
| SPEC.md:152 | DES-103 `*S:*` — "window-bound columns are spelled `version_start`/`version_end`… the renamed spelling does not exist" | VERIFIED | KEEP | `crates/hylla-storage-libsql/src/schema.rs:110` `version_start INTEGER NOT NULL,` · `:111` `version_end INTEGER,`. DL-219 (`:7506`) rules the `snapshot_*` rename; unbuilt. Correct `DES` + correct `*S:*`. |
| SPEC.md:295 | DES-120 `*S:*` — "a CHARACTER overlap exists (`ChunkParams::overlap_chars`, chunk.rs:56; `overlap_tail`, :289); a declared token cap, a declared token overlap, and code splitting do not" | VERIFIED | KEEP | `chunk.rs:56` `pub overlap_chars: usize,` · `chunk.rs:289` `fn overlap_tail(prev: &str, overlap: usize) -> String {`. Exact. |
| SPEC.md:521 | DES-154 `*S:*` — "both constants exist and agree; no gate compares them" | VERIFIED | KEEP | Rust: `crates/hylla-fe-api/src/bin/devserver.rs:55` `const DEFAULT_ADDR_TOML: &str = "fe_api_addr = \"127.0.0.1:4952\"\n";`. TS: `app/src/lib/hylla/transport.ts:74` `export const DEFAULT_FE_API_URL = "http://127.0.0.1:4952";`. Independently compiled, agree, no comparing gate. |
| SPEC.md:590-591 | INV-181 — MVP GDD scoped to git-tracked sources, lifecycle end held by `GddToolError::NotAGitRepo` on promotion/abandon/restore | VERIFIED (WIRED) | KEEP | All five cited sites verified: `crates/hylla-mcp/src/tools/gdd.rs:5034`, `:5044`, `:4523`, `:5410`, `:5420` each construct `GddToolError::NotAGitRepo`; `:5016` `fn git_commit_session(`; `:4513` `fn verify_abandon_undisturbed(`. Matches DL-221 (`:7568`). |
| SPEC.md:596-597 | INV-183 — "`lsp_gate` returns `Ok(())` for any non-`GrammarClass::Code` path before consulting the registry (gdd.rs:3539-3541)" | VERIFIED (WIRED) | KEEP | Exact bytes: `:3539` `if grammar_class(path) != GrammarClass::Code {` · `:3540` `return Ok(());` · `:3541` `}`. |
| SPEC.md:78 | INV-026 — "committed-band writes on every branch serialize on the adapter's single write gate (`apply.rs:108`)" | VERIFIED (WIRED) | KEEP | `crates/hylla-storage-libsql/src/apply.rs:108` `pub async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, LibsqlError> {`. |
| SPEC.md:398 | INV-117 `*G:*` — "`crates/hylla-search/src/rank.rs:439,455,495` UCB tests" | PARTIAL | FIX (minor) | All three lines exist but ALL THREE ARE INSIDE TESTS (`:439` `let cold = ucb_bonus(0, n, W.ucb_c);`, `:455` an `assert_eq!`, `:495` a comment). The gate cites only the test side; the PRODUCTION blend site is uncited, and per INV-006 only one of two production search paths applies the blend at all. Cite the production `blend`/`rerank` site alongside the tests. |
| SPEC.md:404 | INV-119 — external `sqlite3` misplans `count(*)` on the embeddings table | DUPLICATE | CONSOLIDATE -> SPEC.md | `HYLLA.md:722-729` carries the fuller measured account (DL-192). Two copies of a measured hazard; SPEC is the normative home, HYLLA's is a §11 operational gotcha. Genuinely arguable — flag to developer rather than merge blindly. |
| SPEC.md, whole file | All 52 `file:line` citations | VERIFIED | KEEP | Zero dangling, zero out-of-range, zero wrong-symbol. Full probe output retained; see SEARCHES I RAN. This is the cleanest citation record of any document in the set. |
| SPEC.md, numbering | INV-073, INV-086..088 absent mid-section | VERIFIED (deliberate) | KEEP | Interior gaps in §E and §F. Consistent with DL-220's self-liquidating design and SPEC.md:5 *"Ids are stable and never renumber"* — a retired invariant leaves a hole rather than renumbering. Not a defect; do not backfill. |
| SPEC.md:444 | DES-140 — "**No Rust crate implements SBM inference**" | UNVERIFIED | ASK | A capability-ABSENCE claim. `HYLLA.md:746-748` BLOCKS such claims from any doc *"until an accept-vs-control probe plus a second independent lens have attempted refutation"* (`docs/CASCADE_METHODOLOGY.md` §11.2). I found no probe artifact for it under `docs/evidence/`. I did not run a crates.io sweep — out of slice scope and it needs the two-lens protocol, not one researcher. Either produce the probe or soften the wording. |

---

## Section-level verdicts

| § | Range | Verdict | By what |
|---|---|---|---|
| A. Product-wide | INV-001..008 | **CURRENT** | INV-006 is contradicted by shipped code (two divergent search paths) — the doc is right, the code is the defect. All eight duplicated into `HYLLA.md` §1. |
| B. Configuration | INV-010..014 | **CURRENT** | Only §-gate with a live, verified gate command (`xtask env-guard`, `xtask/src/main.rs:18,23`). Lags DL-229/DL-231 on keypath placement. |
| C. Storage | INV-020..030 | **CURRENT** | Richest verified-anchor density in the file; all six `traits.rs` line cites exact. Nothing stale. |
| D. Identity & temporal | INV-040..050, DES-100..104 | **CURRENT** | DES-103's `*S:*` is accurate; DES-100 (DL-217 dual id) is correctly `PLANNED`. |
| E. Ingest & parsing | INV-060..078, DES-110..116 | **PARTLY STALE** | **INV-077 superseded by DL-234** (`docs/MVP_DECISIONS_LOG.md:8040`) — reword, do not delete. Missing DL-233 `file_root_kinds`. Rest current. |
| F. Documents & chunking | INV-080..085, DES-120..121 | **CURRENT** | DES-120 is the model block in the whole file: eight declarative bullets, four named owed gates, one exact `*S:*`. |
| G. Enrichment | INV-089..102, DES-130..132 | **CURRENT** | INV-089 was ADDED after SPECNEW_DRAFT_R5 — the newest content in the file. Missing DL-228 eviction. |
| H. Embeddings & vector search | INV-110..119 | **CURRENT** | Missing DL-227/DL-231 batch budget. INV-117's gate cites tests only. |
| I. Concepts | INV-120..129, DES-140..143 | **PARTLY STALE** | DES-143's SKOS clause attribution is wrong for S13 (verified against the 2009 W3C Recommendation). DES-140's SBM absence claim is unprobed. Otherwise current. |
| J. MCP, scope, skills | INV-140..150, DES-150..154 | **CURRENT** | DES-154 was added AFTER R5 and is already cited back from code (`devserver.rs:50`) in the new `DES-nnn` form. |
| K. GDD editing | INV-160..187, DES-160..164 | **CURRENT** | Largest section (28 INV), heaviest verified-anchor load, fully aligned to DL-221. The `HYLLA.md:122-134` copy is the one carrying the repealed auto-clean and the "SPEC §2197" specimen. |
| L. Trust, checks, findings | INV-190..195, DES-170..171 | **CURRENT** | DES-171's research rejections (wasm non-viable, ClamAV rejected, yara-x additive) are the class of thing SPEC exists to hold. Not re-verified this pass — out of slice, flagging as owed. |
| M. Harness, isolation, workflow, audit | INV-200..216, DES-180..185 | **CURRENT** | INV-209 + its inverse-gate clause are the most self-aware text in the repo: SPEC names the test that obstructs its own fix and classifies replacing it as a code unit. INV-216 is a genuinely novel meta-invariant. |
| Open questions | :762-771 | **CURRENT** | Correctly minimal; points at `docs/DEFERRED.md`. |

---

## SPECNEW_DRAFT_R1..R5 — which direction does supersession run?

**SPEC.md supersedes the drafts, unambiguously. They are ancestors, not successors.** Five
independent lines of evidence:

1. **Monotonic convergence toward SPEC.** Differing-line count against current `SPEC.md`:
   R1 = 218, R2 = 136, R3 = 117, R4 = 56, **R5 = 16**. Strictly decreasing.
2. **The R5→SPEC delta is pure ADDITION, in SPEC's favour.** Full diff is four hunks, all
   SPEC-side additions: a new **INV-089** (structural phase calls no model), a definitional
   sentence added to INV-090, an extraction-grounding sentence added to INV-124, an evidence
   sentence added to INV-126, and an entire new block **DES-154**. SPEC contains everything R5
   contains; R5 contains nothing SPEC lacks.
3. **The DL-225/DL-226 clauses are in SPEC and in R5 but NOT in R1.** R1's header stops at
   *"`GATE-OWED` names a gate that must be built."* SPEC and R5 continue: *"…its NAME plus the
   PROPERTY it must catch, one line and nothing more — the assertion, its fixtures, and its
   failure mode are designed when the gate is BUILT, against real code (DL-226)."* R1 also lacks
   the `*S:*` status-line paragraph entirely. The drafts predate DL-225/DL-226.
4. **Git installs SPEC from the drafts, not the reverse.** `58d612b4 docs: install the rebuilt
   SPEC (154 invariants, DL-226 gates)` is the commit that both created the R5 draft file's final
   state and installed `SPEC.md`; the two later commits (`7fd04384`, `1c1e7611`) touch `SPEC.md`
   ONLY. The drafts have been frozen since install.
5. **Nothing cites the drafts.** Code cites `SPEC.md DES-154` (`devserver.rs:50`); no source or
   doc references a SPECNEW file as authority.

**Recommendation:** they are spent scaffolding under `docs/evidence/` — the record of a five-round
rebuild. Retain or archive per `docs/archive/` convention (DL-203 says archive is never current
state), but they carry **zero** unabsorbed content and must never be consulted as authority. If
the owning researcher proposes merging anything FROM them INTO SPEC, that is backwards.

---

## Unsettled

- **The 602 `SPEC §N` code comments.** Needs a developer ruling on scope and timing. It is a
  mechanical sweep, but 602 comment edits across every crate is not a documentation act.
- **Whether DL-227/228/231/233 become INVs.** SPEC's own admission rule (`SPEC.md:5`) says a fact
  a reader could learn from the code does not belong in SPEC. Some of these may correctly stay
  DL-only. Ruling needed; do not auto-fold.
- **DES-140's SBM-absence claim.** Blocked from assertion by `HYLLA.md:746-748` until a two-lens
  probe runs. Not resolvable by one researcher.
- **INV-119 duplication with `HYLLA.md` §11.** Arguably a legitimate two-home case (normative
  invariant vs operational gotcha). Flagging, not merging.
- **DES-170/DES-171 research claims** (RTA reachability, wasm non-viability, ClamAV rejection)
  were not re-verified against primary sources this pass — out of slice budget. Owed.

---

## SEARCHES I RAN

```bash
# structure
wc -l SPEC.md docs/evidence/SPECNEW_DRAFT_R*.md docs/HANDOFF.md docs/MVP_DECISIONS_LOG.md HYLLA.md
grep -c '^\*\*INV-' SPEC.md            # 155
grep -c '^### DES-' SPEC.md            # 39
grep -c '\*F:\*' SPEC.md               # 166
grep -c '\*G:\*' SPEC.md               # 164
grep -c '^\*S:\*' SPEC.md              # 10
grep -o 'GATE-OWED' SPEC.md | wc -l    # 86
grep -o 'INV-[0-9]\{3\}' SPEC.md | sort -u | wc -l   # 155 == header count: every cross-ref resolves
# every INV block carries a *G:* line — python scan returned []

# citation sweep — 52 (file,line) pairs extracted from SPEC and printed with their real bytes
grep -o '`[a-zA-Z0-9_./-]*\.\(rs\|toml\|md\|json\)[:0-9,-]*`' SPEC.md | tr -d '`' | sort -u
python3 -B <scratchpad>/chk.py     # 52/52 exist, in range, and the symbol matches. Zero failures.

# supersession
git log --oneline -12 -- SPEC.md
for f in 1 2 3 4 5; do diff docs/evidence/SPECNEW_DRAFT_R$f.md SPEC.md | grep -c '^[<>]'; done
diff docs/evidence/SPECNEW_DRAFT_R5.md SPEC.md      # 4 hunks, all SPEC-side additions
head -20 docs/evidence/SPECNEW_DRAFT_R1.md docs/evidence/SPECNEW_DRAFT_R5.md

# dangling section refs
grep -c '^## [0-9]' SPEC.md                                        # 0
rg -no "SPEC §[0-9][0-9.]*" crates/ xtask/ app/src-tauri/src | wc -l   # 602
rg -no "SPEC §[0-9][0-9.]*" HYLLA.md docs/*.md | wc -l                 # 74
rg -no "SPEC §[0-9][0-9.]*" HYLLA.md                                   # 11 sites

# staleness vs rulings
grep -n '^## DL-2[2-9][0-9]' docs/MVP_DECISIONS_LOG.md   # DL-220..DL-238
grep -o 'DL-[0-9]\{3\}' SPEC.md | sort -u                # highest = DL-226
rg -n "SPECNEW|SPEC.md" docs/HANDOFF.md
# read docs/MVP_DECISIONS_LOG.md:8040-8079 (DL-234) and docs/HANDOFF.md:75-102

# wired/orphaned
rg -n "search_weighted" crates/ app/src-tauri/src --type rust    # 1 caller outside hylla-search
rg -n "\.search\(" crates/hylla-fe-api/src/api.rs                # :614 :921 — unblended
rg -n "apply_token_budget" crates/                               # def + 3 own tests + re-export only
rg -n "seven_variants" crates/hylla-workflow/src/def.rs          # :535 still executes
rg -n "ChatModel" crates/ --type rust -l
rg -n "4952|HYLLA_FE_API_ADDR" crates/hylla-fe-api/src/ app/src/lib/hylla/*.ts

# primary source
WebFetch https://www.w3.org/TR/skos-reference/   # W3C Recommendation 18 August 2009, retrieved 2026-08-26
```

## Self-audit

| Claim | Backing call | Status |
|---|---|---|
| SPEC = 770 lines, 155 INV, 39 DES, 86 GATE-OWED, 10 `*S:*` | `wc -l`, five `grep -c` | VERIFIED |
| All 52 `file:line` citations resolve to the right symbol | `python3 -B chk.py`, full output read | VERIFIED |
| Every INV block carries a `*G:*` | python scan, empty result | VERIFIED |
| Every `INV-nnn` cross-reference resolves to a defined block | `grep -o … \| sort -u \| wc -l` = header count | VERIFIED |
| INV-077 mandates a repealed auto-clean | DL-234 read at `:8040-8079`; HANDOFF read at `:75-102` | VERIFIED (two independent records) |
| SKOS S13 is in §5.4, not §5.3 | WebFetch of the W3C Recommendation, quoted verbatim | REFUTED SPEC's attribution |
| SKOS S1/S10/S14 attributions correct; S13/S14 CONTENT claims correct | same fetch | VERIFIED |
| INV-006 falsifier fires in shipped code | `rg search_weighted` + `rg .search(` on `api.rs` | VERIFIED |
| `apply_token_budget` has zero production callers | `rg -n apply_token_budget crates/`, all hits enumerated | VERIFIED |
| Seven-variant test still executes | `rg -n seven_variants def.rs` → `:535` | VERIFIED |
| 602 code + 74 doc dangling `SPEC §N` refs; SPEC has 0 numbered sections | `rg -no … \| wc -l`, `grep -c '^## [0-9]'` | VERIFIED |
| SPEC supersedes SPECNEW R1..R5 | diff line counts, full R5 diff, header diff, `git log` | VERIFIED (5 independent lines) |
| SPEC lags at DL-226 while the log runs to DL-238 | `grep -n '^## DL-2..'` + `grep -o 'DL-...' SPEC.md` | VERIFIED |
| DES-154 `*S:*` accurate (both constants exist and agree) | `rg 4952` on both languages | VERIFIED |
| DES-103 and DES-120 `*S:*` accurate | `schema.rs:110-111`, `chunk.rs:56,289` in probe output | VERIFIED |
| "No Rust crate implements SBM inference" | **none** | **UNVERIFIED — labelled as such, not asserted** |
| DES-170/DES-171 research claims | **none** | **UNVERIFIED — labelled as such, not asserted** |
| Duplicate-row `HYLLA.md` line ranges | `grep -n '^- \*\*' HYLLA.md`, `grep -n '^## '` | VERIFIED (bullet starts; ranges derived from adjacent starts) |

No claim in this file lacks a backing call except the two rows explicitly labelled UNVERIFIED.
