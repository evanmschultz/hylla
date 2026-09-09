VERDICT: REFUTED

**FAMILY-DISCLOSURE (DL-140):** running as the Opus falsification FALLBACK, not Sol. Same family as builders. Independent lens NOT obtained.

**Graphify commands run:** `graph_stats`; `query_graph "workflow Node primitives HookKind reduce judge fusion"` (depth 3); `query_graph "Node variant agent parallel pipeline conditional loop workflow definition serde"` (depth 2). Located `def.rs`, `hooks.rs`, `engine.rs`, `fusion/`, `audit_agent.rs`; then read bytes.

---

## VIOLATIONS

### 1. BLOCKING — `judge` and `fusion` ARE compiled `Node` primitives
`/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/def.rs:115` and `:123` declare `Node::Judge` and `Node::Fusion` as serde-tagged variants of the `Node` enum. The crate's own docstring at `def.rs:95-97` concedes it:

> `/// The seven node kinds, internally tagged by kind — INV-209 admits FIVE`
> `/// primitives, so judge/fusion owe a move to definition assets.`

**Discrimination: (a) VIOLATION.** These are not a fixed structural vocabulary. Proof they add nothing structural — `engine.rs:961-968` executes both by delegating to the *same* `run_leaf` the `Agent` variant uses, with a hardcoded `agent_type` string:
```rust
Node::Judge { id, inputs } => { … run_leaf(ctx, key, "judge".into(), inputs, …) }
Node::Fusion { id, inputs } => { … run_leaf(ctx, key, "fusion".into(), inputs, …) }
```
So `Judge`/`Fusion` are byte-for-byte equivalent to `Agent { agent_type: "judge" }`. They enlarge the compiled vocabulary while supplying zero capability.

**Counterexample:** a user wants a `critic` composite. They cannot declare it; `#[serde(tag="kind", deny_unknown_fields)]` rejects `"kind": "critic"` at deserialize. Recompile required — exactly what DL-196 forbids.
**Conformant would be:** delete both variants; ship `judge`/`fusion` as `WorkflowDefinition` JSON assets composed from `agent`/`parallel`/`pipeline`, so a user's `critic` is the same kind of thing.

### 2. BLOCKING — the audit failure taxonomy is a CLOSED compiled enum
`crates/hylla-workflow/src/audit_agent.rs:87-93`: *"The CLOSED MAST failure-mode taxonomy — 3 categories, 14 modes"*, `pub enum FailureMode`, with `FailureMode::ALL: [FailureMode; 14]` at `:128`. The agent prompt at `:1408-1409` hardcodes *"classified ONLY into the closed 14-mode taxonomy (FM-1.1..FM-3.3)"*, and `:1499` asserts `ALL.len() == 14`.

HYLLA §1 requires the taxonomy be *the DECLARED one*, with MAST as a *user-replaceable DEFINITION*.

**Discrimination: (a) VIOLATION.** Contrast with a genuine (b): `FailureMode::ALL` co-derived with the enum is a correct *enforcement* pattern for whatever vocabulary is loaded — but here the vocabulary itself is compiled, and the prompt text embedding `FM-1.1..FM-3.3` means even editing the enum is not enough.
**Counterexample:** a user running a research-writing workflow wants `FM-4.1 CitationFabrication`. No settings row, no definition field reaches it. The classifier will silently force-fit it into one of 14, or drop it.
**Conformant would be:** a taxonomy loaded from settings.db/a definition asset (id, code, label, category), MAST seeded as the default rows, with the prompt rendered *from* those rows.

### 3. MAJOR — hook kinds are a closed compiled set, and two of three are unreachable from any definition
`crates/hylla-workflow/src/hooks.rs:71-78`: `pub enum HookKind { Predicate, FanOut, Reduce }`.

Worse than closed — it is not a registry at all. `WorkflowDefinition` (`def.rs:42-51`) carries **no hook field**. The only hook a definition can express is `Arm.predicate` (`def.rs:90`), an inline JS string. Measured:
```
rg -n "HookKind::FanOut|HookKind::Reduce|HookKind::Predicate" crates/ --no-ignore -g '*.rs' | rg -v hooks.rs
→ engine.rs:1024  .invoke(HookKind::Predicate, expr, input)
→ def.rs:81 (rustdoc only)
```
`rg -n "invoke\(" crates/hylla-workflow/src/engine.rs` → exactly one hit, `:1024`.

`HookKind::FanOut` and `HookKind::Reduce` have **zero production call sites**. (SUSPECTED, grep-based — a `dyn`/macro path could evade a syntax recogniser; VERIFIED is only that no literal reference exists.)

**Discrimination: (a) VIOLATION** on the registry rule, plus a YAGNI finding: two compiled variants with no reachable caller.
**Counterexample:** a user declares a dynamic fan-out producer over a query result. There is no definition field to attach it to.

### 4. MAJOR — sandbox caps are compiled, and the docstring states the opposite
`hooks.rs:95-97` claims:
> `/// callers tune per workflow when a hook legitimately needs`
> `/// more — NO SILENT CAP, the value is always explicit + reported on trip.`

The sole production hook invocation is `engine.rs:1085`:
```rust
let rt = HookRuntime::new(HookLimits::default(), seed);
```
`HookLimits::default()` (`hooks.rs:124-134`) fixes `memory_bytes = 8 MiB`, `max_stack_bytes = 256 KiB`, `ops_budget = 5_000_000`, `gc_threshold_bytes = 1 MiB`, `deadline = 1000 ms`. No workflow-definition field, no settings row, reaches them.

**This is a docstring contradicting its implementation — MAJOR by itself.** "Callers tune per workflow" is false: there is one caller and it does not tune. The cap is not *silent* (the trip is typed and names the value, `hooks.rs:146-177` — that half is correct), but it is *undeclarable*.
**Counterexample:** a conditional predicate over a large resolved `inputs` payload exceeding 1000 ms trips `DeadlineExceeded`. Recompile is the only remedy.

### 5. MAJOR — a new harness needs a recompile
`crates/hylla-runtime/src/routes.rs:278-288`:
```rust
match row.kind.as_str() {
    "claude" => Ok(HarnessKind::Claude),
    "codex"  => Ok(HarnessKind::Codex),
    "omp"    => Ok(HarnessKind::Omp),
    _ => Err(RuntimeError::UnknownHarnessKind { … }),
}
```
`HarnessKind` (`crates/hylla-harness/src/adapters/mod.rs:88-96`) is closed; `adapter_for` (`:252-258`) is an exhaustive match over three compiled adapter modules (`adapters/claude.rs`, `codex.rs`, `omp.rs`).

HYLLA §1: *"Harnesses change fast, so nothing about them is compiled in — a new harness needs a definition, never a recompile."*

**Discrimination: (a) VIOLATION**, but a *partially mitigated* one, and the docstring at `routes.rs:270-274` is honest about the trade — the column is stored verbatim and the refusal is fail-loud and names the rejected label, rather than substituting a wrong adapter. The refusal half of the claim ("HARD-FAILS passing the real error up") **holds here**; the declaration half does not.
**Conformant would be:** the adapter's actual work — appending `--settings <path> --mcp-config <path> --strict-mcp-config` (`adapters/claude.rs:94-105`, per `defaults.rs:74`) — expressed as the user-written argv placeholders §1 already specifies, so a fourth harness is a settings row.

### 6. MAJOR — ingest concurrency is not declarable
`crates/hylla-ingest/src/pipeline.rs:78-82` `default_concurrency()`. The knob lives on `struct IngestRunOptions` (`:423-428`) which is **private** (no `pub`), and all four public entry points hardcode `concurrency: default_concurrency()` (`:585`, `:618`, `:649`, `:685`). Only in-crate tests vary it (`:2198` = 1, `:2216` = 8).

The docstring at `:76-77` concedes it: *"the sensible default absent a tuned config key (no `hylla-config` dependency in this crate today)."*

HYLLA §10 (hylla-ingest): *"every concurrency bound MUST be DECLARED, never a compiled constant a user cannot override."*

**Discrimination: (a) VIOLATION.** Severity held at MAJOR, not BLOCKING: `pipeline.rs:2178-2179` locks report byte-identity across concurrency 1 vs 8, so no correctness or data-safety risk rides on it — it is a pure performance knob.

### 7. MAJOR — fusion path selection is a compiled boolean, and `fuse()` has no engine caller
`crates/hylla-workflow/src/fusion/mod.rs:296-302`:
```rust
if cfg.bage_unit_level { return fuse_bage(…).await; }
fuse_naive(…).await
```
Two compiled algorithms behind one flag is not `docs/PLATFORM_VISION.md:202-204`'s *"users can design their own fusion/judge compositions"* — a user can pick one of two, not compose a third.

Compounding: `rg -n "fusion::fuse|fuse\(" crates/ --no-ignore -g '*.rs'` returns no production caller outside `fusion/mod.rs` (all hits are `refuse`/`defuse` substrings in `hylla-mcp`). Meanwhile `Node::Fusion` (`engine.rs:965`) spawns an agent named `"fusion"` and never enters this module. So the compiled composite is *both* a policy violation *and* apparently unwired from the engine. (Caller-absence is SUSPECTED — grep only.)

---

## WHERE THE CODE IS CONFORMANT (cited)

- **`reduce` is correctly a `HookKind`, not a `Node` variant.** `hooks.rs:77` `HookKind::Reduce`; the `Node` enum (`def.rs:103-170`) has no `Reduce` arm. VERIFIED.
- **Embedding provider/model/dimension are fully declared; Hylla picks none.** `crates/hylla-config/src/models.rs:235` `embedding_dim: Option<Resolved<NonZeroU32>>`, `:279-283` `require_embedding_dim` fail-loud, `:42` `InvalidEmbeddingDim` on ≤ 0. Locked by `models.rs:880-891` — `missing_model_key_is_a_loud_missing_key` and `absent_algo_is_a_loud_missing_key_never_a_default_model` both assert `ConfigError::MissingKey`, never a substituted default. Every `text-embedding-3-*` literal in the tree is inside a test or fixture string, never a production fallback. This is the invariant working as specified.
- **`HarnessProfile` is data, not compiled policy.** `crates/hylla-harness/src/defaults.rs:82-110` returns a struct of `cmd`/`headless_cmd`/`args`/`env`/`timeout_ms`/`api` — the constants (`CLAUDE_DEFAULT_MODEL:27`, `OMP_DEFAULT_MODEL:33`) are default *values* inside a replaceable record, which is (b), the correct pattern. Module docstring `:1-3` states it correctly.
- **`FusionConfig` is the right shape.** `fusion/mod.rs:85-93` — serde-deserialized with `#[serde(default = "default_evidence_bytes")]`, so the constant is a *fallback for an absent declaration*, not an unreachable compile-time policy. Clean (b).
- **`loop.max_iterations` is fail-loud, never defaulted.** `def.rs:159-169` keeps it `Option` *at the serde layer only* so the validator can reject absence as a typed error; `engine.rs:985-990` re-checks post-validate and raises `EngineError::CorruptDefinition` rather than panicking or defaulting to unbounded. Textbook fail-loud.
- **The quickjs unsafe-memory-band rejection is (b), not a violation.** `hooks.rs:105-112` + `HookError::UnsafeMemoryLimit` (`:141-153`). HYLLA §3 explicitly authorizes it as a *safety constraint*, and the docstring correctly labels it temporary and "not a byte floor". A compiled refusal band protecting against a proven host SIGSEGV is the correct enforcement mechanism.
- **Hook errors are typed and name the cap that fired.** `hooks.rs:154-177` — each guardrail its own variant carrying the value. The "HARD-FAILS passing the real error up" half of the claim holds here.
- **The definition JSON Schema is generated, never hand-maintained.** `def.rs:248-250` `schema_for!(WorkflowDefinition)`, correctly documented as publication-only with serde + `validate` as the runtime gate.

---

## HONESTY ON METHOD

- I ran **no tests**. Findings 1, 2, 3, 4, 5, 6 are compile-time structural properties readable directly from source: **VERIFIED**.
- "Zero production callers" in findings 3 and 7 rests on `rg`, a syntax recogniser: **SUSPECTED**. A `dyn` dispatch, macro expansion or re-export could evade it.
- I did **not** audit `crates/hylla-settings/` for compiled vocabularies beyond the harness-kind path; that surface is **UNKNOWN**, routed.
- I did not receive any shell-I/O / auto-mode instruction preferring `cat`/`sed`/heredoc over the built-in tools during this session; nothing to refuse.
- No files written, no git mutation, no socket bound.
