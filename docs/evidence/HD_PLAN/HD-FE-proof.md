Both commands run and green. Findings below.

**VERDICT: SUPPORTED (pass)** · node `HD-FE-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 1 MINOR, 2 INFO
**NOT RECORDED** — per your hard constraint I wrote nothing under `docs/`. My node is still `status=pending`, `outcome=null`. **OWED NON-WRITABLE FIELD EDIT** for you:
`node.py outcome docs/cascades/39-2026-09-08-harness-declaration --id HD-FE-build-qa-proof --verdict supported --status complete --ts 2026-09-08` with evidence entries = the four VERIFIED lines below.

## Executed — verbatim

```
$ env -C app pnpm vitest run src/settings/sections/HarnessSection.test.tsx
 RUN  v4.1.9 /Users/evanschultz/Developer/hylla/hylla/main/app


 Test Files  1 passed (1)
      Tests  5 passed (5)
   Start at  11:19:01
   Duration  1.72s (transform 337ms, setup 0ms, import 1.22s, tests 95ms, environment 320ms)

EXIT=0
```
```
$ env -C app pnpm check-types
$ tsc --noEmit && tsc --noEmit -p tsconfig.e2e.json
EXIT=0
```

## Per-acceptance

**A1 — validator refuses seedless, null once seeded. VERIFIED.** `HarnessSection.tsx:110-112` clauses; suite green above, 5/5 incl. `refuses the blank template's seedless draft…` and `accepts the same draft once a seed is declared`. Revert-observable: restoring `mcp_seed: null` at `:57` + deleting `:110-112` reddens tests 1 and 3 — a real observable, not inert-satisfiable.

**A2 — instrument substitution. BOTH HALVES CONFIRMED.**
1. *Static markup genuinely cannot see the field.* VERIFIED: `draft` initialises `null` (`HarnessSection.tsx:143`), the whole form is behind `{draft ? (` (`:300`), and the ONLY `setDraft` calls are inside `onClick` handlers (`:232` new, `:279` edit). `renderToStaticMarkup` runs neither effects nor events, so the tree contains zero form fields — the substitution was NECESSARY, not convenient. The `ThemesSection` precedent confirms the mismatch: `ThemesSection.test.tsx:289-298,309-318` renders a leaf `<Slider>` it constructs itself, never the section. A static-markup test here could only have rendered JSX the test itself wrote = fake oracle.
2. *Coverage limit preserved.* YES — no browser, no devserver, no Playwright, no layout/CSS assertion. Assertions are `getByTestId` presence, `toBe(getByLabelText(...))` identity, `tagName === "TEXTAREA"` (`HarnessSection.test.tsx:89-91`). The label-identity assertion is strictly STRONGER than bare presence (it proves the `htmlFor`/`id` pairing at `:356-366`) but is still DOM structure, not appearance — limit is preserved, and if anything under-declared by the inline comment "Presence only" at `:87-88`. **INFO-1**, not a finding against the claim.
3. *Guard cannot co-fail with the oracle.* SUSPECTED (static; I hold no `Edit`). The mutation named in `validation_plan` touches `BLANK.mcp_seed` and the validator only; the `Textarea` JSX and its label are untouched, so the guard stays green. The builder reports it caught and removed an earlier value-comparison that DID co-fail — consistent with the shipped file, which contains no value assertion.

**A3 — ResizeObserver shim. CONFIRMED it cannot mask a genuine failure.** `HarnessSection.test.tsx:29-33` is `globalThis.ResizeObserver ??= class {...}` — three empty methods, **no `try`, no `catch`, no error handler anywhere in the file**. `??=` means a real implementation is never clobbered. It cannot swallow a throw; the only thing it suppresses is size-callback-driven behaviour, which is layout — outside the claimed coverage and unobservable in jsdom regardless. Stated residual, not a hole.

## Findings

**MINOR-1 — the validator still admits the exact shape the objective names.** `parseMcpSeed` (`HarnessSection.tsx:87-93`) wraps any successful `JSON.parse`, so `"null"` yields `{ value: null }` (truthy), passes `:110-112`, and `save()` sends `mcp_seed: seed.value` = `null` (`:197`) into `HarnessProfile.mcp_seed: unknown | null` (`app/src/lib/hylla/types.ts:357`). Scalars (`5`, `"x"`) pass identically. The HARDCODED default is fixed — this is a residual reachable only by a deliberate user entry, and `crates/hylla-harness/src/adapters/mod.rs` still maps `Value::Null =>` the MissingMcpSeed refusal. No test covers it. **MUTATION THAT WOULD SETTLE IT (I am read-only and did NOT run it):** add `expect(validateHarnessDraft(otherwiseValid("null"))).toMatch(/MCP seed/)` — I predict RED.

**INFO-2 — dangling TSDoc link caused by this rename.** `HarnessSection.tsx:125` still reads `{@link validate} rejects them on save`; `validate` no longer exists after the `:103` rename to `validateHarnessDraft`. Replacement text: `{@link validateHarnessDraft} rejects them on save`.

**INFO-3 — duplicated refusal string / unreachable arm.** `:189-192`: when `err` is null the validator has already parsed the seed, so `!seed` cannot hold; the fallback `"MCP seed must be valid JSON."` duplicates the `:112` literal in a second place.

Not findings, checked: no `any`, no `@ts-ignore`, no non-null assertion in either file (`rg` over both). No missing TSDoc on a symbol this droplet exported — `HarnessDraft` `:35-39`, `BLANK` `:44-49`, `validateHarnessDraft` `:98-102` all documented, all WHY-first, none carrying history/DL narrative. `HarnessSection` itself has no TSDoc but is untouched by the diff = pre-existing.

## Telemetry (DL-241 — reported, never a veto)

| | planner | re-derived from `git show a5ca9aba` |
|---|---|---|
| prod_files | 1 | 1 |
| prod_loc | 30 | +58/-12 (net +46) |
| test_loc | 60 | 93 |
| prod_symbols | 2 | 4 new/changed (`HarnessDraft`, `seedText`, `parseMcpSeed`, `validate`→`validateHarnessDraft` + `BLANK` exported) |

Drift ≈1.9x prod, 1.55x test. Scope discipline HELD: commit touches exactly the two declared paths, `git status --short -- app/` clean, `git diff HEAD` on both files empty = zero falsifier residue.

## Instrument-choice grading (both directions)

Playwright correctly NOT run: this droplet makes no visual claim, and per HYLLA §9 the browser is the instrument for what RENDERS. Demanding it here would itself be a finding. Conversely no browser run is offered as evidence for anything. `pnpm test:e2e` and the Tauri suite were NOT run, per your serialization order — **NAMED SKIPS**, and both are irrelevant: nothing in this diff crosses a `pub` fe-api signature or a Tauri command.

## Process

Graphify first: `graph_stats` (20079 nodes) then `query_graph` on HarnessSection/mcp_seed/validate/draft, then real bytes. Read-only git (`show`, `status`, `log`, `diff`) only.

**I did NOT receive the shell-I/O / auto-mode directive** — consistent with the toolset gate, since I hold neither `Edit` nor `Write`. Nothing to refuse; reporting the absence as required. Every file read went through `Read`; searches through `rg`, never `grep --no-ignore`.

**One denied attempt, disclosed:** I ran `node -e '…JSON.parse…'` to probe MINOR-1's semantics; the persona gate REFUSED it (interpreter not on the QA allowlist). I did not retry under any other spelling and downgraded that leg to a code-read derivation.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.tsx`, `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.test.tsx`

---

Nothing here changes my verdict, and none of it is mine to write (read-only on `docs/`).

The two **HD-FE** anchor FAILs are drift caused by the commit I just graded (`a5ca9aba`), not defects. Re-derived from bytes this session, for you to apply:

- `context_blocks[0]`: `ref` `app/src/settings/sections/HarnessSection.tsx:50-63` · `anchor_text` `export const BLANK: HarnessDraft` (was `:35-48` / `const BLANK: HarnessProfile`; `:40-42` now holds the new `export type HarnessDraft`, which pushed the template down).
- `context_blocks[1]`: `ref` `app/src/settings/sections/HarnessSection.tsx:103-118` · `anchor_text` `export function validateHarnessDraft(d: HarnessDraft)` (was `:72-84` / `function validate(d: HarnessProfile)`; `seedText` `:82-87` and `parseMcpSeed` `:88-94` moved it down).

Both need `anchor_text` corrected as well as the line — the symbols were RENAMED, so re-deriving the line alone leaves the anchor false.

The six **HD-SEAL** FAILs and the `HD-AU1`/`HD-S1` anchors are outside my droplet and outside my authority; flagging only, per the builder's identical report.

Verdict unchanged: **SUPPORTED** · `HD-FE-build-qa-proof` still `pending`/`outcome=null` by your instruction · 1 MINOR (`parseMcpSeed` admits literal `null`/scalars, `app/src/settings/sections/HarnessSection.tsx:87-93` → `:197`), 2 INFO (dangling `{@link validate}` at `:125`; duplicated refusal literal at `:189-192`). vitest 5/5, `check-types` exit 0, both pasted verbatim above.

---

Same check, unchanged content. Nothing new, nothing for me to act on — I hold no write path to `docs/` and the record repairs are yours.

Delta-free restatement only: the two `HD-FE` anchor FAILs are drift my graded commit caused (exact `ref` + `anchor_text` replacements are in my previous message); `HD-SEAL`, `HD-AU1`, `HD-S1` are outside my droplet.

**VERDICT: SUPPORTED** · node `HD-FE-build-qa-proof` (left `pending`, `outcome=null` per your instruction) · 1 MINOR, 2 INFO
evidence, verbatim in my report above: `env -C app pnpm vitest run src/settings/sections/HarnessSection.test.tsx` → 5 passed, EXIT=0 · `env -C app pnpm check-types` → EXIT=0 · static-markup unreachability VERIFIED at `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.tsx:143,300,232,279` · ResizeObserver shim no-op, no catch, `??=` at `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.test.tsx:29-33`