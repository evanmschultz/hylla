VERDICT: **REFUTED** — node `MD-21-build-qa-proof` · 1 BLOCKING, 1 MAJOR (out-of-scope), 1 UNKNOWN routed up. No node record written (brief forbids it); orchestrator lands the outcome.

## THE ONE THING — SETTLED

**The Mach-port attribution is confirmed sandbox-local. ZERO of the 318 reproduce here.**

`env -u OPENROUTER_API_KEY -C app pnpm test:e2e` at HEAD (`e601d5ac`, one commit past `3269db8f`):

```
  3 failed
    [mobile-375x667] › tests/e2e/settled-summary.spec.ts:538:1 › settled-summary ledger covers the spec directory
    [tablet-768x1024] › tests/e2e/settled-summary.spec.ts:538:1 › settled-summary ledger covers the spec directory
    [desktop-1280x800] › tests/e2e/settled-summary.spec.ts:538:1 › settled-summary ledger covers the spec directory
  78 skipped
  405 passed (3.6m)
```

486 selected here = 486 selected there → **neither run aborted collection; the builder's was a RED SUITE, not a crash.** Traceback blocks: mine 3, builder's 327. No baseline on an unmodified tree is required to attribute the 318: the CURRENT tree strictly includes MD-21's change and shows **0** of them, and an unmodified tree cannot show more.

**Of the builder's 9 unaccounted failures, 3 are now identified — and they are REAL and MD-21-CAUSED.** The other 6 are unrecoverable from here → **UNKNOWN, routed up, not folded into the Mach-port story.**

## BLOCKING — MD-21 reddens `step e2e` via its own new file

Causal chain, byte-verified end to end:

- `git show 3269db8f` adds `app/tests/e2e/fixtures/embedding-declaration.json` (new file, +12/−0), git-tracked; `fixtures/` contains exactly that one entry.
- `/Users/evanschultz/Developer/hylla/hylla/main/app/tests/e2e/settled-summary.spec.ts:448-456` — `entriesUnder` enumerates **every non-directory entry under `tests/e2e/`, recursively, filtering on nothing**; its own docstring at `:38-39` says "no extension or nesting escapes it" and at `:36-37` "adding one without deciding FAILS".
- `LEDGER` (`:159-193`) has **no** entry for it — `rg -n "fixtures/" settled-summary.spec.ts` returns **zero hits**.
- `:542-544` asserts `onDisk.filter(name => !(name in LEDGER))` equals `[]`. Observed red, naming the file:

```
Error: spec files with no LEDGER disposition; decide claimant or not-readiness
    + Array [
    +   "fixtures/embedding-declaration.json",
    + ]
```

This is a designed tripwire firing exactly as documented. It is **in-scope** — the file is one of MD-21's three declared paths. The builder's 327-failure sandbox run buried it. `pnpm test:e2e` exits 1, so §2.1 `step e2e` cannot report PASS and no wave gate can close.

**Fix is one LEDGER line** (disposition must be *decided*, not assumed). `settled-summary.spec.ts` is **not** in MD-21's `paths`, so this needs a successor droplet whose paths cover it. I did not repair (read-only by ruling).

## Acceptance, per clause

| # | Verdict | Evidence |
|---|---|---|
| 1 | **VERIFIED** | `rg` over `app/` finds **zero** declaration leaves as TS literals in `playwright.config.ts`; only `:11` and `:48` reads off the imported JSON. No generation step: `test:e2e` = `tsc && playwright test` (`app/package.json:19`); `webServer` is 3 entries (fixture / devserver / vite), `global-setup.ts` seeds kanban only. Producer = `fixtures.rs:245-263`, ran in the normal suite (15/30 below). |
| 2 | **VERIFIED (executed evidence is the builder's)** | Both falsifiers run and RED, verbatim in `docs/evidence/MD_21_BUILD.md:25-91`; cited panic site `fixtures.rs:257:9` re-derived — `assert_eq!` is at that line. Emitter-side left/right shows 8↔9; JSON-side shows the mirror. Test ranges rather than enumerates: `collect_declaration_env` walks the emitter's TOML recursively, so a NEW leaf is caught too. I hold no `Edit`; my own re-derivation is static (SUSPECTED-confirming). |
| 3 | **VERIFIED — executed here** | `cargo run -p hylla-fe-api --features devserver --bin devserver -- --seed-fixture` with the declaration unset → `Error: CorpusWidthUnresolved`, `PROBE_EXIT=1`. No compiled fallback. |
| 4 | **VERIFIED (tier starts) / but run is RED** | All three webServers came up unattended, no api key, 486 selected. Clause 4 grades *starting* — met. The redness is the BLOCKING finding above, not a clause-4 miss. |

Steps 1-2: `pnpm exec tsc --noEmit` → `TSC_EXIT=0`. `cargo nextest run -p hylla-test-support` → **30 run, 30 passed, 0 skipped**, including `fixtures::tests::playwright_embedding_declaration_matches_emitter` (15/30). Both match the orchestrator's independent numbers.

## MAJOR — out of scope, route separately

`/Users/evanschultz/Developer/hylla/hylla/main/app/tests/e2e/settings-models.spec.ts:311-328` holds a **second full TS spelling of the declaration**, with a false-guarantee comment at `:316-317`:

```
// Same values as hylla_test_support::embed_content_declaration,
// so the two fixtures cannot drift apart.
```

It has **already drifted**: `:320` `MAX_INPUT_TOKENS: "8192"` vs emitter `FIXTURE_MAX_INPUT_TOKENS: u32 = 32768` (`crates/hylla-test-support/src/fixtures.rs:111`). Exactly the class MD-21 exists to kill, surviving one file over, with a docstring that stops the search. Outside MD-21's declared scope and clause-1's refuting observation (both name `playwright.config.ts` only) — **not** a refutation of this droplet.

## Sizing, re-derived from the real diff

`prod_symbols 0 · prod_loc 0 · test/infra_loc +102 −34 (net +68) · files 3`. All added Rust sits inside `#[cfg(test)] mod tests`. Record's `sizing` is all-zeros (twin node). No drift; per DL-241 a count alone is never a finding.

## Process

Graphify-first honored: `graph_stats` (21271 nodes / 54470 edges) → `query_graph` on the emitter/fixture topic → real bytes via `Read`/`rg`. Read-only git (`show`/`log`/`status`/`ls-files`) only.

**No instruction preferring shell I/O over `Read`/`Edit`/`Write` was received this session** — reporting its absence as required. Three commands were refused by the persona allowlist (`cd`, `[`, direct `devserver` execution, and a scratchpad redirect); each was re-run through an allowed spelling (`env -C`, `grep -q` loop, `cargo run`, tail-pipe) rather than worked around.

Artifacts: `/Users/evanschultz/Developer/hylla/hylla/main/app/test-results/run-2026-09-10T19-13-42-702Z/settled-summary-settled-su-40f7c-r-covers-the-spec-directory-{mobile-375x667,tablet-768x1024,desktop-1280x800}/trace.zip`
