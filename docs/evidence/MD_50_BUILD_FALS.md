OPUS FALLBACK LENS — Sol/codex exhausted; this is the DL-140 fallback path, not the sanctioned independent family. Unit is `risky:false`, so no DL-140 violation, but the lens is same-family as the builder.

**VERDICT: SURVIVES** · node `MD-50-build-qa-falsification` · 2 MAJOR, 3 MINOR, 1 INFO · outcome NOT recorded by me (brief forbids `docs/` writes) — orchestrator lands it.

## Re-derived, VERIFIED green
- HEAD `f787c2af`; MD-50 work is `5f88abc0`, +11/-8, **only** `crates/hylla-storage/src/error.rs`, comment lines only. `git diff 5f88abc0 HEAD -- <path>` = empty; worktree clean on that path. No behaviour change, no test change, no xtask change. Clause 2/3 non-editing halves hold.
- Link targets re-derived by search, all exist: `traits.rs:1412 pub trait Storage`, `traits.rs:1798 async fn apply`, `lib.rs:17 pub mod traits`; `error.rs:613 WorkingAdvanceUnsupported`, `error.rs:633 ExternalFactsUnsupported`; `error.rs:159 const fn slot` (genuinely private). No documentation deleted — clause 1's refuting observation does not fire.
- Oracle, **forced real run** (`Documenting hylla-storage … 44.30s`), with BOTH lints denied: `cargo rustdoc -p hylla-storage --lib -- -Drustdoc::broken_intra_doc_links -Drustdoc::private_intra_doc_links` → `RUSTDOC_EXIT=0`. Stronger than acceptance demanded; site 1 is genuinely clean, not merely demoted.
- `cargo nextest run -p hylla-storage --no-fail-fast` → **24 tests run, 24 passed, 0 skipped**. `hylla-storage` has no `[features]` and no `tests/` dir.

## Findings

**F1 · MAJOR · VERIFIED · clause defect, not a code defect.** Clause 1's single oracle `-Drustdoc::broken_intra_doc_links` is structurally INSENSITIVE to the private-link site that clause 2 requires be fixed. `private_intra_doc_links` is a **separate warn-by-default lint** (https://doc.rust-lang.org/rustdoc/lints.html), not a member of `broken_intra_doc_links`. Counterexample: leave `[`Self::slot`]` untouched at `error.rs:144` and the named command still exits 0 — one of the three sites is ungraded by the ONE ORACLE, and clause 2's own refuting observation ("a link repaired to a plausible name that does not resolve") cannot fire for a site whose repair removes the link entirely. Owed repair to the acceptance text: the oracle command must carry `-Drustdoc::private_intra_doc_links` as well. The shipped bytes happen to satisfy the stronger form (proven above), so this is unfalsifiable-clause, not broken work.

**F2 · MAJOR · VERIFIED scenario · carried forward.** The repair clause 2 authorised for site 1 CONVERTS a machine-catchable bracketed link into the uncatchable backticked form: `error.rs:144` now reads ``the deliberately private `slot` mapping``. Break it: rename `const fn slot` (`error.rs:159`) to anything. `cargo doc` under BOTH denials, clippy, fmt and nextest all stay green while the public docstring on `ClobberRemedy::ALL` names a function that exists nowhere — precisely the class this droplet's objective names as having no oracle in this repo. The builder flagged this against itself; recording it so it is not lost with the report.

**F3 · MINOR · VERIFIED · shipped artifact.** `crates/hylla-storage/src/error.rs:474` is an orphan rewrap stub introduced by this diff:
```
    /// batch order — a
```
rustfmt does not reflow doc comments, so no tool in the repo will ever fix it. Invisible in rendered HTML, present in the bytes Hylla ingests.

**F4 · MINOR.** `error.rs:144-147` documents our rustdoc tooling decision inside a public docstring — "so it stays unlinkable from public docs" — and the em-dash aside severs "POSITION AGREEMENT against … : an entry whose slot …". HYLLA §8 wants WHY about the code. The privacy WHY is already carried by "a position index is an implementation detail no caller may depend on"; the doc-build clause is the removable half.

**F5 · MINOR · VERIFIED · methodology hazard in the oracle itself.** The acceptance command is CACHED. My first invocation returned `Finished dev profile … in 0.22s` / `DOC_EXIT=0` **without invoking rustdoc at all**. An exit-0 from a fresh `cargo doc` is not evidence about current bytes; only a run printing `Documenting <crate>` is. Any agent citing this oracle, and any §2.1 step wired from it, must show that line.

**F6 · INFO, and it repairs guard 3's admitted gap.** The builder declined to measure the workspace-wide cost of wiring the denial. I measured it at HEAD:
`env CARGO_TARGET_DIR=/private/tmp/hylla-gate RUSTDOCFLAGS=-Drustdoc::broken_intra_doc_links cargo doc --workspace --no-deps` →
**54 `unresolved link` errors across 12 crates** — `hylla-cli, hylla-concept, hylla-deps, hylla-doc, hylla-enrich, hylla-gdd, hylla-harness, hylla-ingest, hylla-mcp, hylla-runtime, hylla-settings, hylla-workflow` — **plus 95 `links to private item` warnings**. Both are LOWER BOUNDS: cargo prints `build failed, waiting for other jobs to finish`, so crates scheduled after the first failures were never documented. The builder's condition ("fix before wiring or the step lands red and gets silenced") is therefore correct and the debt is large, not marginal. Guard 3's "report, do not decide" was honoured — no gate/xtask byte moved.

## Constraints hit (report-only)
Three Bash denials from the planner/QA allowlist: redirect to the scratchpad path; `RUSTDOCFLAGS` with a space-separated value; the bare `rustdoc` binary. The last blocked `rustdoc -W help` as a lint-default oracle — F1 is instead evidenced from the rustdoc book, and empirically from the fact that the pre-repair tree carried the private-link site as a **warning** while the other two were errors. Nothing else was blocked. **No shell-I/O directive reached me this session** — I received no instruction preferring `cat`/`sed -n`/heredoc over the built-ins, and I report that absence explicitly since it rides outside the tool-call stream.

Sources: [rustdoc lints](https://doc.rust-lang.org/rustdoc/lints.html)
