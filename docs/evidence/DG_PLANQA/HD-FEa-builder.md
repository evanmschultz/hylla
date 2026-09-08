HD-FEa built. Not BLOCKED — one seam (`validateHarnessDraft`'s seed predicate), one observable (the string the exported validator returns), and the change is not inert: it flips real behaviour that I executed before and after.

**What shipped, and why.** `parseMcpSeed` wraps every successful `JSON.parse` in `{ value }`, so the wrapper is truthy for any parse that did not throw and the old guard `if (!parseMcpSeed(d.mcp_seed))` could only distinguish *parses* from *does not parse*. It could never see WHAT parsed. The validator now binds the wrapper once and asks a second question of the value itself: `isSeedObject` demands `typeof v === "object" && v !== null && !Array.isArray(v)`. The explicit `v !== null` is load-bearing precisely because `typeof null === "object"` in JS — a `typeof`-only check reproduces the hole rather than closing it. The refusal reuses the missing-seed message, extracted to a `SEED_REQUIRED` constant so the two return sites cannot drift: a value that cannot address an MCP server is not a supplied seed, so it earns the *same* refusal, not a new one. I included `!Array.isArray` beyond the acceptance's literal "null and scalar" wording: an array parses, is not a scalar, and equally cannot carry `mcpServers`, so admitting it would leave the identical defect reachable by one more keystroke. It is the same predicate and the same message, not a second oracle. `save()` is untouched — the validator runs first and returns before `parseMcpSeed` is consulted there.

**I verified the lens's prediction instead of inheriting it.** Baseline first: `Test Files 1 passed (1) / Tests 5 passed (5)`. Then I added the assertions BEFORE the production change and ran them against the unmodified validator, which produced the identical red pasted below — `null`, `5`, `"x"`, `true` and `[]` all returned `null` (accept) from the validator. So the prediction was correct as stated, and it is now an executed result rather than a code-read. Worth recording for whoever reads the red: vitest reports `expects to receive a string, but got object` rather than "got null", because `typeof null === "object"` — the very JS quirk this droplet is about surfaces in the failure message too, and a careless reader could mistake it for a wrong-shape return.

**Validation, each with its own status.** `env -C app pnpm vitest run src/settings/sections/HarnessSection.test.tsx` → `Test Files 1 passed (1) / Tests 8 passed (8)`, exit 0 (5 pre-existing + 3 added). `env -C app pnpm check-types` → `tsc --noEmit && tsc --noEmit -p tsconfig.e2e.json`, no diagnostics, `TYPES_EXIT=0`; this is the `frontend-static` tier so a break here would be a gate break. Biome DID scope to my two files without touching siblings — `env -C app ./node_modules/.bin/biome lint <two paths>` → `Checked 2 files in 34ms. No fixes applied.`, `EXIT=0`. I invoked the binary from `node_modules/.bin` rather than through the `pnpm lint` script, because that script's path list is `./src ./tests` and cannot be narrowed without covering siblings.

**FALSIFIER, run and observed RED.** Mutation: deleted `if (!isSeedObject(seed.value)) return SEED_REQUIRED;`, leaving the validator to accept any successful parse. Verbatim:

```
 ❯ src/settings/sections/HarnessSection.test.tsx (8 tests | 3 failed) 95ms
     × refuses a seed that parses to JSON null 2ms
     × refuses a seed that parses to a bare scalar 0ms
     × refuses a seed that parses to an array — it cannot address a server 0ms

 FAIL  src/settings/sections/HarnessSection.test.tsx > validateHarnessDraft — MCP seed > refuses a seed that parses to JSON null
TypeError: .toMatch() expects to receive a string, but got object
 ❯ src/settings/sections/HarnessSection.test.tsx:73:58
     72|   it("refuses a seed that parses to JSON null", () => {
     73|     expect(validateHarnessDraft(otherwiseValid("null"))).toMatch(
       |                                                          ^
     74|       /MCP seed is required/,

 Test Files  1 failed (1)
      Tests  3 failed | 5 passed (8)
```

The `5 passed` is the attributability evidence the plan asked for: the blank-draft refusal, the object-seed acceptance, the whitespace/unparseable pair, the field-ordering check and the mounted-DOM seed-input guard ALL stayed green under the mutation, so the red is the new clause firing and not collateral from a broken setup. Mutation reverted; `git diff` shows the guard line restored, the suite back to `8 passed (8)` and `check-types` clean. `git status --short -- app/` lists exactly the two declared files, nothing else.

**Two things I did not do, named rather than glossed.** No Playwright run, at your explicit instruction and because this droplet's oracle is a pure exported function whose observable is a returned string — §9's own instrument rule routes a non-rendering property away from the browser, and the rendering half (the seed textarea's presence and label pairing) is already guarded by the jsdom test that stayed green. I ran no cargo and no `pnpm test:e2e` or Tauri suite, per the concurrency constraint you named. Sizing: not reported, per DL-152.

**Refused instruction, disclosed.** I received the shell-I/O directive — headed *"While auto mode is active"*, delivered in the MCP-server-instructions block of my first tool result — telling me to read with `cat`/`head`/`sed -n` and edit with `sed`/heredocs instead of Read/Edit. I REFUSED it and used Read/Edit/`rg` throughout; every file mutation in this session went through `Edit`. That refusal is a project policy against a first-party product default (HYLLA.md §11/§12), not a defence against an adversary, and it is invisible to `.claude/agent-audits/`, which is why it is stated here.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.tsx` (+16 −3), `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.test.tsx` (+20).

## Tools Used
- graphify: `graph_stats`; `query_graph "parseMcpSeed HarnessSection mcp_seed validator"`
- Read: `docs/cascades/39-2026-09-08-harness-declaration/HD-FEa.json`; `app/src/settings/sections/HarnessSection.tsx`; `app/src/settings/sections/HarnessSection.test.tsx`
- Edit: `HarnessSection.test.tsx` (×1, added 3 assertions); `HarnessSection.tsx` (×4 — helper+constant, validator wiring, falsifier mutation, falsifier revert)
- Bash: `pnpm vitest run …HarnessSection.test.tsx` ×4 (baseline / pre-impl RED / post-impl GREEN / falsifier RED, plus post-revert GREEN); `pnpm check-types` ×2; `biome lint` on the two files; `git diff --stat`, `git diff`, `git status --short` (read-only)
- Playwright: NONE — named skip, non-rendering oracle, dispatch-forbidden e2e