VERDICT: **SUPPORTED (pass), graded per finding — 0 BLOCKING · 2 MAJOR · 5 MINOR.** Terminal round. No file written (brief forbids `docs/` writes incl. `node.py`); report is text only.

GRAPHIFY: `graph_stats` 20079 nodes / 51971 edges / 818 communities.

## Executed (pasted)
```
cargo nextest run --manifest-path crates/hylla-llm/Cargo.toml -E 'test(prompts)'
Starting 19 tests across 2 binaries (58 tests skipped)   ... Summary 19 tests run: 19 passed, 58 skipped
cargo test --doc --manifest-path crates/hylla-llm/Cargo.toml
crates/hylla-llm/src/prompts/mod.rs - prompts::lookup (line 396) ... ok
crates/hylla-llm/src/prompts/mod.rs - prompts::lookup (line 382) - compile fail ... ok
```
Filter selects 19, non-zero — not a zero-selection false pass.

## VERIFIED at bytes (round-1 disputes settled)
- Clause 3 UNCONSTRUCTIBLE is GENUINE. `lookup` match `crates/hylla-llm/src/prompts/mod.rs:401-485` has **no wildcard** (only `_` arms are at `:125` `from_bage_kind`, `:508` test helper, `:713/:745` scanner). New variant → E0004. R1-proof's doubt does not stand.
- Clause 4 guard genuinely RANGES: `mod.rs:589-601` population is `PromptKind::all()`, asserted `== PromptKind::all().count()`; blind spot stated in code `:585-588`. Tier-2 guard, honestly labelled.
- Clause 5 SATISFIED: `crates/hylla-config/src/prompts.rs:71-72` (`code.Package`,`code.Project`), `:79-83` (`book.Doc/Chapter/Section/Chunk/Page`). R1-falsification BLOCKING "taxonomy owned by no droplet" is CLOSED by PG-B6a.
- PG-B6 supersession rationale TRUE: `crates/hylla-config/Cargo.toml` declares zero `hylla-*` deps; `crates/hylla-ingest/Cargo.toml:20,38` declares both. PG-B6c/PG-B5a2 hosting is correct, no manifest edit owed.
- **PG-B7 keystone premise TRUE and OWNED**: `mod.rs:316` `derive(... Copy ...)`, `:323 pub body: &'static str`, `:325 prompt_version: &'static str`; external literals `crates/hylla-concept/src/analogy/verdict.rs:218,235`; `render.rs:38` doctest reads `.body`; consumer `crates/hylla-mcp/src/tools/concepts.rs:860`; SPEC INV-074 `SPEC.md:206` + formatter `crates/hylla-concept/src/handlers/link.rs:159` back clause 4. DL-297's non-compiling shape IS accounted for.
- Blocker graph: every id (`PG-SEAL`, `PG-H1`, B1–B7, B4a/b/c, B5a1/2/3, B5b/c, B6a/b/c) resolves; acyclic; no orphans.

## MAJOR
1. **Same-file siblings with no serializer.** `PG-B5a3` and `PG-B7` are both `pending` and both list `crates/hylla-llm/src/prompts/mod.rs` as their sole/first path; neither appears in the other's `blocked_by` (B5a3 ← B4b,B6b,B4c; B7 ← B4,PG-H1,B6b,B4a,B4b,B4c). OWED: add `PG-B5a3` (or `PG-B7`) to the other's `blocked_by`.
2. **Parent clause 1's "distinct" is an unranged universal.** Distinctness instruments are `mod.rs:954-976` (`Code(_)` pairwise only) and `mod.rs:903-931` (paper×book cross product only). Nothing compares a code body to a document body, or either to `EmbedInput`/`AnalogyJudge`/concept kinds. The clause's STATED LIMIT covers only the emitted-vs-admitted axis, not distinctness — so per METHODOLOGY §2.9 the "distinct" half cannot be graded SUPPORTED as written. Cheap closure: one pairwise loop over `PromptKind::all()`.

## MINOR
3. `PG-B.json:13-18` — `paths: ["crates/hylla-config/src/prompts.rs"]` with `crates: ["hylla-llm"]`; the drop's real surface is hylla-llm + hylla-config + hylla-ingest + hylla-concept. Internally inconsistent parent record.
4. `PG-B7` is `risky: true` with `context_blocks: []`, `unknowns: []`, `seams: []` — the same shape R1-falsification graded BLOCKING on PG-B5. Also `sizing.prod_files: 1` against three declared paths.
5. `PG-B7` validation_plan: "Orchestrator pre-derived that neither reads a FIELD" is FALSE — `verdict.rs:204` reads `self.template.prompt_version`, and `:218/:235` construct `Template` by struct literal. The attached "if either breaks, report BLOCKED" instruction contradicts `verdict.rs` being in `paths`; expected in-scope breakage would be mis-reported as BLOCKED.
6. Carried MINORs still open at HEAD: `mod.rs:341` says "nineteen bodies" vs `REGISTERED = 26` (`mod.rs:499`); `mod.rs:502-503` docstring still says the pairing is by level NAME while `mod.rs:903-931` pairs the full cross product (the exact false-mechanism docstring PG-B3 round 1 was refuted over).
7. `PG-B7` clause 1 (owned runtime `String` body) + FALSIFIER 2 (a pub ctor taking body and version *independently* must be caught) + clause 4 (version not derived from body) admit only one shape — a constructor taking ONE argument carrying both — which is never stated. Satisfiable, but a builder can read it as contradictory and BLOCK.

## SUSPECTED, not asserted (live cascade)
`PG-B5a1` is `pending`/`outcome: null`/zero comments with no twin records, while its deliverable is committed (`f77f455f feat(config): declare a namespace fallback so the raw-kind map is total`; fallback at `crates/hylla-config/src/prompts.rs:73`, docstring `:43-57`, test `:394`). `PG-B4b`/`PG-B4c` are the same shape but demonstrably mid-grading (`PG-B4b-build-qa-falsification.json` landed 07:57:56Z, proof pending), so I do NOT claim staleness — only that PG-B5a1 has no in-flight grading artifact and its three successors (B5a2, B5b, B5c) read as blocked until it lands.

## Process
- No shell-I/O / `cat`-`sed`-heredoc system-reminder was received this session; nothing to refuse.
- One self-caught invalid search: I issued `rg -rn "Template" …` (`-r` consumed `n` as a replacement). Its zero result is VOID and was discarded; re-run correctly as `rg -n`, which found the hylla-mcp consumer.
- Doctest tier RUN (nextest skips it); no mutation performed — settling finding 2 needs no mutation (source read suffices); settling PG-B7 finding 7 would need a builder, named not attempted.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/PG-B.json`, `PG-B7.json`, `PG-B5a3.json`, `PG-B5a1.json`; `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-llm/src/prompts/mod.rs`; `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-config/src/prompts.rs`; `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-concept/src/analogy/verdict.rs`.

---

I'll start with graphify, then read the records.