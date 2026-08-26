# R5 — SPECNEW drafts, DEFERRED.md, DEPENDENCIES.md

> Researched by `cas_research`, transcribed by the orchestrator — that persona holds no
> `Write`/`Edit`. Misrouted dispatch, orchestrator's error. Research is the agent's.

## Counts

| area | rows | verdicts | dispositions |
|---|---|---|---|
| SPECNEW R1–R5 | 5 | DUPLICATE 1 (R5) · STALE 4 (R1–R4) | **DELETE 5** |
| DEFERRED.md | 45 AF (+ ~15 non-AF resolved rows still present) | KEEP-deferred 36 · STALE 5 · DUPLICATE 1 · CONTRADICTED 1 · trigger-fired 1 · UNVERIFIED 1 | KEEP 36 · DELETE 2 · FIX 4 · CONSOLIDATE 2 · ASK 1 |
| DEPENDENCIES.md | ~60 pin rows | accurate 22 verified against `Cargo.lock` · STALE 2 · ORPHANED 4 (not deps at all) · missing-required-fields ~55 | KEEP 22 · FIX 6 · ASK 1 |

**Count correction to the dispatch:** DEFERRED.md holds **45** AF entries (40 numbered `AF1`–`AF40`
plus 5 named `AF-*`), not 30.

## SPECNEW: DELETE all five — settled, two independent lenses agree

**Strongest single evidence.** `git show --stat 58d612b4` (2026-08-11, *"docs: install the rebuilt
SPEC (154 invariants, DL-226 gates)"*) touched exactly two files: `SPEC.md | 3400 +++---` and
`docs/evidence/SPECNEW_DRAFT_R5.md | 760 +++`. Line-set comparison: **757 of R5's 760 lines are
byte-identical to `SPEC.md`** (`comm -12` = 757; R5-unique 3; SPEC-unique 13).

Supporting:
- All five open `# SPEC.md — normative detail` → five ROUNDS of ONE document. Adjacent-round churn
  decays monotonically: R1→R2 126 changed lines, R2→R3 51, R3→R4 77, R4→R5 40. R1 already shares
  627 lines with today's SPEC.
- **A ruling governs this and it completed:** `docs/MVP_DECISIONS_LOG.md:7532` — "DL-220 · SPEC.md is
  REBUILT, not repaired, and is SELF-LIQUIDATING (dev-ruled 2026-08-10)"; `:7541` "**REPAIR IS
  FORBIDDEN — REBUILD.**" DL-225 (`:7663`) and DL-226 (`:7692`) are the amendments visible in the
  R4→R5 and R5→SPEC deltas. The drafts are that rebuild's intermediate rounds.
- **Supersession runs SPEC → drafts.** SPEC is 13 lines ahead of R5 via two later commits:
  `7fd04384` folds seven orphaned enrichment clauses; `1c1e7611` folds the pinned FE endpoint and
  corrects two refuted counts.
- **Nothing points at them.** `rg -l SPECNEW` outside `graphify-out/` returns only the four Sol
  falsification JSONL evidence files and this consolidation itself. ZERO references from HANDOFF,
  MVP_EXECUTION_PLAN, HYLLA.md, SPEC.md, or any crate.
- **Keeping R5 is actively hazardous** — a 757/760-line duplicate of the live normative authority,
  titled `# SPEC.md`, sitting in `docs/evidence/`. An agent grepping for an `INV-nnn` gets two hits
  and no signal which is normative.

Git holds all five losslessly. One judgment call for the developer: the four
`SPEC*_SOL_FALSIFICATION.jsonl` verdicts cite the drafts by round name; deleting the drafts orphans
those citations. R5's read: delete the drafts, keep the verdicts — recoverable from git.

*(Independent corroboration: R2, working only on SPEC.md, reached the same conclusion by a different
route — diff-lines against current SPEC decay R1=218 → R2=136 → R3=117 → R4=56 → R5=16, and the
R5→SPEC delta is four hunks, all SPEC-side additions.)*

## DEFERRED.md — 9 of 45 are no longer genuinely deferred

| id | state | evidence |
|---|---|---|
| AF32 | RESOLVED, already titled so | `:428` |
| AF21 | RESOLVED-unmarked — the finding was REFUTED | `:241` "sol MAJOR-1 REFUTED — secondary note only"; `:247` duplicates AF7(f) |
| AF-INMEM-WORKINGBAND | not a deferral — ratified design | `:287-289` "deliberately NOT done … NOT a drift hole" |
| AF-PROMOTE-ROLLBACK | not a deferral — conditional | `:295-299` "structurally unreachable … Build only if such a seam is added" |
| AF-UNMAPPEDHEAD-OBJECT-RESIDUE | half shipped | `:356` "the INDEX-residue half is now CLOSED" |
| AF35 | half shipped | `:488-493` "CS1 A-E2 resolves … not fully closed" |
| AF1 | SARIF arm SHIPPED, row still says "static-read only" | `crates/hylla-findings/fuzz/fuzz_targets/sarif_parse.rs` exists |
| **AF3** | **re-open trigger FIRED → ASK** | blocker was "cargo-bloat not installed"; `which cargo-bloat` → `/Users/evanschultz/.cargo/bin/cargo-bloat`. No snapshot taken; `rg cargo-bloat xtask/src/` = 0 |
| **AF33** | **CONTRADICTED by code** | claims FE3b graph/scale/search "do not depend on this deferred cleanup"; `rg -l allowCors app/tests` returns `graph-data.spec.ts` AND `graph-canvas.spec.ts` alongside the seven listed |

Plus **~15 non-AF rows already marked RESOLVED yet still occupying the ledger**, against its own HARD
RULE at `:4` ("Remove only when shipped or dev-killed"): OQ1, OQ3–OQ8, CI1, CI2, HK1, HK5, HK8, WG9,
the BC1 note at `:81`, and RM22's shipped half.

Citation drift to FIX on still-live rows: AF5 (`hylla-cli/src/cmd/ingest.rs:216,230` → actual single
site `:612`; `hylla-mcp/src/tools/ingest.rs` → `:675`), AF17 (`lib.rs:393` → `:902`).
AF18 re-verified LIVE and correct: `INGEST_OWNED_OUTBOUND_KINDS` at
`crates/hylla-storage-libsql/src/apply.rs:1764`, mirror at
`crates/hylla-test-support/tests/self_test.rs:585`, `rg owner_surface crates/` = 0.

## DEPENDENCIES.md — the finding is that there are no dated triggers at all

**Zero dated re-evaluation triggers exist**, so none can have passed. Only TWO triggers exist in 250
lines and both are event-based: `:73` lopdf ("any pdfium-render major bump, or any new
`PdfGateError` variant") and `:198` lagom-config ("any `lagom-core` tag bump"). `grep -c -i trigger`
= 7, but five of those are the audit's own prose about the gap. HYLLA.md §2 requires "a dated or
event-based re-evaluation trigger" per recorded pin; **~55 of ~60 rows carry neither.**

**`focaccia` claim in HYLLA.md §10 — VERIFIED, but it is not singular.** `:228` lists focaccia 2.0.0
in the LEDGER GAP table; `:204` "no pin rationale, no advisory sweep, no verification date, no
re-evaluation trigger. **None has been live-fetched.**"; `:233` "there is no recorded trigger to
force re-verification." Pin confirmed at `crates/hylla-settings/Cargo.toml:22` and `Cargo.lock`.
**All 16 LEDGER GAP rows are in the identical state** — §10's wording is accurate but reads as if
focaccia were alone.

**Drifted rows:**
1. **`rustc` toolchain `:12` is STALE.** Says pin 1.97.0 and notes "Homebrew rustc 1.97.1 shadows
   rustup stable 1.97.0". Actual: `rustc 1.98.0 (88d9e12ae 2026-08-18) (Homebrew)`. Both the version
   and the shadow note are wrong.
2. **Four "Storage + search" rows are NOT dependencies** and carry no marker: `tantivy 0.26.1`,
   `usearch 2.25.3`, `hnsw_rs 0.3.4`, `turso 0.6.1` — all ABSENT from `Cargo.lock`. `turso`/`limbo`
   carry hedging prose; the other three read as live pins.

**Accurate, spot-verified against `Cargo.lock`:** tokio 1.52.3 · serde 1.0.228 · serde_json 1.0.150 ·
thiserror 2.0.18 · anyhow 1.0.103 · clap 4.6.1 · tracing 0.1.44 · reqwest 0.13.4 · sha2 0.11.0 ·
xxhash-rust 0.8.16 · ignore 0.4.27 · csv 1.4.0 · toml 1.1.2 · camino 1.2.4 · insta 1.48.0 ·
libsql 0.9.30 · pdfium-render 0.9.2 · lopdf 0.44.0 · rmcp 2.1.0 · gix 0.85.0 · tiktoken-rs 0.12.0 ·
rquickjs 0.12.1 · bage `v0.8.4` · libc 0.2.186 · unicode-normalization 0.1.25 · focaccia 2.0.0 ·
libfuzzer-sys `=0.4.13`. The audit's own derivation at `:208-209` (40 entries; 5 per-crate
non-workspace non-path; 45 total direct) re-derived and **correct**.

## Unsettled

1. **AF13 — UNVERIFIED.** Its cited S3a GraphCheck loaders are not in `crates/hylla-checks/src/`
   (`graphcheck.rs, lib.rs, sarif_ingest.rs, tier2_pairing.rs, topology.rs`; `rg snapshot` there = 0).
   Whether the snapshot-pin hole is still live needs a re-derive of where the loaders actually live.
   Absence was NOT claimed — per §11.2 that would need an accept-vs-control probe.
2. **36 AF rows were not individually re-verified against code** — reported KEEP on the ledger's own
   text, not on independent evidence. Verified: the 9 above plus AF5/AF12/AF17/AF18/AF19/AF30.
3. **AF3 needs a ruling** — its blocker has fired. Take the snapshot now, or restate the blocker?
4. **SPECNEW/QA-verdict pairing needs a ruling** — delete the four Sol JSONL verdicts alongside the
   drafts, or keep them orphaned?

## SELF-AUDIT NOTE FROM THE RESEARCHER

One measurement was discarded and re-derived: a first `diff … | grep -c '^[<>]'` returned 16 for
R5↔SPEC, and a second rendering suggested 341/331 — both artifacts of the harness's diff renderer.
Re-derived with `git diff --no-index --numstat` (13/3) and `comm` (757 common); only those are
reported.
