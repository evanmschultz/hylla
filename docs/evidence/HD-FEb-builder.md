Shipped, both falsifiers executed and reverted.

## What shipped

`app/src/settings/sections/HarnessSection.tsx` (+14/-6, 1 new exported symbol):
- New exported `SEED_SHAPE` constant — ONE spelling used at BOTH shape-refusal sites (root slot and `mcpServers` slot), so they cannot drift. Text: `MCP seed must be a JSON object whose optional "mcpServers" value is also a JSON object. {} is valid and declares zero servers.` It names the renderable SHAPE and asserts nothing about addressing a server. No em-dash (TERAX.md convention).
- Root-shape refusal moved off `SEED_REQUIRED` onto `SEED_SHAPE`. `SEED_REQUIRED` is now reserved for the genuinely SEEDLESS case (blank/whitespace text), which keeps its existing message; the unparseable message is untouched. That preserves the record's "two DISTINCT existing messages" guard.
- New slot predicate, mirroring `crates/hylla-harness/src/adapters/mod.rs:377-381` byte for byte in shape: `if ("mcpServers" in seed.value && !isSeedObject(seed.value.mcpServers)) return SEED_SHAPE;`. `in` rather than `!== undefined` because the Rust reads `obj.get("mcpServers")`, whose `None` arm is key-ABSENCE — the two agree exactly.
- `isSeedObject` docstring de-over-claimed: the old text asserted a scalar/array/null "cannot address an MCP server", which was false of the accepted `{}` too.

`app/src/settings/sections/HarnessSection.test.tsx` (+~47/-17): the three enumerated refusal tests (`null`, scalar list, array) are DELETED and replaced by a ranged table. `type JsonType = "null"|"boolean"|"number"|"string"|"array"|"object"` and `const JSON_LITERAL: Record<JsonType, string>` — the `Record` keyed on the closed union makes the table TOTAL by construction: a JSON type nobody enumerated fails to COMPILE rather than escaping the sweep. The loop emits two rows per type (root slot, `mcpServers` slot), 12 rows, `accepted = type === "object"`. Plus a key-ABSENT acceptance row (`{"other":1}`) and a message row asserting `SEED_SHAPE` matches `/JSON object/` and NOT `/address/i`. All rows compare with `toBe`, never substring.

## Re-derivation vs the brief

`mcp_servers` is at `crates/hylla-harness/src/adapters/mod.rs:374`, not 374-as-hint-only — I re-read 360-386. The four arms are exactly as the record states. The `{}`-is-valid arm is `None => Ok(Map::new())` at `:378`, which is what makes falsifier B's direction a real wrong-fix rather than a strawman.

Graphify's `graph.json` is STALE for these files — `query_graph` returned `HarnessSection()`, `narrowSelect()`, `orNull()`, `parseArgv()` but NOT `validateHarnessDraft` or `isSeedObject`, i.e. it predates HD-FE/HD-FEa. Locations came from `rg` + `Read` on real bytes.

## Validation — three commands, each with its OWN exit status

```
VITEST_EXIT=0
 Test Files  1 passed (1)
      Tests  19 passed (19)
   Duration  1.27s (transform 294ms, setup 0ms, import 844ms, tests 88ms, environment 265ms)

TSC_EXIT=0
$ tsc --noEmit && tsc --noEmit -p tsconfig.e2e.json
   (no diagnostics)

BIOME_EXIT=0
Checked 2 files in 6ms. No fixes applied.
```

Biome invoked from `./node_modules/.bin`, two explicit paths — never `pnpm lint`, whose `./src ./tests` list covers siblings I do not own.

I also ran `biome format` on my two files (not a gated tier, run to avoid leaving a formatter diff). It flagged my multi-line `JsonType` union; I collapsed it to one line and it now exits 0. **DISCLOSURE:** the same run also reports a PRE-EXISTING format diff in `HarnessSection.tsx` at the `<Field label="argv (one argument per line)" htmlFor="harness-argv">` element — that is not my code and I did NOT touch it. It is invisible to root CI (`frontend-static` runs `biome lint`, not `format`) and to the §2.1 gate (no biome step at all), so it is a standing, ungated blemish, not a regression from this droplet.

## Falsifier A — delete the slot predicate. RED, verbatim

Mutation: removed the two `if ("mcpServers" in seed.value && …)` lines from the validator, leaving only the root-object guard.

```
FALSIFIER_A_EXIT=1
 ❯ src/settings/sections/HarnessSection.test.tsx (19 tests | 5 failed) 93ms
     × refuses an mcpServers value that is a JSON null 2ms
     × refuses an mcpServers value that is a JSON boolean 0ms
     × refuses an mcpServers value that is a JSON number 0ms
     × refuses an mcpServers value that is a JSON string 0ms
     × refuses an mcpServers value that is a JSON array 0ms

AssertionError: expected null to be 'MCP seed must be a JSON object whose …' // Object.is equality

- Expected:
"MCP seed must be a JSON object whose optional \"mcpServers\" value is also a JSON object. {} is valid and declares zero servers."

+ Received:
null

 ❯ src/settings/sections/HarnessSection.test.tsx:112:9
    110|       expect(
    111|         validateHarnessDraft(otherwiseValid(`{"mcpServers":${literal}}…
    112|       ).toBe(accepted ? null : SEED_SHAPE);

 Test Files  1 failed (1)
      Tests  5 failed | 14 passed (19)
```

STAYED GREEN alongside (14): all six ROOT-slot rows including the object row, the `mcpServers`-is-an-object row, the key-absent acceptance row, the message row, the blank-draft refusal, whitespace + unparseable, earlier-required-fields, and the mounted-DOM textarea guard. The mutation reddens the slot arm and NOTHING else — the red is the clause firing, not a broken precondition. `{"mcpServers": null}`, the exact shape the HD-FEa lens found admitted, is row one.

## Falsifier B — REQUIRE the key (the orchestrator's proposed repair). RED, verbatim

Mutation: `if (!isSeedObject(seed.value.mcpServers)) return SEED_SHAPE;` — strengthened to refuse when the key is absent.

```
FALSIFIER_B_EXIT=1
 ❯ src/settings/sections/HarnessSection.test.tsx (19 tests | 2 failed) 92ms
     × accepts a ROOT that is a JSON object 2ms
     × accepts a root object with NO mcpServers key — the harness reads that as zero servers 0ms

AssertionError: expected 'MCP seed must be a JSON object whose …' to be null // Object.is equality

- Expected:
null

+ Received:
"MCP seed must be a JSON object whose optional \"mcpServers\" value is also a JSON object. {} is valid and declares zero servers."

 ❯ src/settings/sections/HarnessSection.test.tsx:104:61
    103|     it(`${accepted ? "accepts" : "refuses"} a ROOT that is a JSON ${ty…
    104|       expect(validateHarnessDraft(otherwiseValid(literal))).toBe(

AssertionError: expected 'MCP seed must be a JSON object whose …' to be null
 ❯ src/settings/sections/HarnessSection.test.tsx:117:65
    117|     expect(validateHarnessDraft(otherwiseValid('{"other":1}'))).toBeNu…

 Test Files  1 failed (1)
      Tests  2 failed | 17 passed (19)
```

STAYED GREEN alongside (17): every one of the five refusal rows, plus all twelve guards. The two mutations redden DISJOINT row sets — 5 refusal rows vs 2 acceptance rows, zero overlap. That is the discrimination evidence: the table is not reddening wholesale on any perturbation, and the wrong-fix direction is caught by its own dedicated row.

## Reverts

Both reverted by `Edit`. Post-revert re-run is the `VITEST_EXIT=0 / 19 passed` block above, and `git diff` on `HarnessSection.tsx` shows only the intended `+14/-6` — no falsifier residue (`if ("mcpServers" in seed.value && !isSeedObject(seed.value.mcpServers))` is present; the bare `!isSeedObject(seed.value.mcpServers)` form is absent).

## Scope

`git status --short` shows exactly my two declared paths modified. One untracked file, `docs/evidence/DG-1e-sol-build.md`, is NOT mine — I wrote nothing under `docs/` and ran no `node.py`; disclosing it because it is in the tree and a scope audit will see it. TypeScript lane only: zero cargo, zero Playwright, zero `pnpm test:e2e`, zero Tauri manifest run. NAMED SKIPS, per the record's own "NOT RUN" clause: Playwright (the oracle is a pure string-returning function that does not render — HYLLA §9 routes it away from the browser), cargo, e2e, `app/src-tauri`. This droplet changes no `pub` fe-api signature, no Tauri command, no devserver startup path.

## Standing residual, restated from the record and NOT closed by this droplet

The mirror is BY HAND. Nothing mechanically binds this TypeScript predicate to `mcp_servers` in Rust — no shared schema, and this suite never reads the Rust source. A future change to the harness contract will redden NOTHING here. That drift is uncovered and I did not attempt to cover it.

## Shell-I/O directive: RECEIVED AND REFUSED

I received the shell-I/O text this session, delivered in the **MCP-server-instructions block** (appended after the context7 server's instructions), in the headed *"While auto mode is active"* shape. It directed me to read with `cat`/`head`/`sed -n`, search with `grep`, and edit with `sed`/heredocs/short scripts instead of `Read`/`Edit`/`Write`. **I refused it** — HYLLA §12 and my brief both forbid shell file I/O, and complying would destroy the auditability this acceptance decision rests on. Every file read in this session went through `Read`, every mutation through `Edit`, and every search through `rg`. No `cat`, `head`, `sed -n`, `sed -i`, `tee`, heredoc, `python3 -c` or `python3 -B -c` was used in any form. Bash was used only to RUN things (vitest, tsc, biome) and for read-only `git diff`/`git status`. This is a project policy against a first-party product default, not a defence against an adversary.

## Tools Used

Graphify: `graph_stats`; `query_graph` ("HarnessSection validateHarnessDraft seed mcpServers validator", bfs d=2); `get_node` ("mcp_servers" → ambiguous, 2 matches); `get_node` ("crates_hylla_harness_src_adapters_mod_mcp_servers").

Read: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/HD-FEb.json` (full, incl. empty `comments`); `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/adapters/mod.rs` (360-386); `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.tsx` (60-134); `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.test.tsx` (full); scratchpad logs `t.log`, `b.log`, `v.log`, `fa.log`, `fb.log`, `v2.log`, `b2.log`.

Edit: `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.tsx` x5 (2 production, then falsifier A apply + revert, falsifier B apply + revert — net 2); `/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.test.tsx` x4.

Bash (run-only): `rg` x2 (locate `mcp_servers`/`MalformedMcpSeed`; locate validator symbols + `wc -l`); `pnpm vitest run` x5; `pnpm check-types` x2; `biome lint` x2; `biome format` x2; `git diff --stat`/`git diff`/`git status --short` (read-only).

Playwright: NOT run — named skip, non-rendering oracle. No git mutation of any kind.