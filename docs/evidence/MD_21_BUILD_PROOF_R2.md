VERDICT: **SUPPORTED** · node `MD-21-build-qa-proof-r2` · 0 BLOCKING · 3 MAJOR · 2 MINOR
Not recorded by me (brief forbids `docs/` writes incl. `node.py`) — orchestrator lands the outcome.

## Q1 — is `not-readiness` the CORRECT disposition, not merely a passing one? **YES. VERIFIED.**

It is the only *honest* value **and** the only *possible* value. Three-way exhaustion against the ledger's own semantics (`app/tests/e2e/settled-summary.spec.ts:115-123`, re-derived):

- **`not-readiness` = "declared to assert none; the tripwire fails it if raw bytes say otherwise."** The artifact is a 10-key env map (`app/tests/e2e/fixtures/embedding-declaration.json:1-12`). `rg -n "renderer|ready"` on it → **exit 1, zero hits**, so `READINESS_CLAIM = /renderer[^\n]{0,40}?ready/` (`:222`) cannot match, and it stays under live enforcement forever. The declaration is TRUE and the tripwire is LOAD-BEARING over it, not exempted.
- **`fixture` is FORBIDDEN, not merely wrong.** `FIXTURES` (`:202`) is the whole permitted set = `["settled-summary.spec.ts"]`, and `the fixture disposition names only the permitted files` (`:558-563`) asserts set equality. `fixture` would have gone RED. It also *exempts from both instruments* (`:104-106`) — strictly weaker.
- **`claimant(n)` is impossible.** `:551-555` requires `matchers >= 1`; the JSON holds zero regex literals, so `readiness bound holds in …` (`:578`) would fail the count.

Corroborating byte, not inference: the failure message at `:544` reads *"decide claimant or not-readiness"* — the spec's own vocabulary already excludes `fixture` from the choice set. The builder's reasoning as adopted in `MD-21.json` comment (2026-09-10) holds at bytes.

Key form matches the enumerator: `entriesUnder` joins POSIX-relative (`:449-457`) → `fixtures/embedding-declaration.json`, byte-identical to the added key (`b08022e6`, +1 line). `ls` confirms the fixtures dir holds exactly that one entry, so no undisposed sibling was created.

## Q2 — acceptance discharge

**Clause 1 — no TS-spelled leaf, no generation step in startup. DISCHARGED.**
Differential, both sides read: pre-`3269db8f` config spelled **10 leaves + port 4953 + dim 8 + host `127.0.0.1`** as TS literals (`git show 3269db8f^:app/playwright.config.ts:107-116, 9, 42, 92`). At HEAD: leaf scan of `app/playwright.config.ts` for `4953|cl100k|text-embedding-fixture|32768|auth_mode|30000|5000` returns **three hits, none a leaf** — `:52` prose, `:121` the word "split" in unrelated prose, `:219` `127.0.0.1` in the *devserver* URL. Host/port/route/width all derive from the artifact:
- `:11` `new URL(embeddingsDeclarationEnv.HYLLA_PROVIDERS__FIXTURE__BASE_URL)` → `:14` `EMBEDDINGS_HOST`, `:15` `EMBEDDINGS_PORT`, `:16` `EMBEDDINGS_ROUTE`
- `:47-49` `EMBEDDINGS_DIM` from `…__EMBEDDING_DIM`
- `:220` `env: embeddingsDeclarationEnv` — whole map, unsplit.
No generation step in the startup path: `webServer` (`:203-231`) is fixture / devserver / vite; `globalSetup` = `tests/global-setup.ts`, whose only `cargo` call is `["run","-p","hylla-workflow","--example","kanban_demo",…]` (`:36`) — kanban seeding, not declaration generation.

**Clause 2 — drift check + BOTH falsifiers. DISCHARGED, both executed RED, and they genuinely discriminate.**
`crates/hylla-test-support/src/fixtures.rs:246-263` — single `assert_eq!(committed, expected)` where `expected` recursively flattens `embed_content_declaration` (`:141-163`) via `parsed()`→`collect_declaration_env` (`:200-243`). One assertion, symmetric, so neither side can move alone. The recorded REDs are **not a duplicated paste** — I checked the orientations: `docs/evidence/MD_21_BUILD.md:48-49` has `left` dim 8 / `right` dim 9 (emitter mutated); `:82-83` has `left` dim 9 / `right` dim 8 (JSON hand-edited). Opposite directions, distinct nextest run IDs (`66b221c1…` vs `54cb5bbb…`). Regeneration path re-derived at `:249-253`, gated `HYLLA_UPDATE_EMBEDDING_DECLARATION == "1"` exactly; `rg --no-ignore` finds it in **no** CI workflow, script or config, so nothing can silently self-heal the check.

**Clause 3 — no compiled fallback. DISCHARGED, executed here.**
`cargo run -q -p hylla-fe-api --features devserver --bin devserver -- --seed-fixture` with the declaration absent → `Error: CorpusWidthUnresolved`, no bind. (Typed variant re-derived at `crates/hylla-fe-api/src/bin/devserver.rs:176`.)

**Clause 4 — tier starts unattended. DISCHARGED first-hand, partially.**
`env -u OPENROUTER_API_KEY pnpm exec playwright test settled-summary` → **51 passed (8.0s), exit 0**, 51 = 17 tests × 3 projects. Log head shows all three `webServer` entries came up cold with no key and no operator setup. `pnpm exec tsc --noEmit` → exit 0. `cargo nextest run -p hylla-test-support` → **30 run, 30 passed, 0 skipped**, including `fixtures::tests::playwright_embedding_declaration_matches_emitter`.
**SCOPE LIMIT, stated rather than papered over:** per your instruction I did **not** re-run full `pnpm test:e2e`; the 318 sandbox Mach-port failures and the 6 residual UNKNOWNs stay settled/routed as you ruled. So clause 4 is discharged for *tier startup*, which is what the clause says, and I add no evidence about whole-suite pass rate.

## MAJOR — 3

1. **`app/tests/e2e/README.md:121-123` now states the OPPOSITE of the shipped mechanism.** Verbatim: *"Rust-side tests get theirs from `hylla_test_support::embed_content_declaration`, which emits TOML rather than `HYLLA_` env leaves and **never reaches this harness**."* It now reaches this harness — it is the sole producer of the harness env leaves. A reader following this sentence would conclude the harness must spell its own leaves, i.e. re-create exactly the defect MD-21 exists to remove. `HYLLA.md` §2.1 names this README as where the HOW lives, so it is load-bearing, not incidental.
2. **`README.md:74-77` stale on the same axis** — *"The harness declaration is `embeddingsDeclarationEnv` in `app/playwright.config.ts` … the only place the harness devserver's route is declared."* It is now an import; the route is declared in `fixtures.rs:183` (`PLAYWRIGHT_BASE_URL`). The README also never names `HYLLA_UPDATE_EMBEDDING_DECLARATION=1`.
3. **Scope defect, same shape as the ledger one you already repaired.** `app/tests/e2e/README.md` is not among MD-21's four `paths`, so the builder could not have fixed 1-2. Recommend a successor droplet owning that one file; MD-21 itself is otherwise discharged. (Not BLOCKING per DL-316: no test can fail on it and no code is wrong.)

## MINOR — 2

- **Sizing drift** (telemetry only, DL-241 — a count is never a finding). Planner `prod_symbols 1 / prod_loc 40 / test_loc 40 / prod_files 2`. Re-derived from `git diff --numstat 3269db8f^..b08022e6`: `playwright.config.ts` +19/−34 (net −15), `fixtures.rs` +71/−0 **entirely inside `mod tests`** (hunks `@@ +180`, `@@ +183`, `@@ +200`, mod opens at `:177`), JSON +12, `settled-summary.spec.ts` +1. So **prod_loc ≈ 19 added / net −15**, **test_loc ≈ 72** (1.8× the plan), **prod_symbols added outside `mod tests` = 0**.
- `playwright_embedding_declaration_matches_emitter` carries no doc comment while its sibling at `fixtures.rs:265-268` does; its WHY rides in the assert message instead. Cosmetic.

## Process

- **No shell-I/O-preference instruction was received this session** — reporting its absence as required. All file reads via `Read`, all searches via `rg`. No `cat`/`head`/`sed -n`/heredoc/`python3 -c`.
- **Two brief↔persona-allowlist mismatches, disclosed rather than silently skipped.** Target plan step 4 spells the probe as `./target/debug/devserver …`; the persona gate refuses a bare `devserver` invocation. Re-derived as `cargo run -p hylla-fe-api --features devserver --bin devserver -- --seed-fixture` — same binary, same result. `lsof` also refused, so I could not check for a lingering `:4952` listener; Playwright group-kills its `webServer` children and the run exited 0, so I record that as UNVERIFIED rather than clean.
- Graphify-first: `graph_stats` (21311 nodes / 54498 edges) then `query_graph` located `playwright_embedding_declaration_matches_emitter` at `crates/hylla-test-support/src/fixtures.rs` — graph said `L246`, real bytes put the `#[test]` at `:245-246`; re-derived, not trusted.
- Tree left clean: `git status --short -uall -- app crates` → empty. No writes of any kind.

Relevant paths: `/Users/evanschultz/Developer/hylla/hylla/main/app/tests/e2e/settled-summary.spec.ts` · `/Users/evanschultz/Developer/hylla/hylla/main/app/tests/e2e/fixtures/embedding-declaration.json` · `/Users/evanschultz/Developer/hylla/hylla/main/app/playwright.config.ts` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-test-support/src/fixtures.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/app/tests/e2e/README.md` · `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/MD_21_BUILD.md`
