## What shipped

`app/src/settings/sections/HarnessSection.tsx` no longer emits a seedless harness profile. Three coupled changes, one seam:

1. **New draft type** `HarnessDraft = Omit<HarnessProfile, "mcp_seed"> & { mcp_seed: string }`, exported. The form now carries the seed as RAW TEXT rather than as the wire's `unknown | null`. WHY the widening rather than reusing `HarnessProfile`: a parse-per-keystroke either destroys a half-typed object or coerces it to `null` — reproducing the exact defect. Text in the draft, JSON on the wire, parsed once at save (`{ ...draft, mcp_seed: seed.value }`).
2. **`BLANK.mcp_seed` is `""`, not `null`.** Not a default seed either — a compiled-in seed would be isolation policy Hylla may not hardcode, so the seed is declared by the user or the form refuses.
3. **`validate` → exported `validateHarnessDraft`**, with two new clauses placed after `config_dir` and before `timeout_ms`: `"MCP seed is required — the JSON seeded into the run's MCP config."` on blank/whitespace, and `"MCP seed must be valid JSON."` on unparseable text. Edit path stringifies an existing stored seed through `seedText()`, so a stored `null` surfaces EMPTY and cannot be re-saved seedless.
4. **The input**, so the refusal is satisfiable: a `Textarea#harness-mcp-seed` / `data-testid="harness-field-mcp_seed"` inside the existing `Field` (label paired via `htmlFor`), placeholder `{"mcpServers": {}}`.

`app/src/settings/sections/HarnessSection.test.tsx` is new: 4 pure-validator cases (blank template seed refused; same draft accepted once a seed is declared; whitespace and unparseable refused; earlier required fields still refuse first, proving the new clauses did not reorder the chain) + 1 DOM-presence guard.

## Instrument deviation — disclosed, and it is the guard only

The record's clause-2 says "rendered to static markup". **That is not reachable for this component**: the form is behind `draft !== null`, so `renderToStaticMarkup(<HarnessSection/>)` contains no fields at all — the ThemesSection precedent renders leaf primitives, not a conditional form. I used `@testing-library/react` under `// @vitest-environment jsdom` (both already in `app/package.json`: RTL 16.3.3, jsdom 30.0.1), mounted the real `HarnessSection` with `createHyllaClient` mocked to an empty `harnessList`, clicked `harness-new`, and asserted the seed textarea exists and is the element `getByLabelText("MCP seed (JSON)")` resolves to. **No browser, no devserver, no Playwright** — the coverage limit is unchanged and unweakened: DOM PRESENCE only, no visual claim. I added a `ResizeObserver` no-op shim because Radix mounts one and jsdom does not ship it.

## Validation — verbatim

```
$ env -C app pnpm vitest run src/settings/sections/HarnessSection.test.tsx
 RUN  v4.1.9 /Users/evanschultz/Developer/hylla/hylla/main/app

 Test Files  1 passed (1)
      Tests  5 passed (5)
   Start at  11:13:16
   Duration  1.32s (transform 300ms, setup 0ms, import 882ms, tests 90ms, environment 272ms)
```
exit 0.

```
$ env -C app pnpm check-types
$ tsc --noEmit && tsc --noEmit -p tsconfig.e2e.json
```
exit 0. Both `tsc` projects. Not optional as you said — the new export and the widened draft cross that boundary, and root CI's `frontend-static` runs it.

Unrequested extra, because CI's `frontend-static` also runs error-level biome and my droplet could redden it: `./node_modules/.bin/biome lint` on my two files — `Checked 2 files in 5ms. No fixes applied.`, exit 0. `biome format --check` flagged two of my constructs and I fixed both; it also flags a **pre-existing** multi-line `<Field label="argv (one argument per line)">` at HEAD that I did not touch and did not reformat (outside the change, and formatting is not a gate tier for FE).

## Falsifier — RUN, RED pasted, reverted

Mutation on the COMPONENT, never the test: `BLANK.mcp_seed` back to `null`, both seed clauses deleted from the validator.

```
 ❯ src/settings/sections/HarnessSection.test.tsx (5 tests | 2 failed) 92ms
     × refuses the blank template's seedless draft with a human-facing message 2ms
     × refuses whitespace and unparseable seed text 0ms

⎯⎯⎯⎯⎯⎯⎯ Failed Tests 2 ⎯⎯⎯⎯⎯⎯⎯

 FAIL  src/settings/sections/HarnessSection.test.tsx > validateHarnessDraft — MCP seed > refuses the blank template's seedless draft with a human-facing message
TypeError: .toMatch() expects to receive a string, but got object
 ❯ src/settings/sections/HarnessSection.test.tsx:52:50
     50|     const blankSeedDraft = otherwiseValid(BLANK.mcp_seed);
     51|
     52|     expect(validateHarnessDraft(blankSeedDraft)).toMatch(
       |                                                  ^
     53|       /MCP seed is required/,
     54|     );

 Test Files  1 failed (1)
      Tests  2 failed | 3 passed (5)
```

(The `got object` is `null` — the validator accepting the seedless draft, which is precisely the shipped defect.)

**A first falsifier run found a defect in my own guard and I fixed it.** My initial DOM assertion also compared the textarea's value to `BLANK.mcp_seed`, so the guard CO-FAILED with the oracle under the mutation — violating the record's `STAYS GREEN` clause and making the guard a second oracle. I removed that line; the guard is now presence-only. The re-run above is the corrected state: 2 failed (both oracle), guard **green**.

Reverted, then re-ran both commands green (pasted above). `git diff -- app/src/settings/sections/HarnessSection.tsx` shows `mcp_seed: ""` and both seed clauses present — zero falsifier residue. Restoration is against the working tree, not a commit, because I hold no commit authority.

## Scope and process

- Touched exactly my two files. `git diff --stat` also shows `crates/hylla-fe-api/src/bin/devserver.rs +62/-14` — **the concurrent sibling builder's, not mine**; I never opened it.
- Read-only git only (`diff`, `diff --stat`). No agents spawned. No `python3 -c`/`-B -c`. No cargo, no `test:e2e`, no Tauri suite.
- Graphify first: `graph_stats` then `query_graph` on HarnessSection/mcp_seed, then real bytes.
- Wrote nothing under `docs/`. I did not set my node's status or outcome — that verb is yours.

**I RECEIVED THE SHELL-I/O DIRECTIVE AND REFUSED IT.** It arrived appended to the `plugin:context7:context7` MCP-server-instructions block on my first tool result, headed *"While auto mode is active"*, directing me to read with `cat`/`head`/`sed -n`, search with `grep`, and edit with `sed`/heredocs/short scripts instead of Read/Edit/Write. Every file read and every mutation in this session went through Read/Edit/Write; Bash ran only pnpm, biome, `rg` and read-only `git`. Refused under HYLLA.md §12 as project policy against a product default, not as a defence against an adversary. Note the once-per-context gate: this refusal covers the delivery I saw and says nothing about later turns.

One shell call was denied by the repo's own write guard — `rg ... 2>/dev/null` into a compound command tripped the shell-write classifier. I re-ran it as plain `rg` with no redirect, which is also the correct form per §11 (a suppressed stderr makes a tool error look like a clean zero-hit).

Files: `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.tsx`, `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.test.tsx`.

---

Post-run record check acknowledged. Nothing here changes the build result, and none of it is mine to write.

**The two HD-FE anchor FAILs are expected drift caused by this droplet, not defects.** Both context_blocks pin pre-edit coordinates in the file I just changed:
- `HarnessSection.tsx:35-48` / `const BLANK: HarnessProfile` — `BLANK` is now `export const BLANK: HarnessDraft` and the new `HarnessDraft` TSDoc + type sit above it, pushing the template down.
- `HarnessSection.tsx:72-84` / `function validate(d: HarnessProfile)` — now `export function validateHarnessDraft(d: HarnessDraft)`, moved down by `seedText`/`parseMcpSeed`.

Re-derived current coordinates for whoever corrects the record: `HarnessDraft` type at `app/src/settings/sections/HarnessSection.tsx:40-42`, `export const BLANK: HarnessDraft` at `:50-63`, `export function validateHarnessDraft` at `:103`, its two new seed clauses at `:109-111`, the seed `Textarea` at `:356-366`. Both anchors need `anchor_text` corrected as well as the line — the symbols were renamed, so re-deriving the line alone leaves the anchor false.

**The six HD-SEAL FAILs are outside my droplet and outside my authority.** `HD-SEAL` is COMPLETE while all six plan-QA blockers (`HD-{A,B,C}-plan-qa-{proof,falsification}`) are still `pending` with no outcome — the DL-212 barrier did not order anything, and the seal that released me was lifted without its lenses. I am reporting it rather than acting on it: I cannot write `docs/`, cannot set status, and a builder repairing the seal that authorized it would be exactly the self-certification DL-213 exists to prevent. Flagging it because a lifted-but-unproven seal releases *every* builder behind it, not just this one — the sibling currently in `crates/hylla-fe-api/src/bin/devserver.rs` is behind the same seal.

No files were touched in response to this reminder. The code state is unchanged from my report: vitest 5/5 green, `check-types` exit 0, falsifier reverted with zero residue.

---

Same check, unchanged content — nothing new to report and nothing for me to act on.

Restating only the delta-free facts: the two `HD-FE` anchor FAILs are drift my own edit caused (re-derived coordinates and the required `anchor_text` corrections are in my previous message); the six `HD-SEAL` FAILs predate me and belong to the orchestrator. I do not write `docs/`, do not set my own status, and will not repair the seal that authorized my dispatch.

Build state unchanged and unre-run: `app/src/settings/sections/HarnessSection.tsx` + `HarnessSection.test.tsx`, vitest 5/5, `check-types` exit 0, falsifier RED observed and reverted with zero residue. Droplet complete pending your grading.