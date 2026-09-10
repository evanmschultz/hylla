**OPUS FALLBACK LENS — codex/Sol unavailable (CODEX_EXHAUSTED until 2026-09-14). This is DL-140's declared fallback, not the sanctioned independent lens, on a `risky: true` unit. Same-family blind spot applies; treat this verdict accordingly.**

## VERDICT: REFUTED · node `HC-1-build-qa-falsification` · 2 BLOCKING, 2 MAJOR, 2 MINOR

Graded shipped bytes at `80923418`. Graphify first (`graph_stats` 21139/54350; `query_graph "workflow composite definition resolver lowering Node judge fusion"`), then real bytes. All line numbers re-derived.

---

### BLOCKING-1 (VERIFIED) — no production path can WRITE a composite declaration; the feature is unreachable end to end, and the transports LOST capability

- Only production writer of a `workflow_defs` row is `WorkflowDefinition::persist`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/lib.rs:160-172` — it takes a **typed** `WorkflowDefinition`.
- Both transports typed-deserialize BEFORE persisting: `crates/hylla-fe-api/src/bin/devserver.rs:1655`, `app/src-tauri/src/settings_cmds.rs:632`.
- `Node` is `#[serde(tag="kind", rename_all="snake_case", deny_unknown_fields)]` over exactly five variants (`crates/hylla-workflow/src/def.rs:105-158`), so `{"kind":"composite",…}` is **refused at both transports**.
- Only production `load_declared` caller: `crates/hylla-cli/src/cmd/workflow.rs:198-199`. `devserver.rs:1684` and `settings_cmds.rs:685` still call `WorkflowDefinition::load`.
- **Net: `CompositeLibrary::resolve` has no reachable production input.** The CLI reads declarations nothing can create.
- **Regression, byte-verified:** `git show 80923418^:crates/hylla-workflow/src/def.rs | rg -n "Judge|Fusion"` → `115: Judge {`, `123: Fusion {`. Before this commit `{"kind":"judge",…}` was a live serde variant accepted over HTTP and IPC. At HEAD **neither `judge` nor `composite` is declarable over either transport.**
- The droplet objective says "Migrate the HTTP/Tauri declaration fixtures within paths." `app/src-tauri/src/settings_cmds.rs` is in HC-1 `paths` and received **zero bytes** in `80923418` (`git show --stat`). Not migrated.
- **INERT change:** the only devserver production edit is `devserver.rs:1615-1616`, a new `WorkflowPersistError::Composite(_) => SettingsHttpError::Bad` arm. devserver never calls `load_declared`, so **that arm is unreachable**. A match arm no production path can produce, presented as transport wiring.

### BLOCKING-2 (VERIFIED) — DL-196 is RELOCATED, not removed: composites are compiled in

- `const SHIPPED_COMPOSITES: [&str; 2] = [include_str!(…judge.json), include_str!(…fusion.json)]` — `def.rs:373-376`.
- Exhaustive search for a run-time admission path:
  `rg -n --no-ignore -g '*.rs' '\.insert_json\(' crates app xtask`
  → **3 hits: `def.rs:409` (inside `shipped()`), `tests/e2e_golden.rs:629`, `tests/e2e_golden.rs:668`.** Zero production callers outside the `include_str!` bake.
- So adding a composite requires editing a file **inside the crate source tree and recompiling**. HYLLA §1: "Our own defaults ship as downloadable, user-editable DEFINITIONS, never as compiled-in behaviour." A compiled `Node::Judge` was traded for a compiled JSON string literal; the user-facing property DL-196 exists for is unmet.
- **The acceptance clause's own oracle exercises the edit-changes-trace property through a route with zero production callers** (`e2e_golden.rs:629,668` = `std::fs::read_to_string` + `insert_json`). Per the fixture rule: name the production path that emits that shape — there is none. The clause proves a MECHANISM, not a shipped capability.

### MAJOR-1 (VERIFIED by read; SUSPECTED by execution — I hold no `Edit`) — a composite cannot be instantiated twice

- `lower_reference` clones `def.body` **verbatim** and wraps it in `Node::Parallel { id: reference, body }` with **no body-id renaming** — `def.rs:490-499`.
- `validate::walk` threads ONE `ids: &mut HashSet<String>` through every nesting level: signature `validate.rs:171`, insert/reject `validate.rs:198-204`, recursion passing the same `ids` at `validate.rs:296`, `:313`, `:328`, `:373`. Ids are **globally unique across the whole definition** (docstring `validate.rs:31`).
- Counterexample: a declaration with `{"kind":"composite","composite":"judge","id":"j1"}` and `…"id":"j2"` lowers to two `Parallel` scopes each containing an agent with id `score` (`definitions/composites/judge.json:8`) → `ValidationCode::DuplicateId` → `gate` → `WorkflowPersistError::Invalid`. **A two-judge panel — the canonical fusion shape — is inexpressible.**
- Same mechanism: a composite body id colliding with any user node id anywhere refuses, **naming an id the user never wrote**. Composite bodies are not hygienic, contradicting the hygiene claim at `def.rs:293-297`.
- **The fixture hides it:** the two shipped composites have distinct leaf ids (`score`/`compose`) and the golden references each exactly once (`e2e_golden.rs:217-222`).

### MAJOR-2 (VERIFIED) — lowering a leaf to a `Parallel` scope silently degrades downstream selectors to `null`

- Output shape changed, from the committed snapshot diff of `tests/snapshots/golden_dag_output.json`:
  `{"judge":{"step":"judge"}}` → `{"judge":{"score":{"step":"judge/score"}}}`.
- `engine.rs:1425-1436`: `Some(f) => v.get(f).cloned().unwrap_or(Value::Null)`, docstring "absent field → `null`, never a hard error".
- So a downstream `{"step":"j","field":"verdict"}` over a composite reference resolves to **`null`, silently** — HYLLA §3 forbids silent default-coercion.
- **Neither fixture can see it:** `fusion.json:11` binds `verdicts` with `"field": null`, and the HC-1 oracle binds `draft` with `"field": null` (`e2e_golden.rs:542`). Field-narrowing over a composite is never exercised.
- Validation-plan clause "Retain … their observable outputs in the golden DAG" is **not met**: the output snapshot was rebaselined to a new shape rather than the property preserved.

### MAJOR-3 (VERIFIED) — docstrings contradict the implementation

- `def.rs:101-104`: "a new composite needs an edit, never a recompile (HYLLA.md §1; DL-196)" — **false**, see BLOCKING-2.
- `def.rs:364-366`: "Empty by default — nothing is compiled in; `Self::shipped` loads OUR defaults as data" — `include_str!` **is** compiled in.

### MINOR-1 — "with no spawn" is inferred, never observed
`e2e_golden.rs:700-706` asserts only `expect_err` + the typed variant. Zero-spawn rests on the prose argument in the comment at `:696-699`. True at HEAD; a future ordering change that builds the engine first would not turn this red.

### MINOR-2 — `executable_node_kinds` (`def.rs:263`) is a `pub` production symbol with zero production callers
Sole caller `e2e_golden.rs:607`. Test scaffolding sited in production surface.

---

### What I genuinely tried and could NOT refute (survives)

- **The GUARD is honestly RANGES-tier inside its stated limit.** `executable_node_kinds` projects `$defs/Node/oneOf/*/properties/kind/const` off the production generator at run time (`def.rs:263-279`); the test hand-writes only the EXPECTED five-set, never the collection (`e2e_golden.rs:607-615`); `SchemaShapeError` (`def.rs:246-251`, raised at `:267`, `:274-276`) blocks the fail-open-to-empty degradation. A sixth variant reddens by construction. `rg -n "Node::Judge|Node::Fusion" crates app xtask` → **0 hits**.
- **Attempted evasion:** a `#[schemars(skip)]`-style schema-invisible-but-serde-deserializable sixth variant would keep the guard green. **The acceptance's STATED COVERAGE LIMIT — "reachable through the derived schema only" — already discloses exactly this.** Not a finding; the limit is honest and I could not exceed it.
- **The trace oracle is not vacuous.** Expectations at `e2e_golden.rs:640-650` and `:678-693` are hand-written from the declaration, not derived from the value under test; v2 genuinely gains `critic/revise`; `assert_ne!` at `:694` is backed by a real shape delta.
- **Builder's claimed executed RED: CORROBORATED-BY-CONSISTENCY, not VERIFIED.** I hold no `Edit`, so I could not re-execute the mutation. The pasted panic site `e2e_golden.rs:640:5` is exactly the `assert_eq!(trace_v1, …)` in HEAD bytes, and the reported left-hand `("critic/score","judge",{"candidates":…})` is precisely what `judge.json:8-11` emits. Consistent, but an executed re-derivation needs Sol.

### Executed by me
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-workflow -E 'test(hc1_declared_composite_spawn_trace) + test(shipped_composites_resolve_like_any_other) + test(golden_dag_event_log) + test(two_runs_identical)'` → **4 selected, 4 passed**, 213 skipped (non-zero selection confirmed).
- `cargo clippy -p hylla-workflow -p hylla-cli --all-targets -- -D warnings` → Finished, zero warnings.
- `cargo check -p hylla-fe-api --all-features --all-targets` → Finished (devserver bin built).
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets` → Finished.
- **Tiers NOT run by me, named:** `fmt --check`, doctests, `xtask size`, coverage, `pnpm test:e2e`. Absence is unmeasured-by-me, not green.

### Counts re-derived (reported only — DL-241, never a refutation ground)
Planner: `prod_symbols=18, prod_loc=520, test_loc=360, prod_files=10`.
Measured at `80923418` (`git show --numstat`): prod LOC added ≈ **443** (def.rs ~349 prod of +373 — `#[cfg(test)]` at `def.rs:647`; lib.rs +43; engine.rs +2/-10; cli +10; devserver +5; assets +34). Test LOC added ≈ **307** (e2e_golden +283, def.rs tests ~9, validate.rs +13, selector.rs +2 — validate/selector edits are entirely inside `mod tests`). Prod files touched = **7**. New/changed prod symbols ≈ **20**. Three planned prod files untouched: `app/src-tauri/src/settings_cmds.rs`, `crates/hylla-runtime/tests/production_compose.rs`, `crates/hylla-workflow/examples/kanban_demo.rs`.

### Recommended re-cut (for the planner, not applied)
One successor droplet owning **run-time composite asset admission + both transports together**, with an oracle that drives a composite declaration end to end over the real HTTP surface and the real Tauri IPC surface; plus a separate droplet for composite-instance hygiene (body-id namespacing under the reference id) whose oracle declares the SAME composite twice, and for output transparency (a downstream selector field-narrowing over a composite reference must not silently resolve `null`).

### Protocol
I received **no** instruction this session preferring shell tools over the built-ins — reporting its absence as required. All file reads via `Read`, all searches via `rg` (never `grep --no-ignore`). No source edits, no `docs/` writes, no `node.py`, no listening socket, no `python3 -c`/`-B -c`. Git read-only: `show`, `status`, `log`.
