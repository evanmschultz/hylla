# CG-RENAME — `Community` → `ConceptGroup` — durable node table

## Status: **CLOSED-GREEN** — the rename IS shipped (DL-173). Amended 2026-08-09.

> **Shipping SHA UNVERIFIED.** An earlier version of this line cited `46c695f8`; that commit is
> `docs: correct DL-180, the codex config is tracked` — ONE file, `docs/MVP_DECISIONS_LOG.md`, no
> code. The rename itself is verified present in bytes (`hylla-search/src/analytics/concept_group.rs`
> ships `ConceptGroup` / `get_concept_group` / `get_concept_group_bounded`, and the four wire sites
> are converged), but the commit that landed it has not been identified. Re-derive with
> `git log --oneline -S ConceptGroup -- crates/hylla-search` before citing a SHA.

> **Two defects, byte-verified. The inventory itself is SOUND — independently re-derived: all
> arithmetic paths (52+63+16+1=132, 6+3+11+1=21, 141 reconciliation, 156 prod / 128 test), all 8
> must-not baselines, and CG-12 oracle A returning zero. Do not re-audit those.**
>
> **C1 · FORK-2's EVIDENCE IS MIS-CITED.** `:80` says `docs/MVP_BUILD_PLAN.md:228` "records a DATED
> measurement under the name `hylla_community`". Re-executed: `rg 'hylla_community'
> docs/MVP_BUILD_PLAN.md` → **ZERO**, and `:228` is a U4.2 build-plan table row citing
> `community.rs`/`get_community` with no measurement and no date. **The freeze rationale — "rewriting
> a dated measurement falsifies its provenance" — therefore does not apply to that line.** Compounded:
> FORK-2 says "Both stay in MUST-NOT" but `MVP_BUILD_PLAN.md` is absent from the 8-file must-not set,
> and CG-12's (B1)/(B2) oracles are both keyed to exactly 8.
>
> **C2 · `CG-2b` IS ORPHANED FROM THE CONFLUENCE.** `:106` gives it `blocked_by —` and it appears in
> no downstream `blocked_by`: CG-9's confluence lists `CG-2,3,4,5,6,7b,8` and omits it. Its 2
> production lines are gated by no confluence and no oracle.

Unit (A), the RENAME ONLY. Plan-close artifact (CASCADE_METHODOLOGY §12).
**Line numbers are HINTS — RE-DERIVE.**

## Governing rulings
- **DL-173 (dev, 2026-08-09)** — `ConceptGroup` RATIFIED. `SPEC.md:1237-1239` recorded it as the
  standing proposal; the §4.20.3 research completed 2026-08-05 and did not displace it, so only
  ratification remained. **Clean break, NO aliases** (DL-45 precedent).
- **Unit (B), genuine topological detection, IS NOT IN SCOPE.** The name `community` stays RESERVED
  for it (`SPEC.md:1241`) — which is precisely WHY this aggregate must vacate the name. **Demo C
  requires (B), not this rename.**
- `concept` is KEPT (`SPEC.md:1242`, §4.20.2).

**WHY (state it in every rewritten rustdoc, `SPEC.md:1230-1234`):** in network science a community is
a vertex subset more densely connected internally than externally, and detection is TOPOLOGY-ONLY.
Hylla's aggregate is the opposite — membership decided by embeddings prefilter + LLM pairwise verdict
over grounded summaries, and members may share NO edges at all. Two objects wearing one name.

## PREMISE CHECK — verified NEGATIVE, and it is load-bearing
At CG-0 baseline, `rg 'Louvain|Leiden|modularity|Infomap|stochastic.block' crates/ app/src/ xtask/`
returned **ZERO**. Every match lived in PROSE under `docs/` and `SPEC.md`.

**⚠ THIS COMMAND IS NOW SELF-POISONING — do not re-run it as written (CG-12 F3).** CG-2's mandated
rustdoc rewrite put those very words into `crates/hylla-search/src/analytics/concept_group.rs:21-22`
as DISCLAIMING PROSE ("no Louvain/Leiden/modularity/Infomap/SBM code exists"), so the command now
returns exit 0 with 2 hits and would trip a STOP on the unit's own documentation.

**The premise is about IMPLEMENTATION, never the token.** Any re-check needs a prose discriminator —
e.g. exclude comment lines, or grep for call/definition syntax rather than bare names. Verified still
true 2026-08-09 by CG-12: the only hits under `crates/` are those two prose lines.

## INVENTORY — RE-DERIVED, and it CORRECTS the recorded figure
**132 renameable lines / ~162 token substitutions / 21 files + 1 file rename.**

The recorded "≈141 identifier sites" reconciles as `52 + 63 + 13 + 1 + 12 docs = 141` — i.e. **it
FOLDED ~12 DOC hits into the identifier count**, and its FE/TS figure was LOW BY 3 (actual 16, not
13). Corrected split: **132 code+packaging+FE identifier lines**, separately **~12 doc lines** of
which only 8 need editing (CG-9).

| surface | lines | prod | test |
|---|---|---|---|
| Rust core (6 files) | 52 | 32 | 20 |
| MCP (3 files) | 63 | 27 | 36 |
| FE/TS (11 files) | 16 | 8 | 8 |
| packaging (1 file) | 1 | 1 | 0 |
| CLI · Tauri `src` | 0 | — | — |

## SUBSTITUTION TABLE — one table, every child shares it
`Community`→`ConceptGroup` · `get_community`→`get_concept_group` ·
`get_community_bounded`→`get_concept_group_bounded` · `community.rs`→`concept_group.rs` ·
wire `hylla_community`→`hylla_concept_group` · `communities:`→`concept_groups:` ·
`include_communities`→`include_concept_groups` ·
`CommunityParams/Dto/Output`→`ConceptGroup*` · `hylla_community_tool`→`hylla_concept_group_tool` ·
`run_community`→`run_concept_group` · test helpers `community_params`/`community_server`→
`concept_group_params`/`concept_group_server`.
**NO aliases, NO `#[serde(alias)]`, NO `#[serde(rename)]` preserving the old key, NO TS type alias,
NO `pub use … as Community`, NO deprecation shim.** Any of these is an automatic FAIL — they are
exactly what "clean break" forbids.

## MUST NOT BE RENAMED — pinned baseline, becomes the CG-12 oracle
`spike/generateGraph.ts` 19 · `spike/GraphSpike.tsx` 7 · `features/graph/sigmaSettings.ts` 2 ·
`settings/sections/ModelsSection.tsx` 1 (`mlx-community/…` HF org) · `README.md` 1 ·
`docs/PLATFORM_VISION.md` 2 (**PROTECTED**) · `docs/DEFERRED.md` 4 · `docs/archive/BAKEOFF.md` 5.
Correct network-science usage, an org name, and open-source/user prose. graphify's own
`get_community` is a DIFFERENT PRODUCT, entirely out of scope. **An over-broad `sed` is the obvious
failure mode; this baseline exists to catch it.**

`sigmaSettings.ts` was NOT in the original must-not set — added by the planner's re-derivation.

## ORCH FORK RULINGS (2026-08-09)

- **FORK-1 — function naming: MECHANICAL SINGULAR.** `get_concept_group`,
  `get_concept_group_bounded`. The ratification covered the TYPE; pluralizing the list-returning fns
  would be a SECOND naming change beyond ratified scope, and the existing `get_community` is already
  singular-returning-`Vec`, so singular is the behaviour-neutral substitution. The plural question is
  a legitimate separate cleanup — recorded, not bundled. Fields `concept_groups` /
  `include_concept_groups` are forced plural by the existing plural and are not part of this fork.
- **FORK-2 — historical evidence records: FREEZE.** `docs/archive/BAKEOFF.md:96,104` and
  `docs/MVP_BUILD_PLAN.md:228` record a DATED measurement under the name `hylla_community`.
  **Rewriting a dated measurement falsifies its provenance** (§1 comms/metrics rigor: record method
  and data for every published metric). Freeze the recorded text; APPEND a one-line
  "renamed 2026-08-09 → `hylla_concept_group`" note. Both stay in MUST-NOT.
- **FORK-3 — GDD ∩ `hylla-mcp/{registry.rs,lib.rs}` collision: EDGE DROPPED.** The GDD registry unit
  is NOT scheduled in this wave, so **CG-5 depends only on CG-4.** If GDD is later scheduled while
  CG-5 is open, the edge is REINSTATED — U5 requires registry↔router bidirectional parity and the
  `lib.rs:793` test enumerates the COMPLETE tool set, so they must not interleave.
- **FORK-4 — CG-4's 5 symbols: SINGLE DROPLET, justification stands.** 3 rmcp-derived param/output
  types + 2 methods in ONE file, all coupled by the `#[tool]` macro expansion; any partial rename
  fails to compile and no alias is legal. The alternative split leaves CG-4a with **NO compile
  oracle**, degrading its acceptance to a grep — strictly worse. Plan-QA should attack this call
  directly rather than treat it as an omission.

## ORDERING
Per-crate topological order, so every child has an individually-GREEN compile oracle.
`cargo check --workspace` is **RED between CG-2 and CG-3/CG-4 — unavoidable and CORRECT**, since
aliases are forbidden. The orchestrator holds the commit until the confluence is green (§6, git is
orchestrator-only; builders never commit).

## NODES
| id | struct | kind | blocked_by | sym | prod/test churn | files | RISKY |
|---|---|---|---|---|---|---|---|
| CG-0 | droplet | probe | — | 0 | 0 / 0 | 0 (writes 1 artifact) | no |
| CG-1 | droplet | build | CG-0 | 0 | 0 / 0 | 1 rename | no — **ORCH-OWNED** |
| CG-2 | droplet | build | CG-1 | 3 | ~46 / ~34 | 3 | yes |
| CG-2b | droplet | build | — | 0 | 2 / 0 | 1 | no |
| CG-3 | droplet | build | CG-2 | 3 | ~28 / ~6 | 2 | **yes** |
| CG-4 | droplet | build | CG-2 | **5** | ~52 / ~68 | 1 | **yes** |
| CG-5 | droplet | build | CG-4 | 1 | ~10 / ~4 | 2 | yes |
| CG-6 | droplet | build | CG-5 | 0 | 2 / 0 | 1 | no |
| CG-7a | droplet | build | CG-3 | 3 | ~10 / 0 | 1 | **yes** |
| CG-7b | droplet | build | CG-7a | 0 | ~6 / 0 | 3 | no |
| CG-8 | droplet | build | CG-3, CG-4, CG-5, CG-7b | 0 | 0 / ~16 | 6 (test-only) | yes |
| CG-9 | confluence | build | CG-2,3,4,5,6,7b,8 | 0 | 0 prod / ~30 doc | 8 docs | no — **ORCH-OWNED** |
| CG-10 | droplet | qa-proof | CG-9 | 0 | 0 | 0 | — |
| CG-11 | droplet | qa-falsification (**Sol HIGH**) | CG-9 | 0 | 0 | 0 | — |
| CG-12 | droplet | audit | CG-10, CG-11 | 0 | 0 | 0 | — |

Blocker graph acyclic. Every child ≤3 prod files. Totals ~156 prod / ~128 test churn.

**CG-1 and CG-9 are ORCH-OWNED and NOT delegable:** `git mv` is orchestrator-only git (§6), and
`HYLLA.md`/`HANDOFF`/`SPEC`/`MVP_DECISIONS_LOG` are orchestrator-only writes (§5) — which are
themselves subject to the same adversarial QA as a builder diff.

## ACCEPTANCE HIGHLIGHTS (full text in the planner record)
- **CG-2** — rustdoc is **REWRITTEN, not token-swapped**. `concept_group.rs:1-11` currently asserts
  the aggregate "IS a `concept.Concept` node … plus every node with an `expresses` edge"; the
  replacement states membership-by-`expresses` and must NOT claim topological semantics.
- **CG-3 / CG-7a** — the serde field names ARE the wire. A test asserts the SERIALIZED key is exactly
  `include_concept_groups` / `concept_groups`, and CG-7a's TS field names must be byte-identical to
  CG-3's serde keys.
- **CG-4** — the four AC4 authority tests (`branch_a_cannot_see_branch_b`,
  `pin_n_cannot_see_n_plus_1`, `working_row_never_surfaces`,
  `partial_authority_is_authority_missing_before_storage`) must still exist under renamed names and
  still PASS. **A renamed-away authority test is a FAIL, not a pass.**
- **CG-5** — the U5 oracle `combined_router_lists_every_tool_this_unit_ships` (`lib.rs:793`) must
  assert `hylla_concept_group` PRESENT and `hylla_community` ABSENT. Assert on the GENERATED tool-doc
  string (§1.1.26), not on the source.
- **CG-6** — if the lagom loader silently ignores an unknown tool key, a stale key is a silent
  authority hole. **That is a FINDING to report, not to fix here.**
- **CG-8** — Playwright against a **LIVE devserver backend**, URL supplied by orch. A binding-less
  Vite run is a silent false-PASS and is NOT evidence (§9). Verdict requires recorded output.
- **CG-9** — HANDOFF §2 must keep unit (B) explicitly BLOCKED. Do not let the rename's completion
  read as parity achieved.
- **CG-12 — TWO oracles, BOTH required.** (A) zero survivors:
  `rg -n -i communit crates/ packaging/ app/src/ app/tests/ -g '!**/spike/**' -g
  '!**/sigmaSettings.ts' -g '!**/ModelsSection.tsx'` → ZERO.
  (B1) `git diff --name-only <CG-0-base>..HEAD` contains NONE of the 8 must-not files, AND
  (B2) their `rg -c -i communit` counts equal the CG-0 baseline exactly.
  **B1 alone is insufficient** (a file could be reverted); **B2 alone is insufficient** (a same-count
  edit is possible).
  Also: `graphify update .` after commit, and verify the delta reflects the FILE RENAME rather than
  an under-reported deletion (§11 — graphify incremental extraction under-reports deletions).
