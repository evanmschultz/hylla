//! Sandboxed rquickjs hook runtime — a security invariant.
//!
//! Workflow DAGs embed small JS hooks at seams the DECLARATION names. Hook kinds
//! are an OPEN registry ([`HookKindRegistry`]): a kind exists because a
//! [`HookKindDecl`] declares it and the JSON shapes its result may take, and an
//! undeclared name is refused loudly. The three Hylla itself uses — `predicate`
//! (boolean), `fan_out` (array), `reduce` (any) — ship as seeded defaults
//! ([`SHIPPED_HOOK_KINDS`]). Hooks are UNTRUSTED workflow-author code, so every
//! invocation runs in a rquickjs/quickjs-ng sandbox pinned by FOUR guardrails
//! that the *only* constructor ([`configured_runtime`]) always installs
//! together — a runtime missing any guardrail is structurally unrepresentable:
//!
//! 1. host-boundary [`CapAllocator`] — heap cap → [`HookError::MemoryExceeded`]
//!    (cap enforced + signalled at the Rust allocation boundary, NOT native
//!    `set_memory_limit`; see the memory note below for WHY).
//! 2. `set_max_stack_size`   — JS stack cap → [`HookError::StackExceeded`]
//!    (quickjs raises a catchable `RangeError` BEFORE the host stack overflows).
//! 3. `set_interrupt_handler`— dual budget: op-tick count → [`HookError::Interrupted`],
//!    wall-clock deadline → [`HookError::DeadlineExceeded`] (kills `while(true){}`);
//!    it also halts on the caller's cancel flag → [`HookError::Cancelled`].
//! 4. `set_gc_threshold`     — bounds retained garbage between collections.
//!
//! Authority model = isolation-by-construction: hooks see ONLY the injected
//! `hylla` ops table (`hylla.input`, `hylla.log`) — quickjs-ng's `std`/`os`
//! modules are never registered, so `require`/`fetch`/`process` are `undefined`.
//! A FRESH runtime+context is built per [`HookRuntime::invoke`] (no cross-hook
//! state leak), and EVERY wallclock/entropy source is neutralized by a seeded
//! deterministic clock/rng — `Date.now`, `new Date()`, `Date()` string-form,
//! `performance.now`, and `Math.random` — so replay ([`HookRuntime::seed`]) is
//! byte-identical (W9). Overriding `Date.now`/`Math.random` alone is NOT enough:
//! `new Date().getTime()`/`.toISOString()` and `performance.now()` bypass them.
//!
//! Memory-limit note (WHY the host allocator, not native `set_memory_limit`):
//! a genuine OOM DEGRADES to a VOID throw — a bare `null`/`undefined`
//! (`CaughtError::Value(Null|Undefined)`, fable-falsified live at caps 409600 +
//! 716800) or the TDZ sentinel `Uninitialized` (`JS_UNINITIALIZED`, deterministic
//! at 196608/198656/200704) — when quickjs cannot even allocate the OOM `Error`
//! object, so a class-identity signal (`InternalError` instance) MISSES those
//! paths and a real resource trip was reported to operator/audit as an author
//! `Script` bug (see [`is_recovered_author_throw`], which excludes the ENGINE's
//! `Type::is_void` set). Recovering it post-hoc is impossible in
//! rquickjs 0.12: `Runtime::memory_usage()` reads the OFFENDING live set already
//! refcount-freed on unwind (a large-string OOM reads == an author `throw null`),
//! and the interrupt handler fires too coarsely (0-1 ticks during a fast OOM) to
//! catch the pre-OOM peak — BOTH measured empirically before this design.
//!
//! So the cap is enforced AND signalled at the host allocation boundary.
//! [`CapAllocator`] (an [`rquickjs::allocator::Allocator`] — default-feature API,
//! NO cargo change) wraps [`RustAllocator`], charges every request against
//! `memory_bytes`, and on the FIRST over-cap request sets a host-owned `oom_hit`
//! [`Cell`] then returns null → quickjs OOMs. `oom_hit` is the un-forgeable
//! memory-trip signal: set ONLY by the Rust allocator, reachable by NO author
//! path, and TRUE for the degenerate-`null` OOM too. Native `set_memory_limit`
//! is deliberately OMITTED — it preempts the allocator (quickjs checks
//! `malloc_limit` before calling `js_malloc`) and would suppress `oom_hit`.
//! An author `throw null`/`throw 42` allocates nothing over cap → `oom_hit`
//! stays false → typed `Script`, NEVER mis-tagged `MemoryExceeded`.
//!
//! Stack overflow is the sole guardrail with no un-forgeable signal in rquickjs
//! 0.12 (quickjs raises a standard, author-constructable `RangeError`) — its
//! text sentinel stays best-effort + documented ([`HookRuntime::classify_exception`]).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rquickjs::allocator::{Allocator, RustAllocator};
use rquickjs::{CaughtError, Context, Ctx, Error as QjsError, Function, Runtime};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use thiserror::Error;

/// One JSON value shape, spelled as JSON itself spells it.
///
/// The JSON data model, not a Hylla policy: a [`HookKindDecl`] names the shapes
/// its kind's result may take, and a spelling outside the model is refused
/// ([`HookKindError::UnknownShape`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JsonShape {
    /// `null`.
    Null,
    /// `true`/`false`.
    Boolean,
    /// Any JSON number.
    Number,
    /// A JSON string.
    String,
    /// A JSON array.
    Array,
    /// A JSON object.
    Object,
}

impl JsonShape {
    /// Every shape — the vocabulary a refusal lists.
    pub const ALL: [JsonShape; 6] = [
        JsonShape::Null,
        JsonShape::Boolean,
        JsonShape::Number,
        JsonShape::String,
        JsonShape::Array,
        JsonShape::Object,
    ];

    /// The declared spelling.
    pub fn wire(self) -> &'static str {
        match self {
            JsonShape::Null => "null",
            JsonShape::Boolean => "boolean",
            JsonShape::Number => "number",
            JsonShape::String => "string",
            JsonShape::Array => "array",
            JsonShape::Object => "object",
        }
    }

    /// Resolve a declared spelling; `None` = outside the JSON data model.
    pub fn parse(s: &str) -> Option<JsonShape> {
        JsonShape::ALL.into_iter().find(|c| c.wire() == s)
    }

    /// `|`-joined vocabulary for a refusal message.
    fn vocabulary() -> String {
        JsonShape::ALL
            .iter()
            .map(|s| s.wire())
            .collect::<Vec<_>>()
            .join("|")
    }

    /// The shape a concrete value has.
    fn of(v: &JsonValue) -> JsonShape {
        match v {
            JsonValue::Null => JsonShape::Null,
            JsonValue::Bool(_) => JsonShape::Boolean,
            JsonValue::Number(_) => JsonShape::Number,
            JsonValue::String(_) => JsonShape::String,
            JsonValue::Array(_) => JsonShape::Array,
            JsonValue::Object(_) => JsonShape::Object,
        }
    }
}

/// A hook kind AS DECLARED: the name a definition writes at a hook site, plus
/// the JSON shapes that kind's result may take.
///
/// `result` is neither optional nor inferred. A kind whose result shape went
/// undeclared would trade a compiled enum for an unchecked one, so an empty list
/// is refused ([`HookKindError::EmptyResult`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookKindDecl {
    /// The wire name a hook site uses.
    pub name: String,
    /// JSON shape names the result may take ([`JsonShape`]); non-empty.
    pub result: Vec<String>,
}

impl HookKindDecl {
    /// A declaration in the shipped-seed shape.
    pub fn new(name: &str, shapes: &[JsonShape]) -> Self {
        Self {
            name: name.to_string(),
            result: shapes.iter().map(|s| s.wire().to_string()).collect(),
        }
    }
}

/// A RESOLVED hook kind — a declaration that passed [`HookKindRegistry::declare`].
///
/// Only the registry constructs one, so a kind no declaration carried is
/// unrepresentable at a hook site rather than merely rejected there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookKind {
    name: String,
    allows: BTreeSet<JsonShape>,
}

impl HookKind {
    /// The declared name — the tag in [`HookError`] messages and telemetry.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Does the declaration admit `shape`?
    pub fn allows(&self, shape: JsonShape) -> bool {
        self.allows.contains(&shape)
    }

    /// Admits `shape` and nothing else — what a seam that can only consume ONE
    /// shape (a conditional arm branches on a boolean) asks before running.
    pub fn allows_only(&self, shape: JsonShape) -> bool {
        self.allows.len() == 1 && self.allows(shape)
    }

    /// The declared shapes, `|`-joined, for a refusal message.
    pub fn expected(&self) -> String {
        self.allows
            .iter()
            .map(|s| s.wire())
            .collect::<Vec<_>>()
            .join("|")
    }
}

/// The shipped default hook-kind definitions seeding every registry, so a
/// definition declaring nothing keeps the kinds Hylla itself uses. Seeds are
/// DEFAULTS: a declaration reusing a name replaces the seed.
pub const SHIPPED_HOOK_KINDS: [(&str, &[JsonShape]); 3] = [
    ("predicate", &[JsonShape::Boolean]),
    ("fan_out", &[JsonShape::Array]),
    ("reduce", &JsonShape::ALL),
];

/// The shipped kind a conditional arm evaluates under when its declaration names
/// none; a declaration overrides it by naming its own kind at the arm.
pub const SHIPPED_PREDICATE_KIND: &str = "predicate";

/// Declaration-time and lookup-time hook-kind refusals. Each names the offending
/// name, so what was refused never has to be inferred.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HookKindError {
    /// A hook site named a kind no declaration carries.
    #[error("hook kind {name:?} is not declared; declared kinds are {declared}")]
    Unknown {
        /// The refused name.
        name: String,
        /// The declared vocabulary, `|`-joined.
        declared: String,
    },
    /// A blank or padded declared name — the name IS the lookup key.
    #[error("hook kind name {0:?} is blank or padded")]
    BlankName(String),
    /// Two declarations claim one name; which result contract wins is undecidable.
    #[error("hook kind {0:?} is declared twice")]
    Duplicate(String),
    /// A declaration named no result shape, which would check nothing.
    #[error("hook kind {0:?} declares no result shape")]
    EmptyResult(String),
    /// A declared result shape is outside the JSON data model.
    #[error("hook kind {name:?} declares result shape {shape:?}; known shapes are {known}")]
    UnknownShape {
        /// The kind whose declaration is refused.
        name: String,
        /// The unrecognised spelling.
        shape: String,
        /// The JSON data model, `|`-joined.
        known: String,
    },
}

/// The OPEN hook-kind registry: a kind exists because a declaration says so.
///
/// Names come from the DECLARATION and an undeclared one is refused loudly by
/// name, which also refuses what no compiled list anticipated. The kinds Hylla
/// itself uses ship as seeded defaults ([`SHIPPED_HOOK_KINDS`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookKindRegistry {
    kinds: BTreeMap<String, HookKind>,
}

impl HookKindRegistry {
    /// The shipped default definitions alone.
    pub fn shipped() -> Self {
        Self::declare(
            &SHIPPED_HOOK_KINDS
                .iter()
                .map(|(n, s)| HookKindDecl::new(n, s))
                .collect::<Vec<_>>(),
        )
        .expect("shipped hook-kind seeds must resolve")
    }

    /// Resolve `decls` alone, refusing a blank name, a repeat, an empty result
    /// list, or a shape outside the JSON data model.
    pub fn declare(decls: &[HookKindDecl]) -> Result<Self, HookKindError> {
        let mut kinds: BTreeMap<String, HookKind> = BTreeMap::new();
        for decl in decls {
            if decl.name.trim().is_empty() || decl.name.trim() != decl.name {
                return Err(HookKindError::BlankName(decl.name.clone()));
            }
            if kinds.contains_key(&decl.name) {
                return Err(HookKindError::Duplicate(decl.name.clone()));
            }
            if decl.result.is_empty() {
                return Err(HookKindError::EmptyResult(decl.name.clone()));
            }
            let mut allows = BTreeSet::new();
            for shape in &decl.result {
                allows.insert(JsonShape::parse(shape).ok_or_else(|| {
                    HookKindError::UnknownShape {
                        name: decl.name.clone(),
                        shape: shape.clone(),
                        known: JsonShape::vocabulary(),
                    }
                })?);
            }
            kinds.insert(
                decl.name.clone(),
                HookKind {
                    name: decl.name.clone(),
                    allows,
                },
            );
        }
        Ok(Self { kinds })
    }

    /// Resolve `decls` ON TOP OF the shipped seeds — what a workflow definition
    /// gets, so declaring nothing keeps the shipped kinds and declaring a seeded
    /// name replaces it.
    pub fn with_shipped(decls: &[HookKindDecl]) -> Result<Self, HookKindError> {
        let declared = Self::declare(decls)?;
        let mut kinds = Self::shipped().kinds;
        kinds.extend(declared.kinds);
        Ok(Self { kinds })
    }

    /// Resolve a hook site's name; an undeclared one is refused BY NAME.
    pub fn resolve(&self, name: &str) -> Result<&HookKind, HookKindError> {
        self.kinds.get(name).ok_or_else(|| HookKindError::Unknown {
            name: name.to_string(),
            declared: self.names().join("|"),
        })
    }

    /// The declared vocabulary, sorted.
    pub fn names(&self) -> Vec<&str> {
        self.kinds.keys().map(String::as_str).collect()
    }
}

/// The four sandbox guardrail values + wall-clock deadline. `Copy` so
/// [`HookRuntime`] stays `Send + Sync` (it stores config only; the actual
/// quickjs [`Runtime`] is built + dropped entirely inside `invoke`, never held).
///
/// Defaults are conservative caps for author hooks (predicates/producers/
/// reducers are tiny); callers tune per workflow when a hook legitimately needs
/// more — NO SILENT CAP, the value is always explicit + reported on trip.
#[derive(Debug, Clone, Copy)]
pub struct HookLimits {
    /// Max hook heap bytes (charged at the host [`CapAllocator`] boundary); trip
    /// = [`HookError::MemoryExceeded`]. Must be `>= 128 KiB` (`MIN_MEMORY_BYTES`);
    /// a smaller value is rejected fail-loud ([`HookError::Construction`]) because
    /// it crashes quickjs bootstrap.
    ///
    /// quickjs-ng 0.15.1 has an upstream GC-during-OOM null-deref bug that
    /// SIGSEGVs the HOST when a genuine OOM lands in the inclusive
    /// `1_970_000..=2_040_000` cap band
    /// ([`QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MIN`] through
    /// [`QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MAX`]). The sole runtime constructor
    /// rejects that band before allocation with [`HookError::UnsafeMemoryLimit`].
    /// The temporary rejection can be removed only after an audited upstream
    /// fix; it is not a byte floor.
    pub memory_bytes: usize,
    /// Max JS stack bytes (`set_max_stack_size`); trip = [`HookError::StackExceeded`].
    pub max_stack_bytes: usize,
    /// Interrupt-tick budget; exceeding = [`HookError::Interrupted`].
    pub ops_budget: u64,
    /// GC trigger threshold bytes (`set_gc_threshold`).
    pub gc_threshold_bytes: usize,
    /// Wall-clock deadline; exceeding = [`HookError::DeadlineExceeded`].
    pub deadline: Duration,
}

impl Default for HookLimits {
    fn default() -> Self {
        Self {
            memory_bytes: 8 * 1024 * 1024,
            max_stack_bytes: 256 * 1024,
            ops_budget: 5_000_000,
            gc_threshold_bytes: 1024 * 1024,
            deadline: Duration::from_millis(1_000),
        }
    }
}

/// Typed hook-execution failures (thiserror; branched by callers, never
/// string-matched). Each guardrail trip is a distinct variant carrying the cap
/// value that fired, so the engine can report WHICH bound was hit.
#[derive(Debug, Error)]
pub enum HookError {
    /// Configured heap cap falls in quickjs-ng 0.15.1's host-crashing OOM band.
    #[error(
        "unsafe quickjs-ng 0.15.1 memory limit ({limit} bytes); rejected inclusive band is \
         {rejected_min}..={rejected_max} bytes"
    )]
    UnsafeMemoryLimit {
        /// The rejected configured `memory_bytes` cap.
        limit: usize,
        /// Inclusive lower bound of the rejected cap band.
        rejected_min: usize,
        /// Inclusive upper bound of the rejected cap band.
        rejected_max: usize,
    },
    /// Heap allocation past [`HookLimits::memory_bytes`].
    #[error("hook exceeded memory limit ({limit} bytes)")]
    MemoryExceeded {
        /// The configured `memory_bytes` cap that fired.
        limit: usize,
    },
    /// JS recursion past [`HookLimits::max_stack_bytes`] (host stack unharmed).
    #[error("hook exceeded stack limit ({limit} bytes)")]
    StackExceeded {
        /// The configured `max_stack_bytes` cap that fired.
        limit: usize,
    },
    /// Op-tick budget exhausted (e.g. `while(true){}`).
    #[error("hook interrupted after exhausting ops budget ({ops} ops)")]
    Interrupted {
        /// Interrupt ticks counted when the budget tripped.
        ops: u64,
    },
    /// The caller's cancel flag was raised while the hook ran.
    #[error("hook cancelled by its caller")]
    Cancelled,
    /// Wall-clock deadline exceeded (sleep-free busy loop killed at timeout).
    #[error("hook exceeded wall-clock deadline ({timeout_ms} ms)")]
    DeadlineExceeded {
        /// The configured deadline in milliseconds.
        timeout_ms: u64,
    },
    /// The hook script threw a non-resource JS exception (author bug).
    #[error("hook script error: {message}")]
    Script {
        /// The thrown exception's message/stringification.
        message: String,
    },
    /// The hook site named a kind the declaration does not carry, or the
    /// declaration itself was refused.
    #[error(transparent)]
    Kind(#[from] HookKindError),
    /// Result violated the DECLARED [`HookKind`] result contract.
    #[error("hook {kind} result schema violated: expected {expected}, got {got}")]
    ResultSchema {
        /// The hook kind whose contract was violated.
        kind: String,
        /// The JSON shapes the declaration admits.
        expected: String,
        /// The offending shape actually produced.
        got: &'static str,
    },
    /// The sandbox runtime/context or op-table injection failed to construct.
    #[error("hook runtime construction failed: {0}")]
    Construction(String),
    /// The serialized hook result was not parseable JSON (should be impossible —
    /// surfaced loudly rather than coerced).
    #[error("hook result was not valid JSON: {0}")]
    ResultJson(String),
}

/// Why the interrupt handler halted execution. Owned by the host (NOT parsed
/// from quickjs), so op-budget vs deadline trips are classified without touching
/// the engine's exception text.
#[derive(Debug, Clone, Copy)]
enum Halt {
    /// Still running (no guardrail tripped via the interrupt path).
    Running,
    /// Op-tick budget exhausted at this tick count.
    Ops(u64),
    /// Wall-clock deadline exceeded.
    Deadline,
    /// The caller's cancel flag was raised.
    Cancelled,
}

/// The reusable sandbox factory. Holds ONLY `Copy`/owned config
/// ([`HookLimits`], op-table names, replay seed, the caller's cancel flag) →
/// auto `Send + Sync`; each [`Self::invoke`] spins a fresh quickjs [`Runtime`]
/// on the calling thread.
#[derive(Debug, Clone)]
pub struct HookRuntime {
    limits: HookLimits,
    seed: u64,
    /// Raised by the caller to halt a running hook at its next interrupt tick.
    cancel: Option<Arc<AtomicBool>>,
    /// Sorted names exposed on the injected `hylla` ops table (golden surface).
    ops: Vec<String>,
    /// The hook kinds this runtime will run — the declaration, seeded defaults
    /// included.
    kinds: HookKindRegistry,
}

impl HookRuntime {
    /// Build a hook runtime factory with the given guardrail `limits` and replay
    /// `seed`, running the SHIPPED default hook kinds. The seed pins the
    /// deterministic clock/rng so identical (script, input) pairs produce
    /// byte-identical output across runs (W9 replay).
    pub fn new(limits: HookLimits, seed: u64) -> Self {
        Self::with_kinds(limits, seed, HookKindRegistry::shipped())
    }

    /// Same, over a caller-supplied registry — the declaration's kinds.
    pub fn with_kinds(limits: HookLimits, seed: u64, kinds: HookKindRegistry) -> Self {
        // The injected surface: exactly these two ops + the `input` datum. Kept
        // minimal (YAGNI) — observation (`log`) + the resolved step data
        // (`input`); no ambient authority.
        Self {
            limits,
            seed,
            cancel: None,
            ops: vec!["input".to_string(), "log".to_string()],
            kinds,
        }
    }

    /// Halt every hook this runtime runs once `flag` is raised; the hook then
    /// fails with [`HookError::Cancelled`] at its next interrupt tick.
    #[must_use]
    pub fn with_cancel(mut self, flag: Arc<AtomicBool>) -> Self {
        self.cancel = Some(flag);
        self
    }

    /// The hook kinds this runtime resolves a site's name against.
    pub fn kinds(&self) -> &HookKindRegistry {
        &self.kinds
    }

    /// The replay seed pinning this runtime's deterministic clock/rng.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The guardrail limits in force.
    pub fn limits(&self) -> HookLimits {
        self.limits
    }

    /// Sorted names of the injected `hylla` ops table (golden ambient-surface).
    pub fn injected_ops(&self) -> &[String] {
        &self.ops
    }

    /// Run `script` (a single JS expression) as a `kind` hook over `input`,
    /// returning the schema-validated JSON result.
    ///
    /// `kind` is resolved against the DECLARED registry FIRST — an undeclared
    /// name is refused by name before a runtime is built, so no script runs under
    /// a contract nobody declared.
    ///
    /// Then builds a fresh sandboxed runtime+context (all four guardrails),
    /// injects the deterministic clock/rng + `hylla` ops table, evaluates the
    /// expression, and validates the result against the declared shapes.
    ///
    /// # Errors
    /// [`HookError`] — one variant per guardrail trip, plus the undeclared-kind,
    /// script, schema and JSON failures. Guardrail trips leave the HOST process
    /// unaffected (the cap is enforced inside quickjs).
    pub fn invoke(
        &self,
        kind: &str,
        script: &str,
        input: &JsonValue,
    ) -> Result<JsonValue, HookError> {
        let kind = self.kinds.resolve(kind)?;
        let (rt, halt, oom) = configured_runtime(&self.limits, self.cancel.clone())?;
        let ctx =
            Context::full(&rt).map_err(|e| HookError::Construction(format!("context: {e}")))?;

        let input_json =
            serde_json::to_string(input).map_err(|e| HookError::ResultJson(e.to_string()))?;
        let seed = self.seed;

        let outcome: Result<String, HookError> = ctx.with(|ctx| {
            inject_ops(&ctx, &input_json, seed).map_err(|e| match halt.get() {
                // A cancel raised before or during the bootstrap halts it too.
                Halt::Cancelled => HookError::Cancelled,
                _ => HookError::Construction(format!("inject: {e}")),
            })?;
            // Wrap the author expression so the result is ALWAYS a JSON string
            // (undefined → null), keeping the Rust FromJs boundary total.
            let wrapper = format!(
                "(() => {{ const __r = ({script}); \
                 return JSON.stringify(__r === undefined ? null : __r); }})()"
            );
            match ctx.eval::<String, _>(wrapper) {
                Ok(s) => Ok(s),
                Err(err) => Err(self.classify(&ctx, halt.get(), err, oom.get())),
            }
        });

        let s = outcome?;
        let value: JsonValue =
            serde_json::from_str(&s).map_err(|e| HookError::ResultJson(e.to_string()))?;
        validate_result(kind, value)
    }

    /// Map a failed eval to a typed [`HookError`] using HOST-owned / un-forgeable
    /// signals — never author-controllable JS exception text (branch typed
    /// variants, never string-match; audit honesty):
    ///
    /// * ops/deadline/cancel → the host-owned [`Halt`] flag (interrupt handler).
    /// * memory → `oom_hit` (set by [`CapAllocator`] the instant a request
    ///   exceeds `memory_bytes`) COMBINED WITH the shape of the terminal throw,
    ///   decided by [`is_recovered_author_throw`] on the ENGINE's void set
    ///   (`rquickjs::Type::is_void`), never an enumerated shape list:
    ///   * `Value(void)` — `Null`/`Undefined`/`Uninitialized`, the DEGENERATE
    ///     unwinds a genuine OOM emits when quickjs cannot even allocate its OOM
    ///     `Error` object (`Null`/`Undefined` measured live at caps 409600/716800;
    ///     `Uninitialized`/`JS_UNINITIALIZED` deterministic at 196608/198656/200704).
    ///     → `MemoryExceeded`.
    ///   * `Exception` / host-side `Error` — a genuine OOM that DID fit its
    ///     `Error` object surfaces as `Exception("out of memory")` (measured at
    ///     cap 1048576); under `oom_hit` = terminal trip → `MemoryExceeded`.
    ///   * `Value(<non-void>)` (e.g. `throw 42`) — the ONLY shape that proves the
    ///     author CAUGHT+recovered the OOM (quickjs-ng OOM is catchable) then
    ///     threw their own value; NOT buried as `MemoryExceeded` → falls through
    ///     to [`Self::classify_exception`] → `Script`.
    ///
    /// `oom_hit` is host-owned (no author path sets it), so `throw null` /
    /// `throw new Error('out of memory')` under a GENEROUS cap (`oom_hit` false)
    /// are NOT mis-tagged `MemoryExceeded` (over-classification guard).
    ///
    /// RESIDUAL (surfaced to orch, un-fixable without banned string-matching):
    /// `try{ OOM }catch{} throw new Error('author bug')` reaches here as
    /// `Exception` + `oom_hit` and is tagged `MemoryExceeded` — the engine's own
    /// OOM `Exception` and a post-recovery author `Exception` are indistinguishable
    /// by any host signal in rquickjs 0.12 (message text is author-forgeable; a
    /// post-OOM successful-alloc counter does NOT separate terminal from recovered
    /// — both allocate on unwind, measured). The VOID recovered case is the same:
    /// `try{ OOM }catch{} throw null` (or `throw undefined`) also lands
    /// `MemoryExceeded` (probed at cap 1048576) — a recovered `throw null` and a
    /// terminal OOM emit an IDENTICAL void `Value`, so no host signal separates
    /// them. And `throw 'call stack ...'` UNDER `oom_hit` is non-void → excluded
    /// here → hits the stack sentinel in [`Self::classify_exception`] →
    /// `StackExceeded` (the two residuals compose). All variant confusion ONLY
    /// (every branch terminal, zero authority) — same posture as the stack sentinel.
    ///
    /// Only the residual stack path parses quickjs's OWN sentinel text (see
    /// [`Self::classify_exception`]).
    fn classify(&self, ctx: &Ctx<'_>, halt: Halt, err: QjsError, oom_hit: bool) -> HookError {
        match halt {
            Halt::Ops(ops) => return HookError::Interrupted { ops },
            Halt::Cancelled => return HookError::Cancelled,
            Halt::Deadline => {
                return HookError::DeadlineExceeded {
                    timeout_ms: self.limits.deadline.as_millis() as u64,
                };
            }
            Halt::Running => {}
        }
        // Un-forgeable memory-trip signal: the host allocator hit the cap during
        // this eval. A NON-VOID `Value` throw (see `is_recovered_author_throw`)
        // is the sole shape that proves the author recovered past the OOM and
        // threw their own value, so it is EXCLUDED here and surfaced as `Script`;
        // every void `Value`/`Exception`/`Error` under a hit cap is terminal.
        let caught = CaughtError::from_error(ctx, err);
        if oom_hit && !is_recovered_author_throw(&caught) {
            return HookError::MemoryExceeded {
                limit: self.limits.memory_bytes,
            };
        }
        self.classify_exception(caught)
    }

    /// Classify a non-memory caught exception. Terminal memory trips are decided
    /// by the host `oom_hit` flag + throw shape in [`Self::classify`] BEFORE this
    /// runs, so the "out of memory" text is deliberately NOT matched — a hook
    /// cannot forge `MemoryExceeded`.
    ///
    /// Stack overflow is the ONE guardrail with no host signal in rquickjs 0.12
    /// (real overflow + author throws both collapse to `Error::Exception`);
    /// quickjs's native `RangeError("Maximum call stack size exceeded")` is the
    /// only available sentinel and `RangeError` is author-constructable.
    /// RESIDUAL (surfaced to orch): a hook could `throw new RangeError('call
    /// stack')` to mis-tag its own bug as `StackExceeded` — variant confusion
    /// ONLY (both are terminal failures granting zero authority); a fully
    /// un-forgeable fix needs an upstream rquickjs stack-trip flag, not a
    /// cargo-feature toggle.
    fn classify_exception(&self, caught: CaughtError<'_>) -> HookError {
        let text = match caught {
            CaughtError::Exception(ex) => ex.message().unwrap_or_default(),
            CaughtError::Value(v) => render_thrown_value(&v),
            CaughtError::Error(e) => e.to_string(),
        };
        let lower = text.to_ascii_lowercase();
        if lower.contains("stack overflow") || lower.contains("call stack") {
            HookError::StackExceeded {
                limit: self.limits.max_stack_bytes,
            }
        } else {
            HookError::Script { message: text }
        }
    }
}

/// Render a non-`Error`/`Exception` thrown JS `Value` as an operator/audit-facing
/// message string.
///
/// WHY not `format!("{v:?}")` (the prior form): rquickjs `Value` `Debug` leaks
/// engine-internal wrapper shapes into the audit surface — `throw null` →
/// `Null`, `throw 42` → `Int(42)`, `throw ''` → `String(Ok(""))` — noise an
/// operator must decode. This projects the value to what the AUTHOR threw.
///
/// WHY host-side projection (not JS `String(v)`/`json_stringify` coercion):
/// classification runs on the FAILURE unwind, sometimes under a hit memory cap
/// ([`is_recovered_author_throw`] excluded non-void throws land here with the
/// runtime still at its [`CapAllocator`] ceiling); invoking JS ToString would
/// re-enter the engine and could re-trigger OOM, so primitives are read directly
/// via the typed accessors and composite values degrade to their JS type tag —
/// zero re-entrancy, always infallible.
///
/// Preserves the stack sentinel: a `String` throw returns its RAW contents, so a
/// `throw 'Maximum call stack size exceeded'` still matches
/// [`HookRuntime::classify_exception`]'s `call stack` check unchanged.
fn render_thrown_value(v: &rquickjs::Value<'_>) -> String {
    use rquickjs::Type;
    match v.type_of() {
        Type::Null => "null".to_string(),
        Type::Undefined => "undefined".to_string(),
        Type::Uninitialized => "uninitialized".to_string(),
        Type::Bool => v.as_bool().map(|b| b.to_string()).unwrap_or_default(),
        Type::Int => v.as_int().map(|i| i.to_string()).unwrap_or_default(),
        Type::Float => v.as_float().map(|f| f.to_string()).unwrap_or_default(),
        Type::String => v
            .as_string()
            .and_then(|s| s.to_string().ok())
            .unwrap_or_default(),
        // Composite/opaque (object/array/symbol/bigint/function/…): degrade to
        // the JS type tag — reading contents needs JS coercion (banned here).
        other => format!("[{other}]"),
    }
}

/// Did the author CATCH a genuine OOM and then throw their OWN value?
///
/// Recovered-author test = a NON-VOID `Value` throw (`rquickjs::Type::is_void`
/// false → not `Null`/`Undefined`/`Uninitialized`): a meaningful value
/// (number/string/bool/symbol/bigint/object) that a real OOM never produces,
/// proving execution CONTINUED past the catchable quickjs-ng OOM and the author
/// threw their own value → surface as their `Script` bug, never bury it as
/// `MemoryExceeded` (audit honesty).
///
/// The exclusion is the ENGINE's own void set, not a hand-rolled `is_null() ||
/// is_undefined()` — that earlier form MISSED `Value(Uninitialized)`
/// (`JS_UNINITIALIZED`), a THIRD degenerate shape a terminal OOM emits at some
/// caps (deterministic at 196608/198656/200704), and wrongly tagged it a
/// recovered `Script` throw despite `oom_hit` (the exact W3-fix defect class,
/// re-opened). `Uninitialized` is un-forgeable as an author throw: it is the TDZ
/// sentinel, and reading a TDZ binding raises `ReferenceError` (never yields the
/// value), so no author path can construct it — treating it terminal cannot
/// mislabel a genuine author bug. Closing over `is_void` (vs enumerating shapes)
/// makes "any void `Value` = terminal" true by construction: any future
/// engine-internal degenerate defaults to terminal, never to `Script`.
///
/// `Null`/`Undefined` ARE author-constructable (`throw null`/`throw undefined`),
/// so under a hit cap a recovered `throw null` is indistinguishable from a
/// terminal OOM and lands `MemoryExceeded` — documented RESIDUAL variant
/// confusion (both terminal, zero authority), same posture as the stack sentinel.
///
/// `Exception` / host-side `Error` under a hit cap → terminal memory trip → NOT
/// a recovered author throw.
fn is_recovered_author_throw(caught: &CaughtError<'_>) -> bool {
    match caught {
        CaughtError::Value(v) => !v.type_of().is_void(),
        CaughtError::Exception(_) | CaughtError::Error(_) => false,
    }
}

/// Enforce the DECLARED result contract on the parsed JSON, failing loud on
/// mismatch rather than coercing. The contract travels with the kind, so an open
/// registry checks exactly as hard as the closed enum did.
fn validate_result(kind: &HookKind, value: JsonValue) -> Result<JsonValue, HookError> {
    let got = JsonShape::of(&value);
    if kind.allows(got) {
        Ok(value)
    } else {
        Err(HookError::ResultSchema {
            kind: kind.name().to_string(),
            expected: kind.expected(),
            got: got.wire(),
        })
    }
}

/// Round up to `u64` alignment — QuickJS's largest allocation is a `u64`, so
/// [`RustAllocator`] rounds every request to this and its `usable_size` reports
/// the rounded value; [`CapAllocator`] charges the SAME rounded amount so the
/// running total matches what is reclaimed on `dealloc`.
#[inline]
fn round_alloc(size: usize) -> usize {
    size.div_ceil(8) * 8
}

/// Host-boundary memory guardrail: a [`RustAllocator`] wrapper that enforces
/// `memory_bytes` AND emits the un-forgeable OOM signal (see module docs).
///
/// WHY at the allocator (not native `set_memory_limit`): a genuine OOM can
/// degrade to a bare `null` throw, and no post-hoc rquickjs 0.12 signal recovers
/// that (memory freed on unwind; interrupt too coarse). Charging each request
/// here lets us set `oom_hit` the instant a request exceeds the cap — set ONLY
/// by this Rust code, so [`HookRuntime::classify`] can tag `MemoryExceeded`
/// un-forgeably. `used` is single-thread state (`&mut self`, one runtime per
/// [`HookRuntime::invoke`] on the calling thread — never `Send`-shared).
struct CapAllocator {
    /// Byte ceiling (== [`HookLimits::memory_bytes`]).
    cap: usize,
    /// Running charged total (rounded, matches reclaimed-on-`dealloc`).
    used: usize,
    /// Host-owned trip flag; TRUE once a request exceeded `cap`. Shared with
    /// `classify` via a clone held in [`configured_runtime`].
    oom_hit: Rc<Cell<bool>>,
}

// SAFETY: delegates all real allocation to `RustAllocator` (which upholds the
// alloc/realloc/usable_size contract); the wrapper only refuses requests that
// would exceed `cap` (returning null is a valid `Allocator` outcome) and keeps a
// byte tally. `used` never underflows (`saturating_sub`).
unsafe impl Allocator for CapAllocator {
    fn alloc(&mut self, size: usize) -> *mut u8 {
        if self.used.saturating_add(round_alloc(size)) > self.cap {
            self.oom_hit.set(true);
            return std::ptr::null_mut();
        }
        let res = RustAllocator.alloc(size);
        if !res.is_null() {
            self.used += unsafe { RustAllocator::usable_size(res) };
        }
        res
    }

    fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
        if self
            .used
            .saturating_add(round_alloc(count.saturating_mul(size)))
            > self.cap
        {
            self.oom_hit.set(true);
            return std::ptr::null_mut();
        }
        let res = RustAllocator.calloc(count, size);
        if !res.is_null() {
            self.used += unsafe { RustAllocator::usable_size(res) };
        }
        res
    }

    unsafe fn dealloc(&mut self, ptr: *mut u8) {
        // SAFETY: `ptr` was handed out by this allocator (delegated to
        // `RustAllocator`), so both the size read-back and the free are valid.
        unsafe {
            self.used = self.used.saturating_sub(RustAllocator::usable_size(ptr));
            RustAllocator.dealloc(ptr);
        }
    }

    unsafe fn realloc(&mut self, ptr: *mut u8, new_size: usize) -> *mut u8 {
        // quickjs may route malloc/free through realloc; delegate those edges so
        // `RustAllocator`'s non-null-ptr precondition is never violated.
        if ptr.is_null() {
            return self.alloc(new_size);
        }
        // SAFETY: `ptr` is a live allocation from this allocator; `RustAllocator`
        // upholds the realloc/usable_size contract on it.
        let old = unsafe { RustAllocator::usable_size(ptr) };
        if self
            .used
            .saturating_sub(old)
            .saturating_add(round_alloc(new_size))
            > self.cap
        {
            self.oom_hit.set(true);
            return std::ptr::null_mut();
        }
        let res = unsafe { RustAllocator.realloc(ptr, new_size) };
        if !res.is_null() {
            self.used = self.used - old + unsafe { RustAllocator::usable_size(res) };
        }
        res
    }

    unsafe fn usable_size(ptr: *mut u8) -> usize {
        // SAFETY: caller guarantees `ptr` is a live allocation from this allocator.
        unsafe { RustAllocator::usable_size(ptr) }
    }
}

/// Minimum viable `memory_bytes` cap (128 KiB).
///
/// WHY a hard floor (fail-loud, not silent): `memory_bytes` is `pub` +
/// caller-tunable, and quickjs-ng 0.15.1 does NOT fail loud when bootstrap
/// (`Runtime`/`Context::full` + the deterministic-clock/ops injection) cannot fit
/// the cap — below ~20 KiB the over-cap null return from [`CapAllocator`] happens
/// while quickjs is mid-bootstrap (before any catch machinery exists) and the
/// HOST process SIGSEGVs (measured: ≤20480 crash, ≥24576 fail-loud). Independently,
/// caps under 128 KiB cannot complete even a trivial `1+1` hook (measured: 98304
/// → OOM, 131072 → Ok), so such a cap is unusable by construction. The floor
/// rejects both classes with a typed [`HookError::Construction`] BEFORE a runtime
/// is ever built. The separate mid-range upstream OOM-GC crash band is rejected
/// independently; see [`QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MIN`].
const MIN_MEMORY_BYTES: usize = 128 * 1024;

/// Inclusive lower bound of quickjs-ng 0.15.1's proven host-crashing OOM band.
///
/// Temporary safety constraint: remove only after the upstream OOM-GC fix is
/// audited against the exact endpoint, interior, and neighbor probes below.
const QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MIN: usize = 1_970_000;

/// Inclusive upper bound of quickjs-ng 0.15.1's proven host-crashing OOM band.
///
/// This pairs with [`QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MIN`]; caps outside the
/// inclusive range retain their existing behavior.
const QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MAX: usize = 2_040_000;

/// A fully-guardrailed runtime plus its two host-owned trip flags: [`Halt`]
/// (ops/deadline, written by the interrupt handler) and `oom_hit` (memory,
/// written by [`CapAllocator`]). Both are read by [`HookRuntime::classify`].
type ConfiguredRuntime = (Runtime, Rc<Cell<Halt>>, Rc<Cell<bool>>);

/// Build a quickjs [`Runtime`] with ALL FOUR guardrails installed — the SOLE
/// runtime constructor (private). Returns the runtime plus the host-owned
/// [`Halt`] flag (ops/deadline trip) and the [`CapAllocator`] `oom_hit` flag
/// (memory trip), both read by [`HookRuntime::classify`].
///
/// Fail-loud construction: there is no path to a runtime with a
/// missing guardrail. quickjs-ng 0.15.1's proven host-crashing memory-limit band
/// is rejected before any allocator/runtime state exists. Every other accepted
/// memory cap is enforced by [`CapAllocator`] at the allocation boundary (NOT
/// native `set_memory_limit`, which would preempt the allocator and suppress
/// `oom_hit` — see module docs); the interrupt handler bakes in the caller's
/// cancel flag, the op-tick budget and the wall-clock deadline.
fn configured_runtime(
    limits: &HookLimits,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<ConfiguredRuntime, HookError> {
    // Fail loud on a sub-floor cap BEFORE any allocation: a too-small
    // `memory_bytes` starves quickjs mid-bootstrap and SIGSEGVs the host (the
    // engine does not fail loud on bootstrap OOM) — see [`MIN_MEMORY_BYTES`].
    if limits.memory_bytes < MIN_MEMORY_BYTES {
        return Err(HookError::Construction(format!(
            "memory_bytes {} below floor {MIN_MEMORY_BYTES} (bootstrap needs it; \
             a smaller cap starves quickjs mid-init and crashes the host)",
            limits.memory_bytes
        )));
    }
    if (QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MIN..=QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MAX)
        .contains(&limits.memory_bytes)
    {
        return Err(HookError::UnsafeMemoryLimit {
            limit: limits.memory_bytes,
            rejected_min: QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MIN,
            rejected_max: QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MAX,
        });
    }
    let oom_hit = Rc::new(Cell::new(false));
    let alloc = CapAllocator {
        cap: limits.memory_bytes,
        used: 0,
        oom_hit: Rc::clone(&oom_hit),
    };
    let rt = Runtime::new_with_alloc(alloc)
        .map_err(|e| HookError::Construction(format!("runtime: {e}")))?;
    rt.set_max_stack_size(limits.max_stack_bytes);
    rt.set_gc_threshold(limits.gc_threshold_bytes);

    let halt = Rc::new(Cell::new(Halt::Running));
    let ticks = Rc::new(Cell::new(0u64));
    let start = Instant::now();
    let deadline = limits.deadline;
    let budget = limits.ops_budget;

    let halt_c = Rc::clone(&halt);
    let ticks_c = Rc::clone(&ticks);
    rt.set_interrupt_handler(Some(Box::new(move || {
        let n = ticks_c.get().wrapping_add(1);
        ticks_c.set(n);
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Acquire)) {
            halt_c.set(Halt::Cancelled);
            return true;
        }
        // Deadline is checked before the op budget so a small timeout with a large op budget
        // (test 5) is attributed to the wall clock, not the op counter.
        if start.elapsed() >= deadline {
            halt_c.set(Halt::Deadline);
            return true;
        }
        if n > budget {
            halt_c.set(Halt::Ops(n));
            return true;
        }
        false
    })));

    Ok((rt, halt, oom_hit))
}

/// Inject the deterministic clock/rng + the `hylla` ops table into a fresh
/// context, then delete the scaffolding globals so `globalThis`'s only
/// non-standard own-property is `hylla` (the golden ambient-surface invariant).
fn inject_ops(ctx: &Ctx<'_>, input_json: &str, seed: u64) -> Result<(), QjsError> {
    let globals = ctx.globals();

    // Seeded SplitMix64 rng backing Math.random → deterministic replay.
    let rng_state = Rc::new(Cell::new(seed));
    let rng = move || -> f64 {
        let mut z = rng_state.get().wrapping_add(0x9E37_79B9_7F4A_7C15);
        rng_state.set(z);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        // 53-bit mantissa → [0,1) uniform, matching Math.random contract.
        ((z >> 11) as f64) / ((1u64 << 53) as f64)
    };

    // Monotonic deterministic clock backing Date.now (fixed epoch + step).
    let clock_state = Rc::new(Cell::new(1_700_000_000_000u64));
    let now = move || -> f64 {
        let t = clock_state.get();
        clock_state.set(t.wrapping_add(1));
        t as f64
    };

    let log = |msg: String| {
        // Observation-only op: swallowed by design (no host authority granted to
        // hooks; a real sink is wired by the engine when hook logging lands).
        let _ = msg; // why: hook logging surface is engine-side, not W3 scope.
    };

    let input = input_json.to_string();
    let input_fn = move || -> String { input.clone() };

    globals.set("__hylla_rng", Function::new(ctx.clone(), rng)?)?;
    globals.set("__hylla_now", Function::new(ctx.clone(), now)?)?;
    globals.set("__hylla_log", Function::new(ctx.clone(), log)?)?;
    globals.set("__hylla_input", Function::new(ctx.clone(), input_fn)?)?;

    // Bootstrap: freeze the ops table, neutralize EVERY wallclock/entropy source
    // (not just Date.now/Math.random — `new Date()`, `Date()` string-form, and
    // `performance.now()` all read real wallclock and would break W9 byte-identical
    // replay), then delete scaffolding so the ambient surface is exactly {hylla}.
    ctx.eval::<(), _>(
        r#"
        (() => {
            const __now = __hylla_now;
            const __rng = __hylla_rng;
            const __RealDate = Date;
            // Replace the Date constructor so no-arg construction + function-form
            // call pull from the deterministic clock; explicit-arg Date() is
            // pass-through. proto shared → `x instanceof Date` still holds.
            const HyllaDate = function (...args) {
                if (new.target === undefined) {
                    // `Date()` called as a function → string of deterministic now.
                    return new __RealDate(__now()).toString();
                }
                return args.length === 0
                    ? new __RealDate(__now())
                    : new __RealDate(...args);
            };
            HyllaDate.prototype = __RealDate.prototype;
            // Close the constructor-back-reference leak: `Date.prototype.constructor`
            // and `(new Date()).constructor` default to __RealDate, whose `.now()`
            // + no-arg construction read the REAL wallclock — breaking W9
            // byte-identical replay + audit honesty. Repoint the shared prototype's
            // constructor to HyllaDate and lock it (non-writable/non-configurable)
            // so no author path reaches the real Date via the back-ref.
            Object.defineProperty(HyllaDate.prototype, 'constructor', {
                value: HyllaDate,
                writable: false,
                enumerable: false,
                configurable: false,
            });
            HyllaDate.now = __now;
            HyllaDate.parse = __RealDate.parse;
            HyllaDate.UTC = __RealDate.UTC;
            globalThis.Date = HyllaDate;
            Math.random = __rng;
            // Neutralize the high-resolution timing side-channel. quickjs-ng's
            // `performance.now` is non-writable+non-configurable (probed), so the
            // whole `performance` global (itself writable+configurable) is
            // replaced with a deterministic-only surface.
            if (typeof performance !== 'undefined') {
                globalThis.performance = Object.freeze({
                    now: function () { return __now(); },
                    timeOrigin: 0,
                });
            }
            globalThis.hylla = Object.freeze({
                input: JSON.parse(__hylla_input()),
                log: __hylla_log,
            });
            delete globalThis.__hylla_rng;
            delete globalThis.__hylla_now;
            delete globalThis.__hylla_log;
            delete globalThis.__hylla_input;
            // Attack-surface hygiene: drop author access to quickjs's
            // non-standard `InternalError` global. The engine still throws OOM
            // via its intrinsic class; the memory trip is now classified by the
            // host-owned `CapAllocator` `oom_hit` flag (NOT `instanceof`), so this
            // delete is surface-minimization only, no longer classification-load-bearing.
            delete globalThis.InternalError;
        })();
        "#,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rquickjs::{Context as RawContext, Runtime as RawRuntime};
    use serde_json::json;

    /// Small deadline, huge everything-else — used where a test must isolate one
    /// guardrail from the others.
    fn limits() -> HookLimits {
        HookLimits::default()
    }

    fn rt() -> HookRuntime {
        HookRuntime::new(limits(), 0xDEAD_BEEF)
    }

    /// CAP 1 — memory limit trips. Allocates past a tight cap; asserts the TYPED
    /// [`HookError::MemoryExceeded`] fires AND the host survives (we keep running
    /// to assert afterwards). The cap is enforced by the host [`CapAllocator`], so
    /// a NO-OP would surface here as a hang/false-pass, not a silent regression.
    #[test]
    fn mem_limit_trips() {
        let l = HookLimits {
            memory_bytes: 2 * 1024 * 1024,
            ops_budget: u64::MAX,
            deadline: Duration::from_secs(30),
            ..HookLimits::default()
        };
        let hr = HookRuntime::new(l, 1);
        // Grow an array of LARGE strings until the 2 MiB cap is hit. Classification
        // is host-side: `CapAllocator` sets `oom_hit` the instant a request exceeds
        // the cap, so the trip is typed even when the engine cannot build the OOM
        // `Error` object and degrades to a bare `null` throw.
        let err = hr
            .invoke(
                "reduce",
                "(() => { const a = []; for (let i = 0; i < 100000; i++) { a.push('x'.repeat(200000)); } return a.length; })()",
                &json!({}),
            )
            .expect_err("must trip memory cap");
        assert!(
            matches!(err, HookError::MemoryExceeded { limit } if limit == 2 * 1024 * 1024),
            "expected MemoryExceeded, got {err:?}"
        );
        // Host unaffected: a subsequent tiny hook still runs green.
        assert_eq!(
            rt().invoke("predicate", "1 === 1", &json!({})).unwrap(),
            json!(true)
        );
    }

    /// CAP 1 (negative — closes the QA-flagged forge): a hook that merely THROWS
    /// the engine's OOM text without allocating must NOT be classified
    /// [`HookError::MemoryExceeded`] — the host allocator `oom_hit` flag, not
    /// author text, decides. Proves `MemoryExceeded` is un-forgeable by string.
    #[test]
    fn memory_variant_not_forgeable_by_text() {
        let hr = rt();
        let err = hr
            .invoke(
                "reduce",
                "(() => { throw new Error('out of memory'); })()",
                &json!({}),
            )
            .expect_err("throw must fail");
        assert!(
            matches!(err, HookError::Script { .. }),
            "forged OOM text must classify Script, got {err:?}"
        );
    }

    /// CAP 1 (regression — the fable-falsified OOM MISCLASSIFICATION): a genuine
    /// memory trip whose OOM `Error` object cannot be allocated degrades to a
    /// bare `null` throw (`CaughtError::Value(Null)`). At the falsifier's exact
    /// caps (409600, 716800 — degenerate null; 1048576 — proper `InternalError`)
    /// ALL must classify [`HookError::MemoryExceeded`], NOT `Script`. Pre-fix the
    /// null-throw path fell through to `Script` — a real resource trip reported
    /// as an author bug. The host-owned `CapAllocator` `oom_hit` flag closes it.
    #[test]
    fn mem_null_throw_classifies_exceeded() {
        // obj-key growth: each iteration interns a NEW property atom (small
        // allocs), filling the heap with NO headroom for the OOM `Error` → the
        // degenerate `null` throw the class-identity check missed.
        let script = "(() => { const o = {}; let i = 0; while (true) { o['k' + i] = i; i++; } })()";
        for cap in [409_600usize, 716_800, 1_048_576] {
            let l = HookLimits {
                memory_bytes: cap,
                ops_budget: u64::MAX,
                deadline: Duration::from_secs(30),
                ..HookLimits::default()
            };
            let err = HookRuntime::new(l, 1)
                .invoke("reduce", script, &json!({}))
                .expect_err("must trip memory cap");
            assert!(
                matches!(err, HookError::MemoryExceeded { limit } if limit == cap),
                "cap={cap}: expected MemoryExceeded, got {err:?}"
            );
        }
    }

    /// CAP 1 (regression — the THIRD degenerate OOM shape, round-2 falsified):
    /// at caps 196608/198656/200704 a genuine terminal OOM unwinds as
    /// `CaughtError::Value(Uninitialized)` (`JS_UNINITIALIZED`), not
    /// `Null`/`Undefined`. The pre-fix `is_null() || is_undefined()` exclusion
    /// let it through as a "recovered author throw" → `Script` despite
    /// `oom_hit` — the exact W3-fix defect re-opened via a new shape. Excluding
    /// on the engine's `Type::is_void` set (covers `Uninitialized`) restores
    /// `MemoryExceeded`. `Uninitialized` is un-forgeable (TDZ read raises
    /// `ReferenceError`, never yields the value), so this cannot mislabel a real
    /// author bug.
    #[test]
    fn mem_uninitialized_throw_classifies_exceeded() {
        let script = "(() => { const o = {}; let i = 0; while (true) { o['k' + i] = i; i++; } })()";
        for cap in [196_608usize, 198_656, 200_704] {
            let l = HookLimits {
                memory_bytes: cap,
                ops_budget: u64::MAX,
                deadline: Duration::from_secs(30),
                ..HookLimits::default()
            };
            let err = HookRuntime::new(l, 1)
                .invoke("reduce", script, &json!({}))
                .expect_err("must trip memory cap");
            assert!(
                matches!(err, HookError::MemoryExceeded { limit } if limit == cap),
                "cap={cap}: expected MemoryExceeded (Uninitialized OOM shape), got {err:?}"
            );
        }
    }

    /// CAP 1 (negative — over-classification guard): author degenerate throws
    /// (`throw null` / `throw 42` / `throw undefined`) under a GENEROUS cap (no
    /// memory pressure) must stay [`HookError::Script`]. `oom_hit` is false
    /// (nothing allocated over cap), so a degenerate throw is NOT blindly tagged
    /// `MemoryExceeded` — proves the null-throw fix disambiguates on the host OOM
    /// signal, not on the throw shape.
    #[test]
    fn author_degenerate_throw_stays_script() {
        let hr = HookRuntime::new(
            HookLimits {
                memory_bytes: 64 * 1024 * 1024,
                ..HookLimits::default()
            },
            1,
        );
        for script in [
            "(() => { throw null; })()",
            "(() => { throw 42; })()",
            "(() => { throw undefined; })()",
        ] {
            let err = hr
                .invoke("reduce", script, &json!({}))
                .expect_err("throw must fail");
            assert!(
                matches!(err, HookError::Script { .. }),
                "script={script}: expected Script, got {err:?}"
            );
        }
    }

    /// Author throws render CLEAN operator/audit text — no Rust `Debug` wrapper
    /// leak. Pre-fix `Script.message` was `Int(42)` / `String(Ok(""))` / `Null`;
    /// [`render_thrown_value`] projects to what the author threw. Generous cap so
    /// `oom_hit` false → every throw reaches [`HookRuntime::classify_exception`].
    #[test]
    fn author_throw_message_is_readable() {
        let hr = HookRuntime::new(
            HookLimits {
                memory_bytes: 64 * 1024 * 1024,
                ..HookLimits::default()
            },
            1,
        );
        for (script, want) in [
            ("(() => { throw 42; })()", "42"),
            ("(() => { throw ''; })()", ""),
            ("(() => { throw 'boom'; })()", "boom"),
            ("(() => { throw null; })()", "null"),
            ("(() => { throw undefined; })()", "undefined"),
            ("(() => { throw true; })()", "true"),
            ("(() => { throw 1.5; })()", "1.5"),
            ("(() => { throw {}; })()", "[object]"),
        ] {
            let err = hr
                .invoke("reduce", script, &json!({}))
                .expect_err("throw must fail");
            match err {
                HookError::Script { message } => assert_eq!(
                    message, want,
                    "script={script}: message must be readable, no Debug leak"
                ),
                other => panic!("script={script}: expected Script, got {other:?}"),
            }
        }
    }

    /// CAP 1 (host-safety — the config-reachable bootstrap SIGSEGV): a sub-floor
    /// `memory_bytes` is rejected fail-loud with [`HookError::Construction`]
    /// BEFORE a runtime is built, never crashing the host. Below ~20 KiB quickjs
    /// bootstrap SIGSEGVs (measured); the 128 KiB floor rejects every unusable cap
    /// with margin. Proven un-crashing: this test runs to completion + asserts.
    #[test]
    fn sub_floor_memory_rejected_not_crash() {
        for cap in [0usize, 8_192, 16_384, 20_480, MIN_MEMORY_BYTES - 1] {
            let hr = HookRuntime::new(
                HookLimits {
                    memory_bytes: cap,
                    ..HookLimits::default()
                },
                1,
            );
            let err = hr
                .invoke("predicate", "1 === 1", &json!({}))
                .expect_err("sub-floor cap must be rejected");
            assert!(
                matches!(err, HookError::Construction(ref m) if m.contains("below floor")),
                "cap={cap}: expected Construction(below floor), got {err:?}"
            );
        }
        // Floor itself bootstraps + runs a trivial hook (no false rejection).
        assert_eq!(
            HookRuntime::new(
                HookLimits {
                    memory_bytes: MIN_MEMORY_BYTES,
                    ..HookLimits::default()
                },
                1
            )
            .invoke("predicate", "1 === 1", &json!({}))
            .unwrap(),
            json!(true)
        );
    }

    /// CAP 1 (host-safety — quickjs-ng 0.15.1's OOM-GC null dereference):
    /// reject the exact inclusive crash band before allocator/runtime creation,
    /// while both adjacent caps and the default remain usable. Completing this
    /// in-process test proves every probe leaves the host alive.
    #[test]
    fn unsafe_memory_limit_band_rejected_not_crash() {
        for cap in [
            QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MIN,
            2_000_000,
            QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MAX,
        ] {
            let err = HookRuntime::new(
                HookLimits {
                    memory_bytes: cap,
                    ..HookLimits::default()
                },
                1,
            )
            .invoke("predicate", "1 === 1", &json!({}))
            .expect_err("unsafe cap must be rejected before runtime construction");
            assert!(
                matches!(
                    err,
                    HookError::UnsafeMemoryLimit {
                        limit,
                        rejected_min,
                        rejected_max,
                    } if limit == cap
                        && rejected_min == QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MIN
                        && rejected_max == QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MAX
                ),
                "cap={cap}: expected exact UnsafeMemoryLimit fields, got {err:?}"
            );
        }

        for cap in [
            QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MIN - 1,
            QUICKJS_NG_0_15_1_UNSAFE_MEMORY_MAX + 1,
        ] {
            assert_eq!(
                HookRuntime::new(
                    HookLimits {
                        memory_bytes: cap,
                        ..HookLimits::default()
                    },
                    1,
                )
                .invoke("predicate", "1 === 1", &json!({}))
                .unwrap(),
                json!(true),
                "neighbor cap={cap} must remain accepted"
            );
        }

        assert_eq!(
            rt().invoke("predicate", "1 === 1", &json!({})).unwrap(),
            json!(true),
            "default runtime must survive all exact safety probes"
        );
    }

    /// CAP 1 (audit honesty — the sticky-`oom_hit` over-classification): after an
    /// author CATCHES a genuine OOM (quickjs-ng OOM is recoverable) and throws
    /// their OWN meaningful value, the failure stays [`HookError::Script`] — a
    /// real author bug is NOT buried as `MemoryExceeded` just because the cap was
    /// once hit. Only a bare nullish throw / `Exception` under a hit cap = a
    /// terminal memory trip. Cap 1048576 is safe (outside the upstream OOM-GC
    /// crash band; see [`HookLimits::memory_bytes`]).
    #[test]
    fn recovered_oom_meaningful_throw_stays_script() {
        // Fill the heap to the cap, CATCH the OOM, then throw an author value.
        let grow = "const o={};let i=0;try{while(true){o['k'+i]=i;i++;}}catch(e){}";
        let hr = HookRuntime::new(
            HookLimits {
                memory_bytes: 1_048_576,
                ops_budget: u64::MAX,
                deadline: Duration::from_secs(30),
                ..HookLimits::default()
            },
            1,
        );
        for tail in ["throw 42;", "throw 'real bug';", "throw true;"] {
            let script = format!("(() => {{ {grow} {tail} }})()");
            let err = hr
                .invoke("reduce", &script, &json!({}))
                .expect_err("author throw after recovered OOM must fail");
            assert!(
                matches!(err, HookError::Script { .. }),
                "tail={tail}: recovered author throw must stay Script, got {err:?}"
            );
        }
    }

    /// CAP 2 — unbounded recursion hits the JS stack cap → typed
    /// [`HookError::StackExceeded`] with NO host stack overflow (the test
    /// process would crash otherwise).
    #[test]
    fn stack_limit_trips() {
        let l = HookLimits {
            max_stack_bytes: 128 * 1024,
            ops_budget: u64::MAX,
            deadline: Duration::from_secs(30),
            ..HookLimits::default()
        };
        let hr = HookRuntime::new(l, 1);
        let err = hr
            .invoke(
                "reduce",
                "(() => { function f(n) { return f(n + 1); } return f(0); })()",
                &json!({}),
            )
            .expect_err("must trip stack cap");
        assert!(
            matches!(err, HookError::StackExceeded { limit } if limit == 128 * 1024),
            "expected StackExceeded, got {err:?}"
        );
    }

    /// CAP 3 — `while(true){}` is killed by the op-tick budget →
    /// [`HookError::Interrupted`] reporting the ops counted.
    #[test]
    fn ops_budget_trips_infinite_loop() {
        let l = HookLimits {
            ops_budget: 10_000,
            deadline: Duration::from_secs(30),
            ..HookLimits::default()
        };
        let hr = HookRuntime::new(l, 1);
        let err = hr
            .invoke("reduce", "(() => { while (true) {} })()", &json!({}))
            .expect_err("must interrupt infinite loop");
        match err {
            HookError::Interrupted { ops } => assert!(ops > 10_000, "ops={ops}"),
            other => panic!("expected Interrupted, got {other:?}"),
        }
    }

    /// A raised cancel flag halts a running hook at its next interrupt tick, long
    /// before its deadline or op budget; a flag never raised changes nothing.
    #[test]
    fn cancel_flag_halts_a_running_hook() {
        const SPIN: &str = "(() => { while (true) {} })()";
        // (case, flag raised before invoke, flag raised by another thread, script)
        let cases: [(&str, bool, bool, &str); 3] = [
            ("raised before invoke", true, false, SPIN),
            ("raised by another thread", false, true, SPIN),
            ("never raised", false, false, "1 + 1"),
        ];
        for (case, before, other_thread, script) in cases {
            let l = HookLimits {
                ops_budget: u64::MAX,
                deadline: Duration::from_secs(10),
                ..HookLimits::default()
            };
            let flag = Arc::new(AtomicBool::new(before));
            let hr = HookRuntime::new(l, 1).with_cancel(Arc::clone(&flag));
            let raiser = other_thread.then(|| {
                let flag = Arc::clone(&flag);
                std::thread::spawn(move || flag.store(true, Ordering::Release))
            });
            let got = hr.invoke("reduce", script, &json!({}));
            if let Some(raiser) = raiser {
                raiser.join().expect("raiser thread");
            }
            match (before || other_thread, got) {
                (true, Err(HookError::Cancelled)) => {}
                (false, Ok(v)) => assert_eq!(v, json!(2), "{case}"),
                (_, other) => panic!("{case}: got {other:?}"),
            }
        }
    }

    /// CAP 4 — gc threshold is constructed AND exercised: an allocation-churn
    /// loop (lots of short-lived garbage) completes under the memory cap,
    /// proving the collector runs and reclaims (no false OOM).
    #[test]
    fn gc_threshold_exercised() {
        let l = HookLimits {
            memory_bytes: 8 * 1024 * 1024,
            gc_threshold_bytes: 64 * 1024,
            ops_budget: u64::MAX,
            deadline: Duration::from_secs(30),
            ..HookLimits::default()
        };
        let hr = HookRuntime::new(l, 1);
        // Churns >> gc_threshold of transient objects but retains none.
        let out = hr
            .invoke(
                "reduce",
                "(() => { let s = 0; for (let i = 0; i < 200000; i++) { const o = { a: i, b: 'y'.repeat(64) }; s += o.a; } return s; })()",
                &json!({}),
            )
            .expect("gc churn must complete under cap");
        assert_eq!(out, json!(19_999_900_000i64));
    }

    mod real_wait {
        use super::*;

        /// CAP 5 — wall-clock deadline kills a sleep-free busy loop → typed
        /// [`HookError::DeadlineExceeded`] (op budget huge so the clock wins).
        #[test]
        fn deadline_trips_busy_loop() {
            let l = HookLimits {
                ops_budget: u64::MAX,
                deadline: Duration::from_millis(50),
                ..HookLimits::default()
            };
            let hr = HookRuntime::new(l, 1);
            let start = Instant::now();
            let err = hr
                .invoke("reduce", "(() => { while (true) {} })()", &json!({}))
                .expect_err("must trip deadline");
            assert!(
                matches!(err, HookError::DeadlineExceeded { timeout_ms } if timeout_ms == 50),
                "expected DeadlineExceeded, got {err:?}"
            );
            // Sanity: it actually stopped near the deadline, not after minutes.
            assert!(start.elapsed() < Duration::from_secs(10));
        }
    }

    /// CAP 6 — ambient-authority absence: `require`/`fetch`/`process` are
    /// `undefined`, and the ONLY non-standard `globalThis` own-property is
    /// `hylla` (delta vs a bare `Context::full` == `{"hylla"}`).
    #[test]
    fn ambient_authority_absent() {
        let hr = rt();
        // require/fetch/process undefined.
        let probe = hr
            .invoke(
                "fan_out",
                "[typeof require, typeof fetch, typeof process, typeof globalThis.hylla]",
                &json!({}),
            )
            .unwrap();
        assert_eq!(
            probe,
            json!(["undefined", "undefined", "undefined", "object"])
        );

        // Golden: injected own-props delta vs a raw Context::full == {hylla}.
        let injected: Vec<String> = serde_json::from_value(
            hr.invoke(
                "fan_out",
                "Object.getOwnPropertyNames(globalThis).sort()",
                &json!({}),
            )
            .unwrap(),
        )
        .unwrap();

        let raw_rt = RawRuntime::new().unwrap();
        let raw_ctx = RawContext::full(&raw_rt).unwrap();
        let baseline_json: String = raw_ctx.with(|c| {
            c.eval::<String, _>("JSON.stringify(Object.getOwnPropertyNames(globalThis).sort())")
                .unwrap()
        });
        let baseline: Vec<String> = serde_json::from_str(&baseline_json).unwrap();

        let extra: Vec<&String> = injected.iter().filter(|n| !baseline.contains(n)).collect();
        assert_eq!(
            extra,
            vec![&"hylla".to_string()],
            "unexpected ambient props"
        );
    }

    /// CAP 7 — calling an unregistered global is a typed script error, and the
    /// injected ops surface is golden-stable.
    #[test]
    fn unregistered_name_errors_and_ops_golden() {
        let hr = rt();
        let err = hr
            .invoke("reduce", "totallyNotAThing()", &json!({}))
            .expect_err("unregistered name must error");
        assert!(matches!(err, HookError::Script { .. }), "got {err:?}");

        // Golden injected-ops list (the `hylla` table keys).
        assert_eq!(hr.injected_ops(), ["input", "log"]);
        let keys = hr
            .invoke("fan_out", "Object.keys(hylla).sort()", &json!({}))
            .unwrap();
        assert_eq!(keys, json!(["input", "log"]));
    }

    /// CAP 8 — fresh context per invocation: a global set in hook A is invisible
    /// to hook B (no cross-hook state leak).
    #[test]
    fn fresh_context_no_state_leak() {
        let hr = rt();
        let a = hr
            .invoke("reduce", "(globalThis.leaked = 42, leaked)", &json!({}))
            .unwrap();
        assert_eq!(a, json!(42));
        let b = hr
            .invoke("reduce", "typeof globalThis.leaked", &json!({}))
            .unwrap();
        assert_eq!(b, json!("undefined"));
    }

    /// CAP 9 — fail-loud construction: the runtime from the SOLE constructor has
    /// all four guardrails live. Exercises each cap through one factory to prove
    /// none was omitted (a partially-built runtime is unrepresentable).
    #[test]
    fn all_four_guardrails_live() {
        // memory (tight) — trips. Large 200 KiB blocks provoke a clean OOM (the
        // failing allocation leaves headroom for the "out of memory" Error);
        // tiny blocks under a tight cap can degrade to a bare `null` throw
        // (module-doc caveat).
        let mem = HookRuntime::new(
            HookLimits {
                memory_bytes: 2 * 1024 * 1024,
                ops_budget: u64::MAX,
                deadline: Duration::from_secs(30),
                ..limits()
            },
            1,
        );
        let mem_err = mem.invoke("reduce", "(()=>{const a=[];for(let i=0;i<200000;i++)a.push('z'.repeat(200000));return a.length;})()", &json!({})).unwrap_err();
        assert!(
            matches!(mem_err, HookError::MemoryExceeded { .. }),
            "got {mem_err:?}"
        );
        // stack — trips.
        let stk = HookRuntime::new(
            HookLimits {
                max_stack_bytes: 96 * 1024,
                ops_budget: u64::MAX,
                deadline: Duration::from_secs(30),
                ..limits()
            },
            1,
        );
        assert!(matches!(
            stk.invoke(
                "reduce",
                "(()=>{function f(){return f();}return f();})()",
                &json!({})
            )
            .unwrap_err(),
            HookError::StackExceeded { .. }
        ));
        // ops — trips.
        let ops = HookRuntime::new(
            HookLimits {
                ops_budget: 5_000,
                deadline: Duration::from_secs(30),
                ..limits()
            },
            1,
        );
        assert!(matches!(
            ops.invoke("reduce", "(()=>{while(true){}})()", &json!({}))
                .unwrap_err(),
            HookError::Interrupted { .. }
        ));
        // gc threshold — present + churn completes (constructed & effective).
        let gc = HookRuntime::new(
            HookLimits {
                gc_threshold_bytes: 32 * 1024,
                ops_budget: u64::MAX,
                deadline: Duration::from_secs(30),
                ..limits()
            },
            1,
        );
        assert_eq!(
            gc.invoke(
                "reduce",
                "(()=>{for(let i=0;i<50000;i++){const o={x:'q'.repeat(32)};}return 7;})()",
                &json!({})
            )
            .unwrap(),
            json!(7)
        );
    }

    /// CAP 10 — determinism: `Date.now`/`Math.random` are the injected seeded
    /// clock/rng, so identical (script, input, seed) yield byte-identical output
    /// across two independent runs.
    #[test]
    fn determinism_replay_byte_identical() {
        let script = "[Date.now(), Date.now(), Math.random(), Math.random()]";
        let a = HookRuntime::new(limits(), 0x1234_5678)
            .invoke("fan_out", script, &json!({}))
            .unwrap();
        let b = HookRuntime::new(limits(), 0x1234_5678)
            .invoke("fan_out", script, &json!({}))
            .unwrap();
        assert_eq!(a, b, "same seed must replay identically");
        // Bytes, not just structural equality.
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
        // A different seed changes the rng stream (clock is fixed-base so equal).
        let c = HookRuntime::new(limits(), 0x9999_0000)
            .invoke("fan_out", script, &json!({}))
            .unwrap();
        assert_ne!(a[2], c[2], "distinct seeds must diverge rng");
        // Seed recorded for the step result.
        assert_eq!(HookRuntime::new(limits(), 42).seed(), 42);
    }

    /// CAP 10 (negative coverage — closes the falsified leak): the OTHER
    /// wallclock/entropy channels that bypass `Date.now`/`Math.random` —
    /// `new Date().getTime()`, `new Date().toISOString()`, the `Date()`
    /// function-form string, and `performance.now()` — must ALSO replay
    /// byte-identically. Before the fix these returned real wallclock and
    /// diverged across runs (W9 replay + audit honesty broken).
    #[test]
    fn determinism_all_wallclock_sources_neutralized() {
        // Each expr appears twice (two separate runs, same seed). Also assert the
        // channels are NOT still-real by checking the deterministic epoch base.
        let script = "[ \
            new Date().getTime(), \
            new Date().toISOString(), \
            Date(), \
            (typeof performance !== 'undefined' && performance ? performance.now() : null), \
            typeof performance !== 'undefined' && performance ? performance.timeOrigin : null \
        ]";
        let run = |seed: u64| {
            HookRuntime::new(limits(), seed)
                .invoke("fan_out", script, &json!({}))
                .unwrap()
        };
        let a = run(7);
        let b = run(7);
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap(),
            "wallclock/entropy channels must be byte-identical across runs"
        );
        // Anchored to the deterministic epoch (1_700_000_000_000 ms), proving the
        // real clock is not leaking. First `new Date().getTime()` == base epoch.
        assert_eq!(
            a[0],
            json!(1_700_000_000_000i64),
            "new Date() not deterministic"
        );
        assert_eq!(
            a[1],
            json!("2023-11-14T22:13:20.001Z"),
            "toISOString not deterministic"
        );
        // performance.now() is the injected clock (small monotonic tick), NOT a
        // real high-res timer; timeOrigin pinned to 0.
        assert_eq!(a[4], json!(0), "performance.timeOrigin not pinned");
        assert!(a[3].is_number(), "performance.now missing");
        // Sanity: `Date()` function-form is a non-empty string (TZ-formatted, but
        // deterministic on a host — its epoch is the injected clock).
        assert!(a[2].as_str().is_some_and(|s| !s.is_empty()));
    }

    /// CAP 10 (negative — closes the QA-flagged `Date.prototype.constructor`
    /// leak): the constructor back-reference reachable via
    /// `Date.prototype.constructor` and `(new Date()).constructor` MUST resolve
    /// to the injected deterministic Date so `.now()` / re-construction through
    /// it read the seeded clock — before the fix they reached the real Date and
    /// diverged across runs (real 2026 epoch), breaking W9 replay + audit honesty.
    #[test]
    fn date_constructor_backref_neutralized() {
        let script = "[ \
            Date.prototype.constructor.now(), \
            (new Date()).constructor.now(), \
            new (Date.prototype.constructor)().getTime(), \
            Date.prototype.constructor === Date \
        ]";
        let run = |seed: u64| {
            HookRuntime::new(limits(), seed)
                .invoke("fan_out", script, &json!({}))
                .unwrap()
        };
        let a = run(3);
        let b = run(3);
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap(),
            "constructor back-ref channels must replay byte-identically"
        );
        // Anchored to the injected epoch base (1_700_000_000_000 ms) — proves no
        // real-clock leak through the back-ref. Clock steps by 1/call, so all
        // sit within the first second of the fixed epoch.
        let epoch = 1_700_000_000_000i64;
        for (i, ch) in [&a[0], &a[2]].iter().enumerate() {
            assert!(
                ch.as_i64()
                    .is_some_and(|t| (epoch..epoch + 1000).contains(&t)),
                "back-ref channel {i} leaked real wallclock: {ch:?}"
            );
        }
        // The back-ref IS the injected Date, not the real constructor.
        assert_eq!(
            a[3],
            json!(true),
            "Date.prototype.constructor must be the injected Date"
        );
    }

    /// Result-schema enforcement: each kind rejects the wrong shape (no silent
    /// coercion) and accepts the right one.
    #[test]
    fn result_schema_enforced() {
        let hr = rt();
        // Predicate must be boolean.
        assert_eq!(
            hr.invoke("predicate", "hylla.input.n > 3", &json!({"n": 5}))
                .unwrap(),
            json!(true)
        );
        assert!(matches!(
            hr.invoke("predicate", "42", &json!({}))
                .unwrap_err(),
            HookError::ResultSchema { ref expected, got, .. }
                if expected == "boolean" && got == "number"
        ));
        // FanOut must be array.
        assert_eq!(
            hr.invoke("fan_out", "hylla.input.items", &json!({"items":[1,2]}))
                .unwrap(),
            json!([1, 2])
        );
        assert!(matches!(
            hr.invoke("fan_out", "{a:1}", &json!({}))
                .unwrap_err(),
            HookError::ResultSchema { ref expected, got, .. }
                if expected == "array" && got == "object"
        ));
        // Reduce accepts any.
        assert_eq!(
            hr.invoke(
                "reduce",
                "({merged: hylla.input.a + hylla.input.b})",
                &json!({"a":1,"b":2})
            )
            .unwrap(),
            json!({"merged": 3})
        );
    }

    /// `hylla.input` carries the resolved step data into the hook.
    #[test]
    fn input_datum_injected() {
        let hr = rt();
        let out = hr
            .invoke(
                "reduce",
                "hylla.input.nested.value",
                &json!({"nested": {"value": "deep"}}),
            )
            .unwrap();
        assert_eq!(out, json!("deep"));
    }

    /// A kind NO compiled list anticipated runs, because a declaration carried
    /// it — and its DECLARED result shape is enforced exactly as a seeded kind's
    /// is (the contract travels with the kind, not with a match arm).
    #[test]
    fn declared_kind_runs_and_its_shape_is_enforced() {
        let kinds = HookKindRegistry::with_shipped(&[HookKindDecl::new(
            "route_label",
            &[JsonShape::String],
        )])
        .expect("declaration resolves");
        let hr = HookRuntime::with_kinds(limits(), 1, kinds);

        assert_eq!(
            hr.invoke("route_label", "'fast'", &json!({})).unwrap(),
            json!("fast")
        );
        let err = hr
            .invoke("route_label", "42", &json!({}))
            .expect_err("declared shape must be enforced");
        assert!(
            matches!(err, HookError::ResultSchema { ref kind, ref expected, got }
                if kind == "route_label" && expected == "string" && got == "number"),
            "got {err:?}"
        );
        // Declaring a kind keeps the shipped seeds usable.
        assert_eq!(
            hr.invoke("predicate", "1 === 1", &json!({})).unwrap(),
            json!(true)
        );
    }

    /// An UNDECLARED kind is refused loudly, NAMING the name and the declared
    /// vocabulary — and refused BEFORE any script runs.
    ///
    /// The script is the ORACLE for the ordering half: evaluating it throws, so
    /// resolution happening after eval would surface `HookError::Script`
    /// instead of `Kind`.
    #[test]
    fn undeclared_kind_refused_by_name() {
        let hr = rt();
        let err = hr
            .invoke(
                "route_label",
                "(() => { throw new Error('script ran'); })()",
                &json!({}),
            )
            .expect_err("undeclared kind must be refused");
        match err {
            HookError::Kind(HookKindError::Unknown { name, declared }) => {
                assert_eq!(name, "route_label");
                assert_eq!(declared, "fan_out|predicate|reduce");
            }
            other => panic!("expected Unknown, got {other:?}"),
        }
    }

    /// A declaration may REPLACE a seeded kind's contract — the seeds are
    /// defaults, not a floor the user cannot move.
    #[test]
    fn declaration_replaces_a_seeded_kind() {
        let kinds =
            HookKindRegistry::with_shipped(&[HookKindDecl::new("reduce", &[JsonShape::Array])])
                .expect("declaration resolves");
        let hr = HookRuntime::with_kinds(limits(), 1, kinds);
        assert_eq!(hr.invoke("reduce", "[1]", &json!({})).unwrap(), json!([1]));
        assert!(matches!(
            hr.invoke("reduce", "({a:1})", &json!({})).unwrap_err(),
            HookError::ResultSchema { .. }
        ));
    }

    /// Each shipped seed keeps the contract the compiled enum enforced.
    #[test]
    fn shipped_seeds_carry_the_original_contracts() {
        let reg = HookKindRegistry::shipped();
        assert_eq!(reg.names(), ["fan_out", "predicate", "reduce"]);
        assert!(
            reg.resolve("predicate")
                .unwrap()
                .allows_only(JsonShape::Boolean)
        );
        assert!(
            reg.resolve("fan_out")
                .unwrap()
                .allows_only(JsonShape::Array)
        );
        let reduce = reg.resolve("reduce").unwrap();
        for shape in JsonShape::ALL {
            assert!(reduce.allows(shape), "reduce must admit {shape:?}");
        }
    }

    /// A malformed declaration is refused at declaration time, by name.
    #[test]
    fn malformed_declarations_refused() {
        assert!(matches!(
            HookKindRegistry::declare(&[HookKindDecl::new(" pad", &[JsonShape::Null])]),
            Err(HookKindError::BlankName(n)) if n == " pad"
        ));
        assert!(matches!(
            HookKindRegistry::declare(&[
                HookKindDecl::new("dup", &[JsonShape::Null]),
                HookKindDecl::new("dup", &[JsonShape::Array]),
            ]),
            Err(HookKindError::Duplicate(n)) if n == "dup"
        ));
        assert!(matches!(
            HookKindRegistry::declare(&[HookKindDecl::new("empty", &[])]),
            Err(HookKindError::EmptyResult(n)) if n == "empty"
        ));
        assert!(matches!(
            HookKindRegistry::declare(&[HookKindDecl {
                name: "bad".to_string(),
                result: vec!["bool".to_string()],
            }]),
            Err(HookKindError::UnknownShape { name, shape, .. })
                if name == "bad" && shape == "bool"
        ));
    }

    /// `HookRuntime` is `Send + Sync` (holds only config) so the engine can hold
    /// it across await points / thread pools.
    #[test]
    fn hook_runtime_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<HookRuntime>();
    }
}
