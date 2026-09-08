Verified. Report follows.

**VERDICT: SUPPORTED** · droplet `HD-FEa` · commit `61eaf8de` · 0 BLOCKING · 0 MAJOR · 2 MINOR (telemetry/hygiene, neither blocks)

## Executed, verbatim

```
$ env -C app pnpm vitest run src/settings/sections/HarnessSection.test.tsx
 RUN  v4.1.9 /Users/evanschultz/Developer/hylla/hylla/main/app

 Test Files  1 passed (1)
      Tests  8 passed (8)
   Start at  12:35:31
   Duration  1.63s (transform 315ms, setup 0ms, import 1.13s, tests 94ms, environment 314ms)
VITEST_EXIT=0
```
```
$ env -C app pnpm check-types
$ tsc --noEmit && tsc --noEmit -p tsconfig.e2e.json
TYPES_EXIT=0
```
Counts: **8 tests / 1 file, 0 failed**; 5 pre-existing (`HarnessSection.test.tsx:49,57,63,92,100`) + 3 added (`:72,78,86`). tsc: two projects, zero diagnostics.

## Re-derived coordinates (all line numbers derived by me from HEAD bytes, not from the record)

- `app/src/settings/sections/HarnessSection.tsx:90-96` `parseMcpSeed` — unchanged, still wraps ANY successful parse.
- `:98-105` `isSeedObject` — NEW. `:104` = `return typeof v === "object" && v !== null && !Array.isArray(v);`
- `:107-108` `SEED_REQUIRED` — NEW constant.
- `:122` blank → `SEED_REQUIRED`; `:123` bind; `:124` unparseable → `"MCP seed must be valid JSON."`; `:125` `if (!isSeedObject(seed.value)) return SEED_REQUIRED;`
- `:199-207` `save()` gates on `validateHarnessDraft` FIRST (`:201`, `:203` early return), so a `null`-literal seed cannot reach `harnessUpsert` at `:210`. Wire closed at this component.

## ONE — positive control on the oracle: VERIFIED, and independently corroborated

Not taken on the builder's word. I read the pre-commit validator directly:

```
$ git show 61eaf8de^:app/src/settings/sections/HarnessSection.tsx | rg -n …
112: if (!parseMcpSeed(d.mcp_seed)) return "MCP seed must be valid JSON.";
```
The pre-change validator has NO value-shape guard, so `"null"`/`"5"`/`'"x"'`/`"true"`/`"[]"` all fall through and the function returns `null` (accept). The falsifier mutation (delete `:125`) produces a validator **byte-equivalent in behaviour** to that pre-change state. Therefore the pre-implementation red and the falsifier red are necessarily the SAME red — this is derived from the two source versions, not inferred from the builder's assertion that they were "identical". Assertions-first is confirmed by the diff shape (test file `+20 −0`, no test rewritten to fit the impl) and by the record's pasted red (`docs/cascades/39-…/HD-FEa.json` comment; duplicated at `docs/evidence/DG_PLANQA/HD-FEa-builder.md:11-27` — cited artifact EXISTS at the cited path, no fabrication). The red's `3 failed | 5 passed (8)` is real attributability: the five guards survived the mutation.

Corroborating detail that only an executed run produces: the red reads `.toMatch() expects to receive a string, but got object` — vitest reporting `typeof null`, which is the very quirk under test. A fabricated red would far more likely have said "got null".

## TWO — is the predicate defeated by `typeof`? NO. `v !== null` is load-bearing

`:104` carries the explicit comparison. Removing it alone: `typeof null === "object"` → true, `Array.isArray(null)` → false, so `isSeedObject(null)` returns **true**, `:125` does not fire, `"null"` is admitted, and `save():210` ships `mcp_seed: null` — the exact defect re-opened, with the array and scalar arms still intact. Status: **VERIFIED by language semantics + the executed red's own `got object` message**; the isolated single-clause mutation was NOT run by me (QA persona holds no `Edit`; my one attempt to use `node -e` as a non-mutating probe was refused by the interpreter gate — reported, not worked around). Label that leg SUSPECTED-by-execution / VERIFIED-by-derivation.

## THREE — nothing traded away: VERIFIED

All three HD-FE assertions fire at HEAD and are inside the passing 8:
- blank draft refused — `:49-55`
- supplied object seed → validator returns `null` — `:57-61` (`toBeNull()`)
- seed input present in mounted DOM, id/label paired, `TEXTAREA` — `:100-112`
Plus the whitespace/unparseable pair `:63-70` and field-ordering `:92-96`. `parseMcpSeed` semantics unchanged; `save()` untouched except that the validator now returns earlier. `rg` over `app/src app/tests` shows `parseMcpSeed` has exactly two call sites (`:123`, `:202`), both re-checked.

## The judgement call — `!Array.isArray`: LEGITIMATE WIDENING, not a second oracle

Ruling: **same predicate, same message, same return site.** One helper, one boolean, one constant, one `return` at `:125`. A second oracle would need a second observable — a distinct message or a distinct return site whose falsifier is independent. There is none: delete `:125` and all three new assertions die together, which is exactly what the record's red shows. It is a GUARD that can only say NO, and it refuses strictly MORE than before; nothing previously accepted becomes newly accepted. The inverse — a widening that ACCEPTS more — would have been the bypass. The acceptance clause's own reasoning ("a seed that cannot address an MCP server is not a supplied seed") ranges over the array case by construction; the "null and scalar" wording enumerated instances of that rule rather than bounding it. Refusing the array is the rule applied, not a scope creep.

## Findings

**MINOR-1 (sizing telemetry, DL-241 — a count alone is never a finding; reported as drift only).** Re-derived from the real diff: `prod_symbols` **2** (`isSeedObject`, `SEED_REQUIRED`) vs planner **1**; `prod_loc` **+16 −3** vs planner **15**; `test_loc` **+20** vs planner **30**; `prod_files` **1** = **1**. Drift is trivial and in the safe direction. No action.

**MINOR-2 (commit hygiene, orchestrator-side, NOT the builder).** `git show --stat 61eaf8de` carries four files beyond the droplet's declared `paths`: `docs/evidence/DG_PLANQA/DG-1c-proof.md`, `DG-1c-sol.md`, `DG-3M-proof.md`, `HD-FEa-builder.md`. Only the last belongs to this droplet. Under `app/` the commit touches exactly the two declared files — builder path discipline is clean; the bundling is the commit author's.

## Instrument choice / declared residual

No Playwright, no `pnpm test:e2e`, no Tauri, no cargo — all forbidden by the dispatch and none owed here. The oracle is a pure exported function returning a string; Playwright cannot see it, and §9's instrument rule routes a non-rendering property away from the browser. The one RENDERING obligation this seam carries (seed textarea present, label-paired) is guarded by the jsdom test at `:100-112`, which stayed green under the mutation. **So there is no browser evidence for this change and none is required** — recorded explicitly so nobody later reads its absence as a gap.

## UNKNOWN routed upward (not a finding — acceptance explicitly permits it)

`{}` parses to an object and is ACCEPTED at `:125`. It equally cannot address an MCP server. Whether the spawn path treats an empty map as identically defective to `null` lives behind DL-304 ruling 2 in `crates/hylla-harness`, outside this droplet's `paths`, and I did not probe it (cargo forbidden). Acceptance clause 1 says "It accepts a parsed object", so admitting `{}` is conformant here. Flagging only so the harness-side seam owner decides whether an empty-map refusal is owed there.

## Process disclosures

- Graphify-first honoured: `graph_stats` (20079 nodes / 51971 edges) then `query_graph "parseMcpSeed HarnessSection mcp_seed"`, then real bytes via `Read`/`rg`.
- **I received NO shell-I/O / "auto mode" directive this session.** Reporting its ABSENCE as instructed. All file I/O went through `Read`; all searching through `rg`. No `cat`/`head`/`sed -n`/heredoc/`sed -i`/`python3 -c` was used or attempted.
- Wrote nothing anywhere. No `docs/` write, no `node.py`, no git mutation — `git show`/`git status` reads only.

Relevant files: `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.tsx`, `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.test.tsx`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/HD-FEa.json`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/DG_PLANQA/HD-FEa-builder.md`