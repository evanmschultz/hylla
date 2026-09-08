VERDICT: cut VERIFIED and CHANGED — the builder's premise 1 is half wrong.

## The finding that changes the cut

`crates/hylla-config/src/batch_budget.rs:1-71` is a **shipped operator-editable DEFINITION** (`EMBED_BATCH_DEFAULTS_TOML` const → `Layer::defaults` pushed as the LEAST-specific layer in `crates/hylla-cli/src/cmd/common.rs` `push_shipped_defaults`, ~:78-88), with a fail-loud resolver and `ConfigError::InvalidCap` on a non-positive value. Its own module doc states the rule: *"Hylla compiles NO batch number. The default lives in [the const], a definition a user may edit or replace… A compiled fallback would be unoverridable by declaration and is therefore forbidden even at the value we would pick."*

So a value in that layer is **overridable by declaration through the normal cascade precedence** and is NOT a DL-196 violation. The builder's "any value is a hardcode → refuse like `resolve_policy_root`" is the WRONG precedent for the numeric bounds. `resolve_policy_root` refuses because a policy-asset root is a *user-supplied input with nothing to default to*; a concurrency bound is a resource policy Hylla may ship a definition for.

`resolve_policy_root` (`data_dir.rs`, `MissingPolicyRoot`/`EmptyPathValue`, byte-verified) **does** refuse rather than default — the precedent is real, just not the applicable one here.

## Which of the six belongs where

| field | home | why |
|---|---|---|
| `spawn_concurrency` | `hylla-config` shipped definition | per-install resource bound |
| `step_concurrency` | `hylla-config` shipped definition | per-install resource bound |
| emitter capacity | `hylla-config` shipped definition | emitter lifetime is the DATABASE's (`lib.rs` `RunComposition::emitter` doc), so per-install, not per-run |
| `retry` (3 numbers) | `hylla-config` shipped definition | per-install policy |
| `step_cache_root` | `DataDirs::step_cache()` **method**, default under root | Hylla-owned derived state. `agent_runs()` doc states the criterion verbatim: *"Hylla-owned short-lived scratch state, NOT a user declaration — so it has a default under the root, unlike `resolve_policy_root`"*. `audit_db()`/`agent_runs()` are the two-instance precedent |
| `hook_seed` | **per-RUN CLI flag**, required, no default | `RunSpec.hook_seed` doc: *"Explicit (not derived) so a run can be byte-replayed by reusing the seed, and a fresh seed forces a conditional cache miss"*. A per-install value pins every run to one seed and destroys replay identity. Mirrors this module's own `--branch` refusal-not-default reasoning |

That splits the builder's `DG-2a` into two droplets with different oracles (a declaration channel with override precedence vs. a path derived from the root), and puts `hook_seed` in the wiring droplet, not config.

---

# DG-2a

- **id** `DG-2a` · **parent** `DG` · **structural_type** `droplet` · **kind** `build` · **lens** `null` · **risky** `false`
- **title**: `The workflow-run bounds are a shipped definition an operator overrides, not compiled numbers`
- **objective**: `SpawnerComposition and RunComposition take six caller-resolved declarations and hylla-cli can source none of them: a search for "concurrency" across crates/hylla-cli/src and crates/hylla-config/src returns zero. Five of them are per-install resource bounds. Give them a declaration channel on the batch_budget.rs pattern: a shipped operator-editable TOML definition const in hylla-config, a fail-loud resolver over the cascade, and the definition layer folded into the CLI's own shipped-defaults group so --config and env outrank it by ordinary precedence. Hylla compiles no number a user cannot override; it also invents none when the declared one is nonsense.`
- **blocked_by**: `["DG-SEAL"]` (complete; keep for convention)
- **paths**:
  - `crates/hylla-config/src/workflow_run.rs`
  - `crates/hylla-config/src/lib.rs`
  - `crates/hylla-cli/src/cmd/common.rs`
- **crates**: `["hylla-config", "hylla-cli"]`
- **acceptance**:
  1. `ORACLE: with NO operator config file, resolving the run bounds through the cascade the shipped hylla binary itself builds yields concrete values whose reported provenance is the shipped-definition layer; with an operator config file declaring different values for the same keys, resolving yields the OPERATOR's values and reports the file as their provenance. One observable serves both arms: the resolved bounds plus the layer that supplied them. A definition const that exists but is never folded into the binary's own cascade fails this.`
  2. `GUARD, can only say NO: a concurrency or buffer bound resolving to less than one, in ANY layer including the shipped definition, is a typed refusal naming the offending key, never coerced to a working value and never treated as unlimited (NO SILENT CAPS).`
  3. `GUARD, can only say NO: a negative retry number in any layer is a typed refusal naming the key. Zero retries is a legitimate declaration and is NOT refused - RetryPolicy::none() is a real policy, so a guard rejecting zero here would refuse a declaration the engine supports.`
- **validation_plan**:
  - `NARROWEST: CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-config -p hylla-cli. RUN ANY -E FILTER ONCE AND CHECK THE SELECTED COUNT before writing it anywhere - the bar is LITERAL, -E 'test(a|b)' selects ZERO, the union is 'test(a) + test(b)'.`
  - `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-config -p hylla-cli --all-targets -- -D warnings. Tests and fmt pass while -D warnings reddens the gate.`
  - `REUSE the existing ConfigError variants (MissingKey, InvalidCap). If a NEW ConfigError variant proves unavoidable, additionally run CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --workspace --all-targets --all-features - a per-crate check is blind to the devserver bin, which is gated required-features = ["devserver"].`
  - `FALSIFIER (clause 1) - MUTATION: delete the new definition layer's push from the CLI's shipped-defaults group, leaving the const and the resolver in place. STATE LEFT: a definition that exists in the source and reaches no binary - the unlocked-hardening shape. OBSERVED BY: the no-operator-file arm, which now gets a missing-key refusal instead of the shipped values. REACHABLE BY THAT CLAUSE'S OWN INSTRUMENT because the arm resolves through the binary's own cascade builder, not a hand-assembled one. STAYS GREEN: the override arm, since an operator file still supplies the keys - which is exactly what makes the two arms discriminate.`
  - `FALSIFIER (clause 2) - MUTATION: loosen the positivity check to admit zero. STATE LEFT: a declared step concurrency of zero accepted, scheduling no steps. OBSERVED BY: the guard's zero-value case, whose instrument is a cascade carrying an edited definition string. STAYS GREEN: clause 1, whose values are positive - so this is detection, not collateral.`
- **unknowns**:
  - `KEY PREFIX HAZARD, CHECK BEFORE CHOOSING ONE: batch_budget.rs's module doc records that its definition keypath had to stay OUTSIDE models.* because models::algo_probe_keys decides whether an algorithm is configured AT ALL by probing for the EXISTENCE of any models.<algo>.* key, so a defaults layer under that prefix makes every install look configured. Before settling on a workflow.* prefix, search for any resolver that decides CONFIGURED-AT-ALL by probing the existence of a key under it. If one exists, pick a prefix that cannot be mistaken for a user declaration and say so in the module doc.`
  - `Four hosts build cascades with the shipped defaults layers (hylla-cli common.rs, hylla-mcp, hylla-fe-api api.rs + devserver bin, app/src-tauri hylla.rs). Only the CLI runs a workflow, so only common.rs needs the new layer - but confirm no other host resolves the new keys before leaving them unpushed there.`
- **context_blocks**:
  - `{kind: code, ref: "crates/hylla-config/src/batch_budget.rs", anchor_state: "existing", anchor_text: "pub const EMBED_BATCH_DEFAULTS_TOML: &str", importance: critical, label: "THE PATTERN TO COPY: shipped operator-editable definition const + fail-loud resolver + InvalidCap on a non-positive value. Its module doc states why a compiled fallback is forbidden and a definition layer is not."}`
  - `{kind: code, ref: "crates/hylla-cli/src/cmd/common.rs", anchor_state: "existing", anchor_text: "fn push_shipped_defaults", importance: critical, label: "the folded shipped-definitions layer group the new definition joins; its docstring already explains that shipped definitions live IN the shared cascade so --config and env override them by the same precedence as every other key"}`
  - `{kind: code, ref: "crates/hylla-config/src/lib.rs", anchor_state: "existing", anchor_text: "InvalidCap { key: String, value: i64 }", importance: high, label: "the existing keyed refusal to reuse rather than mint a new variant"}`
  - `{kind: code, ref: "crates/hylla-runtime/src/lib.rs", anchor_state: "existing", anchor_text: "pub struct SpawnerComposition", importance: high, label: "the consumer: every field a caller-resolved declaration. spawn_concurrency lives here; step_concurrency, emitter and retry on RunComposition below it."}`
  - `{kind: code, ref: "crates/hylla-workflow/src/engine.rs", anchor_state: "existing", anchor_text: "pub struct RetryPolicy", importance: high, label: "the three declared retry numbers, and RetryPolicy::none() proving zero retries is a legitimate declaration the guard must not refuse"}`
  - `{kind: code, ref: "crates/hylla-workflow/src/event.rs", anchor_state: "existing", anchor_text: "pub fn new(db: SettingsDb, capacity: usize) -> Self", importance: medium, label: "the emitter capacity this definition supplies"}`
- **sizing**: `{prod_symbols: 3, prod_loc: 95, test_loc: 130, prod_files: 3}`
- `require_children_complete: false` · `target_id: null` · `qa_phase: null` · `outcome: null`

---

# DG-2b

- **id** `DG-2b` · **parent** `DG` · **structural_type** `droplet` · **kind** `build` · **lens** `null` · **risky** `false`
- **title**: `The step-result cache has a resolved home under the data root`
- **objective**: `RunComposition takes a step_cache_root and DataDirs has no accessor for one, so no caller can name it. It is Hylla-owned derived state, not a user declaration, so it follows audit_db() and agent_runs() rather than resolve_policy_root: an additive method deriving a path from the already-resolved root. It must NOT follow a corpus db override off-root, and it must not share the run tree, whose contents are short-lived while a cache is not.`
- **blocked_by**: `["DG-SEAL", "DG-2a"]`
  - *(ordering reason: both run `cargo nextest run -p hylla-config`; the commands are NOT disjoint, so this is serial work, not parallel)*
- **paths**: `["crates/hylla-config/src/data_dir.rs"]`
- **crates**: `["hylla-config"]`
- **acceptance**:
  1. `ORACLE: with a corpus-db override pointing outside the data root, the resolved step-cache path still lies under the resolved root and reports under-root provenance. The corpus override moves the CORPUS db only; derived Hylla state must not follow it off-root.`
  2. `GUARD, can only say NO: the step-cache path is neither equal to nor nested inside the agent run-tree path, so cache entries cannot be reclaimed by run-tree cleanup.`
  3. `GUARD, can only say NO: adding the accessor breaks no existing literal DataDirs construction anywhere in the workspace - it is additive, exactly as the two sibling accessors' docstrings require.`
- **validation_plan**:
  - `NARROWEST: CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-config`
  - `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-config --all-targets -- -D warnings`
  - `Clause 3's instrument is CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --workspace --all-targets --all-features - a method addition cannot break a struct literal, so this clause is cheap, and running it is what makes "additive" a checked word rather than an asserted one.`
  - `FALSIFIER (clause 1) - MUTATION: derive the step-cache path from the resolved corpus db's parent directory instead of from the root. STATE LEFT: an install whose corpus override points at a shared volume silently scatters cache entries beside it. OBSERVED BY: the override case, whose instrument is a cascade carrying a corpus-db override - the path now falls outside the root and the provenance is wrong. STAYS GREEN: the no-override case, where root and corpus parent coincide, which is precisely why the override case is the discriminating one.`
  - `FALSIFIER (clause 2) - MUTATION: place the step cache inside the run-tree directory. STATE LEFT: rundir GC eats completed step results, so a resume re-runs steps it already paid for. OBSERVED BY: the nesting guard. STAYS GREEN: clause 1, since the path is still under the root - so the two clauses do not collapse into one.`
- **unknowns**: `[]`
- **context_blocks**:
  - `{kind: code, ref: "crates/hylla-config/src/data_dir.rs", anchor_state: "existing", anchor_text: "pub fn agent_runs(&self) -> ResolvedPath {", importance: critical, label: "THE PATTERN AND THE RULING: its docstring states that Hylla-owned scratch has a default under the root UNLIKE resolve_policy_root, and that it is derived from the root and never from the corpus db because a db_path override moves the CORPUS only"}`
  - `{kind: code, ref: "crates/hylla-config/src/data_dir.rs", anchor_state: "existing", anchor_text: "pub fn resolve_policy_root(cascade: &crate::Cascade)", importance: high, label: "the CONTRASTING precedent - refuses with a typed error rather than defaulting, because a policy-asset root is a user input with nothing to default to. This droplet is deliberately NOT that case."}`
  - `{kind: code, ref: "crates/hylla-runtime/src/lib.rs", anchor_state: "existing", anchor_text: "pub struct RunComposition", importance: high, label: "the consumer; step_cache_root's field doc states cache survives a run while a RunDir does not - the reason for clause 2"}`
- **sizing**: `{prod_symbols: 1, prod_loc: 20, test_loc: 60, prod_files: 1}`
- `require_children_complete: false` · `target_id: null` · `qa_phase: null` · `outcome: null`

---

# DG-2c

- **id** `DG-2c` · **parent** `DG` · **structural_type** `droplet` · **kind** `build` · **lens** `null` · **risky** `true`
- **status** `blocked` ← **set at mint. See the cross-cascade section below.**
- **title**: `hylla workflow run drives the admitted definition and reports what it did`
- **objective**: `The handler admits the capability, loads the declared definition out of settings and RETURNS IT - its own module doc says execution lives elsewhere. Compose the spawner and the run over the now-resolvable declarations and drive the admitted run to a terminal disposition, reporting the run id and that disposition. Admission stays FIRST, before any db beyond audit is opened and before anything is assembled. The spawn-scoped half of the route table is supplied EMPTY by this droplet and its absence is LOUD, not papered over - see the residual clause.`
- **blocked_by**: `["DG-SEAL", "DG-2a", "DG-2b"]`
- **paths**:
  - `crates/hylla-cli/src/cmd/workflow.rs`
  - `crates/hylla-cli/src/cmd/mod.rs`
  - `crates/hylla-cli/src/report.rs`
  - `crates/hylla-cli/tests/workflow_run_executes.rs`
- **crates**: `["hylla-cli"]`
- **acceptance**:
  1. `ORACLE: a Rust integration test driving the REAL binary over its command surface, against a temp data dir, with a capability minted for a known run id, finds that the run id the command's own JSON report names has workflow event rows in settings - a start row and a terminal row - and that the report names a terminal disposition. The JOIN is the observable: the identity the operator is told about is the identity the durable log carries. Neither half alone discriminates - a fabricated report leaves the log empty, and rows under an id the operator never sees are unusable. Driving the real binary is the narrowest instrument that can see this, because the property is that the SHIPPED command does it.`
  2. `GUARD, can only say NO: with a route declared in settings and no spawn-scoped half supplied, the command fails loud with a typed refusal that NAMES the agent type it could not supply, and no run is driven. Synthesizing that half would be compiled-in policy; refusing is the only alternative.`
  3. `GUARD, can only say NO: an unadmitted or empty capability still refuses, and refuses BEFORE anything is composed, spawned, or written outside audit.`
  4. `GUARD, can only say NO: the presented capability value appears in no report, no log line, no error message and no error source anywhere in the chain. It is secret-class.`
  5. `GUARD, can only say NO: the replay seed is a REQUIRED operator argument with no default. A compiled seed pins every run to one replay identity and silently poisons the conditional cache across unrelated runs; an absent one is a typed refusal, exactly as this module already refuses an empty branch rather than defaulting it.`
- **validation_plan**:
  - `NARROWEST: CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-cli. RUN ANY -E FILTER ONCE AND CHECK THE SELECTED COUNT first - the bar is LITERAL and a zero-selection filter reports a pass.`
  - `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-cli --all-targets -- -D warnings`
  - `DATA-DIR HAZARD, LOAD-BEARING: the test MUST pin an explicit data dir into a --config file and MUST assert HYLLA_DATA_DIR is unset, as the existing in-module tests already do. A spawned process without that pin opens the developer's REAL settings db - this has already migrated real state once in this repo.`
  - `FALSIFIER (clause 1) - MUTATION: restore the early return so the handler loads the definition and returns it without composing or driving. STATE LEFT: the shipped command reporting success while running nothing - today's behaviour exactly. OBSERVED BY: the join - the reported id has no event rows, because nothing emitted any. REACHABLE BY THAT CLAUSE'S OWN INSTRUMENT because the instrument reads the settings log after the real binary exits, not the handler's return value. STAYS GREEN: every admission and definition-loading assertion, which is why the event join and not the resolved identity is the discriminating observation.`
  - `FALSIFIER (clause 2) - MUTATION: pre-populate the spawn-scoped map with a synthesized entry keyed by every persisted route's agent type. STATE LEFT: a run spawning an agent under a prompt and identity nobody declared - the compiled-in policy HYLLA forbids. OBSERVED BY: the declared-route arm, which now drives a run instead of refusing and naming the agent type. STAYS GREEN: clause 1's route-free arm, which has no persisted row and is unaffected - so this is detection, not collateral. This mutation is confined to this droplet's own paths.`
  - `FALSIFIER (clause 3) - MUTATION: move the admission call after the settings open and the composition. STATE LEFT: an unauthorized caller learns from the error shape whether a definition exists, and touches state before authority is checked. OBSERVED BY: the refusal arm asserting the typed admission error is what comes back and that no event rows exist for the requested id. STAYS GREEN: clauses 1 and 2, which run under a minted capability.`
- **unknowns**:
  - `RESIDUAL, DECLARED RATHER THAN DESIGNED AWAY: with the spawn-scoped map empty, this command can drive only definitions whose route table is empty. A definition containing an agent node whose type has no persisted route will reach a terminal FAILED disposition rather than COMPLETED, and clause 1 must assert a terminal disposition is reported, NOT that it is Completed. The product capability - a workflow that actually spawns an agent - stays unreachable until DG-2d lands. Any node downstream that seeds an agent route makes clause 2's refusal the observed behaviour of this command, and that is a real ordering consequence for the cascade, not a defect in this droplet.`
  - `Confirm the definition validator's treatment of a graph with no agent leaf before choosing the fixture: if an empty or leafless graph is refused, the route-free arm must use a definition whose agent type has no persisted route, and the expected disposition is Failed.`
- **context_blocks**:
  - `{kind: code, ref: "crates/hylla-cli/tests/serve_audit_wired.rs", anchor_state: "existing", anchor_text: "CARGO_BIN_EXE_hylla", importance: critical, label: "THE EXECUTED PRECEDENT for driving the real binary from a Rust integration test - runs in the normal cargo suite, no browser, no port, no devserver"}`
  - `{kind: code, ref: "crates/hylla-cli/src/cmd/workflow.rs", anchor_state: "existing", anchor_text: "Admission is separate from execution: this handler returns the resolved", importance: critical, label: "the module doc stating the defect in as many words; it and the surrounding sentences must be rewritten to describe what the handler then does"}`
  - `{kind: code, ref: "crates/hylla-runtime/src/lib.rs", anchor_state: "existing", anchor_text: "pub async fn run_admitted(", importance: critical, label: "THE ENTRY POINT to call after admission. Its docstring records that the durable evidence a run happened is the settings event log the emitter writes, not the return value - which is why clause 1's oracle reads the log."}`
  - `{kind: code, ref: "crates/hylla-runtime/src/routes.rs", anchor_state: "existing", anchor_text: "pub async fn resolve_route_table(", importance: critical, label: "checks EVERY persisted row for its caller half BEFORE lowering any, and refuses naming the unsupplied key - clause 2's refusal comes from here, not from new code"}`
  - `{kind: code, ref: "crates/hylla-settings/src/event_log.rs", anchor_state: "existing", anchor_text: "pub async fn events_after(", importance: critical, label: "the oracle's read: takes an optional run id filter, so the test queries exactly the minted run"}`
  - `{kind: code, ref: "crates/hylla-cli/src/report.rs", anchor_state: "existing", anchor_text: "The declaration's human-facing name.", importance: high, label: "the Workflow report variant that today carries only the resolved identity; it gains the run id and disposition, and must keep carrying neither the definition body nor the capability"}`
  - `{kind: code, ref: "crates/hylla-cli/src/cmd/mod.rs", anchor_state: "existing", anchor_text: "Commands::Workflow { action } => match action {", importance: high, label: "the dispatch arm that destructures the handler's return into the report - it changes with the return type, which is why it is in paths"}`
  - `{kind: code, ref: "crates/hylla-workflow/src/engine.rs", anchor_state: "existing", anchor_text: "pub hook_seed: u64,", importance: high, label: "the RunSpec field whose doc states the seed is explicit so a run can be byte-replayed and a fresh seed forces a cache miss - clause 5's reason"}`
- **sizing**: `{prod_symbols: 3, prod_loc: 100, test_loc: 170, prod_files: 3}`
- `require_children_complete: false` · `target_id: null` · `qa_phase: null` · `outcome: null`

---

# DG-2d — the cross-cascade one

- **id** `DG-2d` · **parent** `DG` · **structural_type** `droplet` · **kind** `build` · **lens** `null` · **risky** `true`
- **status** `blocked` ← **set at mint**
- **title**: `A route's spawn-scoped half comes from the operator's stored declarations, or the run refuses`
- **objective**: `No production code anywhere in the workspace constructs a SpawnInputs - the only constructors are inside hylla-runtime test modules. It is the unowned half of every route: the prompt text, the spawn identity, the live tool schemas, the credentials. Give it a production producer in the assembly crate, keyed by agent type, whose prompt text is the operator's STORED template rendered - never a string this crate chose. A route whose declarations are incomplete is a typed refusal naming the agent type.`
- **blocked_by**: `["DG-SEAL", "DG-2c"]`
  - *(in-cascade edge: shares `crates/hylla-cli/src/cmd/workflow.rs` with DG-2c, which must land the empty-map call site first, and both validate `-p hylla-cli`)*
- **paths**:
  - `crates/hylla-runtime/src/routes.rs`
  - `crates/hylla-runtime/Cargo.toml`
  - `crates/hylla-cli/src/cmd/workflow.rs`
- **crates**: `["hylla-runtime", "hylla-cli"]`
- **acceptance**:
  1. `ORACLE: EDITING the stored prompt body in settings.db changes the task text the producer yields for that agent type - the yielded text is the rendering of the body as stored, byte for byte. An operator who edits a template and re-runs gets the edited prompt. A producer that yields the same text before and after the edit fails this, whatever it renders from.`
  2. `GUARD, can only say NO: a persisted route whose agent type has no stored template is a typed refusal naming that agent type. There is no fallback body, no generic template, and no other profile's body silently substituted.`
  3. `GUARD, can only say NO: no credential VALUE is read from, or written to, settings on this path. A declared key NAME resolves from the environment at spawn time onto a spawn-scoped clone, exactly as the existing spawn-time key resolution does.`
  4. `GUARD, can only say NO: the render path leaks no allocation to obtain a static lifetime for a stored body. A body's lifetime is the read's. A producer that satisfies clause 1 by leaking each rendered body leaks once per spawn and is refused here.`
- **validation_plan**:
  - `NARROWEST: CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime -p hylla-cli`
  - `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-runtime -p hylla-cli --all-targets -- -D warnings`
  - `Clause 1's instrument is a REAL on-disk settings.db: write a template, render, edit the row, render again, compare. An in-memory double proves nothing about a stored body.`
  - `Clause 4's instrument is a source scan of the producer and render path for leak-to-static constructions with NO allowlist. STATED COVERAGE LIMIT: this is a syntax recogniser. A leak reached through a helper in another crate, a macro, or a re-exported alias evades it. It does not cover a leak performed by code this droplet does not touch.`
  - `FALSIFIER (clause 1) - MUTATION: bind the task text to a constant string in the producer, ignoring the stored row. STATE LEFT: an operator edits a template and the spawned agent receives text nobody declared - the compiled-in prompt policy HYLLA forbids. OBSERVED BY: the before/after comparison across the edit, which now returns identical text. REACHABLE BY THAT CLAUSE'S OWN INSTRUMENT because the instrument compares two renders across a real row edit, not a single render against an expected value. STAYS GREEN: clause 2, since a missing template still has no row to render.`
  - `FALSIFIER (clause 2) - MUTATION: fall back to any other stored template when the agent type has none. STATE LEFT: an agent spawned under a prompt written for a different purpose, silently. OBSERVED BY: the missing-template arm, which now yields inputs instead of a named refusal. STAYS GREEN: clause 1, whose template exists.`
  - `DEP NOTE FOR ORCH: this producer needs the prompt registry, and hylla-runtime does not depend on hylla-llm today. That is a WORKSPACE-INTERNAL path dependency between crates already in this workspace, which DL-259 permits a builder to add inside a droplet whose paths names the manifest - hence crates/hylla-runtime/Cargo.toml is in paths. It is NOT a new external dep, needs no version, no ledger row and no licence question. It IS a build-ordering event.`
- **unknowns**:
  - `The producer's shape depends on the Template API that cascade 37 PG-B7 lands. If PG-B7 changes the registry lookup signature, re-derive it from the bytes before writing; do not write against the API described here.`
  - `Whether the prompt lookup key for an agent type is node-type x action x profile as the registry requires, or a workflow-scoped key, is unsettled and is the first thing to derive.`
- **context_blocks**:
  - `{kind: code, ref: "crates/hylla-runtime/src/routes.rs", anchor_state: "existing", anchor_text: "pub struct SpawnInputs {", importance: critical, label: "the six per-spawn fields; task_text's own doc says it is rendered by the caller from the prompt registry and never synthesized here, where a fallback would be compiled-in policy"}`
  - `{kind: code, ref: "crates/hylla-runtime/src/routes.rs", anchor_state: "existing", anchor_text: "pub async fn resolve_route_table(", importance: critical, label: "the consumer keyed by agent type; extra keys naming no persisted route are ignored, so the producer may yield a superset"}`
  - `{kind: code, ref: "crates/hylla-llm/src/prompts/mod.rs", anchor_state: "existing", anchor_text: "pub body: &'static str", importance: critical, label: "THE KEYSTONE. A stored body is a String, so it cannot become a Template without leaking - which clause 4 forbids. This is what cascade 37 PG-B7 changes, and why this droplet is blocked."}`
  - `{kind: code, ref: "crates/hylla-runtime/src/lib.rs", anchor_state: "existing", anchor_text: "pub struct SpawnerComposition", importance: high, label: "spawn_inputs is the field this producer fills; its doc: absent for a persisted route is a typed refusal, never a synthesized spawn"}`
  - `{kind: code, ref: "crates/hylla-runtime/src/upstream.rs", anchor_state: "existing", anchor_text: "pub fn probe_upstream_tools(", importance: high, label: "already in-crate: pin_tools can be probed here, so that field is not a further unowned seam"}`
  - `{kind: code, ref: "crates/hylla-harness/src/seed.rs", anchor_state: "existing", anchor_text: "pub enum SpawnCredentials {", importance: high, label: "the three credential arms; the None arm's doc states when it is valid, which is clause 3's boundary"}`
- **sizing**: `{prod_symbols: 2, prod_loc: 95, test_loc: 150, prod_files: 2}`
- `require_children_complete: false` · `target_id: null` · `qa_phase: null` · `outcome: null`

### How DG-2d encodes the PG-B7 dependency — all three instruments, with the residual

`node.py block` refuses a blocker outside the cascade dir, so `blocked_by` cannot carry it. Use all three, each doing a different job:

1. **`status: "blocked"` — the MECHANICAL instrument, and the load-bearing one for scheduling.** The dispatch set is derived from `status` + `blocked_by`; a `blocked` status keeps the node out of it with no edge required. This is the only one a dispatch derivation actually reads.
2. **A comment at mint — the WHY and the UNBLOCK TEST**, because a status word carries no reason and the next reader has none. Exact body to record:
   > `CROSS-CASCADE DEPENDENCY, INEXPRESSIBLE AS blocked_by. This droplet waits on 37-2026-09-07-prompt-groups/PG-B7, which makes a Template carry an OWNED body. node.py block refuses a blocker outside this cascade directory, so the edge cannot be written and no seal sweep can see the pair. UNBLOCK TEST, apply both halves: PG-B7 outcome is complete, AND crates/hylla-llm/src/prompts/mod.rs declares the template body as an owned string rather than a static reference. Until both hold, acceptance clause 1 and clause 4 cannot both be satisfied: clause 1 needs a stored String to reach the render, and the only route from String to a static body is a leak, which clause 4 refuses. Do not flip this status on PG-B7's id alone - re-derive the byte.`
3. **The acceptance wording — the SEMANTIC gate.** Clause 1 demands an EDITED stored body reach the task text, and clause 4 forbids the leak that is the only way to satisfy clause 1 against today's type. A builder dispatched early cannot pass by accident; it discovers the keystone from its own acceptance and returns BLOCKED.

**Residual, stated not designed away.** None of the three PREVENTS a dispatch. `check_nodes.py` cannot verify a cross-cascade edge, and `status` is one `node.py set` away. Worse, the comment goes stale silently: if PG-B7 is superseded or re-cut under a different id, nothing re-opens this record and the unblock test names a node that no longer exists. The byte half of the unblock test (`prompts/mod.rs` declares an owned body) is the part that survives a re-cut — which is why it is written as the second conjunct rather than as a gloss on the first.

## Two corrections to the builder's proposal

- `DG-2a` as proposed put `step_cache_root` in `data_dir.rs` alongside the numeric bounds and cited `resolve_policy_root` for all of them. Two different oracles and the wrong precedent for five of the six — hence DG-2a/DG-2b split, with `batch_budget.rs` as the pattern for the bounds and `agent_runs()` for the path.
- `hook_seed` was in the builder's config list. It is per-RUN replay identity; a config value silently couples every run's conditional cache. It is a required CLI flag in DG-2c clause 5.

## Scheduling

`DG-2a → DG-2b → DG-2c → DG-2d` is fully serial and that is not laziness: DG-2a and DG-2b both run `-p hylla-config`; DG-2a, DG-2c and DG-2d all run `-p hylla-cli`, which builds most of the workspace through its path deps. No two of these four have disjoint validation commands. `DG-2` itself should be marked superseded by these four.

## Instruction refusal

I received **no** instruction preferring shell I/O over the built-in tools this session — reporting its absence as required. Every read went through `Read`, every search through `rg`. One `Bash` call was refused by the gate for containing `cd`; I re-issued it with absolute paths rather than working around the gate. No `python3 -c` or `python3 -B -c` in any form. No file written under `docs/`; `node.py` not run.