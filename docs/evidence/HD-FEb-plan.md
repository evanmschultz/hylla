VERDICT below. No shell-I/O directive was delivered to me in this session; had one arrived I would have refused it. Read/rg only; no writes.

## Finding that decides the fork (byte-verified)

`crates/hylla-harness/src/adapters/mod.rs:374-384` — the ONLY consumer of the seed shape, called from all three production adapters (`claude.rs:59`, `codex.rs:113`, `omp.rs:103`):

```rust
match seed {
    Value::Null => Err(AdapterError::MissingMcpSeed),
    Value::Object(obj) => match obj.get("mcpServers") {
        None => Ok(Map::new()),
        Some(Value::Object(servers)) => Ok(servers.clone()),
        Some(_) => Err(AdapterError::MalformedMcpSeed),
    },
    _ => Err(AdapterError::MalformedMcpSeed),
}
```

and its docstring at `:145-146`: *"An explicit empty seed (`{}` / `{"mcpServers":{}}`) is valid — that IS the isolated 'no servers' case; only `null` is missing."*

**Brief-option (b) as worded is REFUTED by these bytes.** Requiring `mcpServers` present would reject `{}`, which the consumer DECLARES valid. That is Hylla inventing policy the harness does not ask for — the first rule forbids it harder than the false-guarantee costs.

**Brief-option (a) is under-strength.** `{"mcpServers": null}` is not merely unchecked — the consumer REFUSES it (`Some(_) => MalformedMcpSeed`). The file's own contract (`HarnessSection.tsx:4-7`) is that the validator mirrors the backend guards so a bad tuple never reaches the write route. Staying silent here forwards a tuple the backend hard-fails.

**Resolution: MIRROR THE CONSUMER CONTRACT, and fix the message to stop over-claiming.** Refuse when `mcpServers` is PRESENT and not a JSON object; ACCEPT when absent. The "can address an MCP server" rationale is dropped from the message, because `{}` cannot address one either and is legitimate — the true property is *shape the harness can render*.

---

## DROPLET — exact field values

**id**: `HD-FEb`
(convention read from directory listing: `HD-FE.json` → `HD-FEa.json` → next letter suffix.)

**parent**: `HD`
**cascade**: `39-2026-09-08-harness-declaration`
**structural_type**: `droplet`
**kind**: `build`
**lens**: `null`
**status**: `pending`
**risky**: `false`
**target_id**: `null`
**qa_phase**: `null`
**require_children_complete**: `false`
**crates**: `[]`
**multiplicity**: 1

**title**
`The seed validator mirrors the harness contract instead of over-claiming it`

**objective**
FOUND BY THE HD-FEa FALSIFICATION LENS BY EXECUTED MUTATION, NOT BY THE BUILDER. HD-FEa closed the root-shape hole (null/scalar/array admitted as seeds) and that half stands. What it left is a claim wider than its check: `{"mcpServers": null}` is a parsed, non-null, non-array object, so `isSeedObject` ADMITS it, while the refusal message and the acceptance clause both assert the seed "can address an MCP server". THE CONSUMER CONTRACT DECIDES BOTH HALVES OF THE FIX, and it is not what either obvious repair assumes. `crates/hylla-harness/src/adapters/mod.rs` `mcp_servers()` — reached from all three production adapters — maps a root non-object to a hard refusal, an object with NO `mcpServers` key to the VALID empty-servers case, `mcpServers` present-and-an-object to Ok, and `mcpServers` present-and-anything-else to `MalformedMcpSeed`. So requiring `mcpServers` would REJECT `{}`, a shape the harness explicitly declares valid — Hylla inventing isolation policy, which the first rule forbids — while admitting a non-object `mcpServers` forwards a tuple the harness hard-fails. This droplet makes the validator's returned string agree with that contract across the whole JSON type domain on both the root and the `mcpServers` slot, and rewrites the refusal text so it names the SHAPE the harness can render rather than a capability the check never established.

**blocked_by**: `["HD-FEa"]`
— same two files; HD-FEa's `isSeedObject`/`SEED_REQUIRED` are the bytes this edits.

**paths**
```
app/src/settings/sections/HarnessSection.tsx
app/src/settings/sections/HarnessSection.test.tsx
```

**acceptance**
1. **ORACLE.** For a draft satisfying every other required predicate, the string `validateHarnessDraft` returns agrees with the harness seed contract across the JSON type domain, on both slots: a ROOT that is anything other than a JSON object is refused; a root object whose `mcpServers` key is ABSENT is accepted; a root object whose `mcpServers` value is a JSON object is accepted; a root object whose `mcpServers` value is any other JSON type — null, boolean, number, string, array — is refused. The test derives its cases by iterating a representative value per JSON type rather than listing the ones that fail today, so a type nobody thought about is covered by construction. **RANGES over a closed domain** (JSON has six types); it does NOT range over the harness contract itself — see clause 3.
2. **ORACLE, same observable.** The refusal text for a shape-invalid seed names the SHAPE the harness accepts and asserts nothing about addressing a server: a bare `{}` is accepted and equally addresses no server, so the old rationale was false of an accepted case as well as an admitted one. The message is a single exported constant with no second spelling, so the two refusal sites cannot drift.
3. **GUARD, can only say NO — trades nothing away.** Every assertion HD-FE and HD-FEa established still fires: the blank draft is refused; `{"mcpServers":{}}` returns `null` from the validator; whitespace and unparseable text keep their two distinct existing messages; a root that is JSON null, a bare scalar, or an array is refused; the earlier required fields still refuse before the seed is reached; and the seed input is present in the mounted DOM, label-paired, as a `TEXTAREA`.
4. **STATED COVERAGE LIMIT — this is the residual, not a disclaimer.** The check is SHAPE only, one level deep. It does NOT inspect individual server entries (`command`, `args`, `env`), does not prove a declared server exists or launches, and cannot see a seed a user pastes after the last validation. And the mirror is BY HAND: nothing mechanically binds this TypeScript predicate to `mcp_servers()` in Rust — no shared schema, and this suite never reads the Rust source — so a future change to the harness contract will NOT redden anything here. That drift is uncovered and is left uncovered by this droplet.

**sizing**
```
prod_symbols: 1      (one new predicate on the seed's mcpServers slot; SEED_REQUIRED retext is the same symbol)
prod_loc: 14
test_loc: 40
prod_files: 1
```

**validation_plan**
1. `NARROWEST: env -C app pnpm vitest run src/settings/sections/HarnessSection.test.tsx` — the whole oracle is a pure exported function returning a string, so §9 routes it away from Playwright; no browser, no port 4952, no devserver, no cargo. Disjoint from every Rust-suite droplet and from every Playwright droplet.
2. `ALSO: env -C app pnpm check-types` — root CI `frontend-static` runs `tsc`, so a type break here is a gate break.
3. `ALSO: env -C app ./node_modules/.bin/biome lint src/settings/sections/HarnessSection.tsx src/settings/sections/HarnessSection.test.tsx` — invoked from `node_modules/.bin`, NOT through `pnpm lint`, whose path list is `./src ./tests` and would cover siblings this droplet does not own.
4. `FALSIFIER A (clause 1, refusal arm) — MUTATION: delete the new mcpServers-slot predicate from the validator, leaving only the root-object guard. STATE LEFT: {"mcpServers": null} and {"mcpServers": []} admitted as seeds. OBSERVED BY: the ranged table's non-object rows, which call the exported validator directly on a draft whose name/argv/config_dir/timeout all satisfy the earlier predicates, so the clause cannot die at setup and the red is the clause firing rather than a broken precondition. STAYS GREEN: the root-shape refusals, the blank-draft refusal, the {} and {"mcpServers":{}} acceptances, and the mounted-DOM guard — that split is the attributability evidence.`
5. `FALSIFIER B (clause 1, acceptance arm — a DIFFERENT mutation, the wrong-fix direction) — MUTATION: strengthen the new predicate to also refuse when the mcpServers key is ABSENT, i.e. require it. STATE LEFT: {} refused, contradicting crates/hylla-harness/src/adapters/mod.rs mcp_servers()'s None => Ok(Map::new()) arm. OBSERVED BY: the ranged table's key-absent acceptance row. WHY THIS RED IS REACHABLE BY THAT ROW'S OWN INSTRUMENT: it asserts the validator returns null for that exact draft, and the mutation changes only the returned string, not any earlier predicate. STAYS GREEN: every refusal row, which is what shows the two directions discriminate rather than one mutation reddening the whole table.`
6. `NOT RUN, NAMED: no Playwright, no cargo, no pnpm test:e2e, no --manifest-path app/src-tauri run. The oracle does not render, and this droplet changes no pub fe-api signature, no Tauri command, and no devserver startup path.`

**unknowns**
- `DL-304 ruling 2 records the MissingMcpSeed refusal as DEAD on the spawn path. This droplet does NOT depend on that being true or false: MalformedMcpSeed liveness is not asserted anywhere in its acceptance, and the clauses are graded against the SHAPE CONTRACT at crates/hylla-harness/src/adapters/mod.rs, which is bytes, not liveness. Whether either refusal actually fires at spawn belongs to the Rust lane, not here.`
- `crates/hylla-runtime/src/lib.rs:378 assigns row.mcp_seed inside a #[cfg(test)] module and is NOT a production overwrite. The production lowering is crates/hylla-runtime/src/routes.rs:83 (None -> Value::Null). Re-derive both before citing either.`

**context_blocks**
```
1. kind: "code"
   ref: "crates/hylla-harness/src/adapters/mod.rs"
   anchor_state: "existing"
   anchor_text: "                None => Ok(Map::new()),"
   importance: "critical"
   label: "THE CONTRACT. A root object with NO mcpServers key is VALID — this arm is what refutes 'require mcpServers'."

2. kind: "code"
   ref: "crates/hylla-harness/src/adapters/mod.rs"
   anchor_state: "existing"
   anchor_text: "                Some(_) => Err(AdapterError::MalformedMcpSeed),"
   importance: "critical"
   label: "mcpServers present and not an object is REFUSED by the consumer — the case HD-FEa admits."

3. kind: "code"
   ref: "crates/hylla-harness/src/adapters/mod.rs"
   anchor_state: "existing"
   anchor_text: "    /// An explicit empty seed (`{}` / `{\"mcpServers\":{}}`) is valid — that IS"
   importance: "high"
   label: "The contract stated in prose beside the match: {} is the isolated no-servers case, not a defect."

4. kind: "code"
   ref: "app/src/settings/sections/HarnessSection.tsx"
   anchor_state: "existing"
   anchor_text: "  return typeof v === \"object\" && v !== null && !Array.isArray(v);"
   importance: "critical"
   label: "HD-FEa's root-shape predicate. Keep it; the new slot check composes with it, never replaces it."

5. kind: "code"
   ref: "app/src/settings/sections/HarnessSection.tsx"
   anchor_state: "existing"
   anchor_text: "  if (!isSeedObject(seed.value)) return SEED_REQUIRED;"
   importance: "critical"
   label: "The single wiring site in validateHarnessDraft; the slot check lands adjacent to it."

6. kind: "code"
   ref: "app/src/settings/sections/HarnessSection.tsx"
   anchor_state: "existing"
   anchor_text: "  \"MCP seed is required — the JSON seeded into the run's MCP config.\""
   importance: "high"
   label: "The shared refusal constant. Clause 2 governs its text and its single-spelling property."

7. kind: "code"
   ref: "app/src/settings/sections/HarnessSection.test.tsx"
   anchor_state: "existing"
   anchor_text: "function otherwiseValid(seed: string): HarnessDraft {"
   importance: "high"
   label: "The helper that satisfies every other predicate — why a seed clause cannot die at setup."

8. kind: "code"
   ref: "app/src/settings/sections/HarnessSection.test.tsx"
   anchor_state: "existing"
   anchor_text: "  it(\"refuses a seed that parses to an array — it cannot address a server\", () => {"
   importance: "medium"
   label: "An existing enumerated case the ranged table subsumes; its 'address a server' wording is what clause 2 corrects."

9. kind: "record"
   ref: "docs/cascades/39-2026-09-08-harness-declaration/HD-FEa.json"
   anchor_state: "existing"
   anchor_text: "\"title\": \"A JSON null literal is not a supplied seed\""
   importance: "critical"
   label: "Predecessor. Its builder comment holds the executed pre-impl RED and the load-bearing v !== null."

10. kind: "record"
    ref: "docs/cascades/39-2026-09-08-harness-declaration/HD-FEa-build-qa-falsification.json"
    anchor_state: "existing"
    anchor_text: "confirming the guard enforces only the root shape"
    importance: "critical"
    label: "The cross-family lens finding this droplet answers — executed, not derived."

11. kind: "doc"
    ref: "HYLLA.md"
    anchor_state: "existing"
    anchor_text: "**HYLLA HARDCODES NOTHING — IT ENFORCES DECLARATIONS AND FAILS LOUD."
    importance: "high"
    label: "Why 'require mcpServers' is rejected: it would refuse a shape the harness declares valid."
```

---

VERDICT: SUPPORTED, fork resolved against BOTH offered options · droplet `HD-FEb` · 1 record for the orchestrator to mint · consumer contract cited at `crates/hylla-harness/src/adapters/mod.rs:374-384`