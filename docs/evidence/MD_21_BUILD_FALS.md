**OPUS LENS — CROSS-FAMILY.** Builder was gpt-5.6-sol (DL-318); Opus is the sanctioned cross-family build-QA falsification lens per HYLLA.md §5, not a fallback. Independence holds.

**VERDICT: SURVIVES** — all four acceptance clauses met as written. 3 MAJOR + 3 MINOR findings. No BLOCKING.

Per the brief's standing rule I wrote **nothing** under `docs/` and did **not** record my own outcome — the orchestrator lands it. I received **no** instruction preferring shell I/O over the dedicated tools this session.

---

## Re-derived counts

| instrument | result |
|---|---|
| `cargo nextest run -p hylla-test-support` (`CARGO_TARGET_DIR=/private/tmp/hylla-gate`) | **30 run, 30 passed, 0 skipped**; `fixtures::tests::playwright_embedding_declaration_matches_emitter` PASS. Matches orchestrator's 30. |
| `pnpm exec tsc --noEmit` (target plan step 1) | exit 0 — **and vacuous, see F1** |
| `pnpm exec tsc --noEmit -p tsconfig.e2e.json` | exit 0; program contains both changed files |
| diff | `playwright.config.ts` +19/−34 · `embedding-declaration.json` +12/−0 · `fixtures.rs` +71/−0 · `settled-summary.spec.ts` +1/−0 |

Record `sizing` = prod_loc 40 / test_loc 40 / prod_files 2; actual change is **test-only across 4 files**. Reported telemetry, not a veto (DL-241).

I did **not** run plan steps 3 (`pnpm test:e2e`) or 4 (control probe): step 3 binds :4953/:4952/:1420 and HYLLA §5 allows one Playwright agent at a time; the brief settles the tier arithmetic and routes the residual upward.

---

## MAJOR

**F1 — target plan step 1 is a clause no change can fail.** `/Users/evanschultz/Developer/hylla/hylla/main/app/tsconfig.json:27` is `"include": ["src"]`. `tsc --noEmit --listFiles` for the default project contains **zero** hits for `playwright.config.ts` or `tests/e2e/fixtures/embedding-declaration.json`; `-p tsconfig.e2e.json --listFiles` lists both (its lines 199–200), because `tsconfig.e2e.json:10` is `"include": ["tests", "playwright.config.ts", "src/vite-env.d.ts"]`. So step 1 exits 0 regardless of any error in the only TS file this droplet touched. The property IS covered in practice — `test:e2e` and root CI `frontend-static` both use `-p tsconfig.e2e.json`, which is what the orchestrator ran. The **record** is the defect.
*OWED NON-WRITABLE FIELD EDIT — MD-21 `validation_plan[0]`, exact replacement text:*
`cd app && pnpm exec tsc --noEmit -p tsconfig.e2e.json   # NOT the bare invocation: app/tsconfig.json includes only src/, so playwright.config.ts and the fixture JSON are outside that program and no error in them can be reported`

**F2 — the objective is one-third discharged, and a false guarantee is left standing pointing at the emitter.** `app/tests/e2e/settings-models.spec.ts:314-327` is a second complete TS re-spelling of the declaration. Its comment at `:316-317` reads:

```ts
// Same values as hylla_test_support::embed_content_declaration,
// so the two fixtures cannot drift apart.
HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS: "8192",
```

The emitter declares `FIXTURE_MAX_INPUT_TOKENS: u32 = 32768` (`crates/hylla-test-support/src/fixtures.rs:111`) and the committed JSON carries `"32768"`. **4× divergence, on the exact leaf whose docstring (`fixtures.rs:105-110`) says a stale literal is batch-fatal and "aborts a seeding ingest on a tree the shared declaration accepts."** `git log -S'MAX_INPUT_TOKENS: "8192"'` → `d87341cf`, its introducing commit; the constant reached 32768 in `57645002` (2026-08-27), earlier — so the guarantee was false the day it was written. A third copy sits at `settings-algo-models.spec.ts:34-43` (`max_input_tokens: 8192`, `margin: 16` vs emitter `margin = 0`).
The new drift test compares the emitter **only** against `embedding-declaration.json`, so it cannot see either. Clause 1 scopes its refuting observation to `app/playwright.config.ts`, so this does **not** refute acceptance — MD-21's *objective* ("a declaration duplicated is a declaration that will drift") is what is left two-thirds open. Pre-existing and outside `paths`; MAJOR, not BLOCKING.

**F3 — one environment variable silently defeats the second falsifier clause 2 demands.** `fixtures.rs:246-262` writes `expected` to the committed path when `HYLLA_UPDATE_EMBEDDING_DECLARATION == "1"`, then asserts `committed == expected` **in the same run**. Write → read back → compare to the value just written: in update mode the assertion is a tautology and admits no other outcome. Consequences: the drift check cannot fail from *either* side; a hand-edited leaf is silently reverted; and a git-tracked file is rewritten from inside `cargo nextest` / `xtask ci` / `llvm-cov` with no report. Clause 2's "hand-edit one leaf in the committed JSON and show the same test fails from the other side" is thus conditional on an env var, silently — the shape HYLLA §1 fail-loud and §3 no-silent-default-coercion forbid.
Reproducer: hand-edit any leaf, then `HYLLA_UPDATE_EMBEDDING_DECLARATION=1 cargo nextest run -p hylla-test-support` → PASS with the edit reverted. **VERIFIED by control flow, NOT executed** — it mutates a tracked file and I am read-only. Not BLOCKING because the falsifier does go red under normal invocation and the hatch is named opt-in. Remedy shape for the planner: regenerate-and-exit, or regenerate then `panic!` naming the rewrite, so update mode is never a green assertion.

## MINOR

**F4 —** `playwright.config.ts:16` still spells `embeddings` as a TS literal (`${pathname}/embeddings`). Not a leaf of the TOML declaration, so outside clause 1's refuting observation, and the change is a real improvement (`/v1` used to be a literal and now derives from `BASE_URL`). Residual: fixture route and openai-compat adapter route stay independently spelled across the language boundary.

**F5 — latent fail-soft in the new derivation.** `playwright.config.ts:15` `Number(embeddingsBaseUrl.port)`. A legal declaration with no explicit port (`http://localhost/v1`) → `""` → `Number("") === 0` → `listen(0)` binds ephemeral, `webServer.port: 0` waits forever: a **hang**, not a refusal, on the tier whose point is unattended start. Sibling `Number(...EMBEDDING_DIM)` fails loud (`new Array(NaN)` → RangeError), so only the port leg is silent. Not reachable today (port pinned) and invisible to a string comparison.

**F6 — unlocked mirror.** `collect_declaration_env` (`fixtures.rs:200-228`) hand-rolls the `HYLLA_` prefix, `__` separator and uppercasing that `hylla-config` owns (`crates/hylla-config/src/layers.rs:21` `ENV_PREFIX = "HYLLA_"`; `:85` `__`). Re-derived: **correct today**. Nothing locks it — the crate deliberately takes no `hylla-config` edge (`fixtures.rs:189-192`), so the test proves the JSON matches an emitter-derived *mirror* of the resolver, never that its KEYS are what the resolver reads. A separator change leaves this green and the devserver refusing. Only the booting e2e tier sees that — which is why clause 4 exists and must not be dropped.

---

## What I genuinely tried and could not break

- **Key present in one, absent in the other / ordering / section rename** — `assert_eq!` is over the whole rendered string; `BTreeMap` → sorted, `to_string_pretty` preserves it. Every added, removed, renamed or re-valued leaf, and any change to `PLAYWRIGHT_BASE_URL` (`fixtures.rs:183`), goes red. Inescapable except via F3.
- **Type coercion** — all **10/10** leaves are byte-identical to the deleted TS object (checked leaf by leaf against `git show 3269db8f`): `embedding_dim = 8` (TOML Integer) → `"8"`, `margin = 0` → `"0"`. No coercion drift exists. (A future *float* leaf would render `0.0`; unreachable now.)
- **Optional field** — none of the ten is optional; arrays panic explicitly at `fixtures.rs:214`.
- **Dropped key on the TS side** — `resolveJsonModule` on (`tsconfig.json:12`); a missing key is a compile error under `-p tsconfig.e2e.json`. (Not under step 1 — that's F1.)
- **Formatter round-trip fight** — `app/biome.json` formatter is `includes: ["src/**"]` and `files.includes` covers only `tests/**/*.ts`. Nothing reformats the artifact and reddens the Rust suite for a formatting reason. Attack fails.
- **Generation racing Playwright startup** — none. `rg` over `app/tests` + `playwright.config.ts` returns exactly one reference (`playwright.config.ts:5`, a static import) plus the ledger row. No generation step in `webServer`.
- **Artifact collected as a test** — under `testDir` but `.json` matches no default `testMatch`.
- **Ledger disposition** — `settled-summary.spec.ts:166` `"fixtures/embedding-declaration.json": "not-readiness"`. `:120` defines that as "declared to assert none; the tripwire fails it if raw bytes say otherwise" — correct for a declaration artifact, and the file *is* claimed by the recursive enumeration.

## The six unknown e2e failures — SUSPECTED CLEAN, not verified

I did not run the tier. Static trace: the ten env leaves reaching the devserver are byte-identical pre/post; exactly one e2e file references the artifact and it is the config's own import; no spec imports it; the fixture resolves to the same `127.0.0.1:4953` and the same `/v1/embeddings`. The tier's **start** path is materially unchanged, and the tier demonstrably started (settled-summary 51/51). So a residual failure that is not a start failure cannot trace here. Confirming that requires the quiet-tree `step e2e` the record already owes.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/app/playwright.config.ts` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-test-support/src/fixtures.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/app/tests/e2e/fixtures/embedding-declaration.json` · `/Users/evanschultz/Developer/hylla/hylla/main/app/tests/e2e/settings-models.spec.ts` · `/Users/evanschultz/Developer/hylla/hylla/main/app/tsconfig.json`
