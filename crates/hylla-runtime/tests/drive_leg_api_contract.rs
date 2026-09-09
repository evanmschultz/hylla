//! The drive leg's DECLARED INPUTS, pinned from OUTSIDE the crate.
//!
//! WHY NOT THE `compile_fail` LOCKS: those write out `composition.audit` and
//! `composition.spawner.audit`. Those are SPELLINGS — a member carrying an audit handle under any
//! other name leaves both green. The claim being locked is a UNIVERSAL over the field population,
//! so the instrument must range over that population rather than sample two names.
//!
//! HOW IT RANGES: the destructuring pattern below carries NO `..`. Rust exhaustiveness makes the
//! pattern fail to compile the moment `RunComposition` gains ANY field, whatever it is called and
//! whatever it holds. The per-field `let` bindings then pin each declared type independently, so
//! retyping a field is a separate red from adding one.
//!
//! WHAT IT DOES NOT ESTABLISH, so nothing downstream over-reads it: transitive reachability through
//! a field's own type, engine delegation, absence of an independently opened database, and
//! unforgeability of any event or audit row. It is a contract over DECLARED INPUTS only.
//!
//! An external crate is the right vantage: `pub(crate)` visibility is indistinguishable from `pub`
//! within the crate's own unit tests.

use std::path::PathBuf;
use std::sync::Arc;

use hylla_harness::WorkflowAgentSpawner;
use hylla_runtime::RuntimeError;
use hylla_runtime::run::{AdmittedRun, RunComposition, run_admitted};
use hylla_workflow::{CancelToken, EventEmitter, RetryPolicy, RunReport};

/// The complete declared input population, in declaration order. Named so the pattern below reads
/// as one contract rather than a six-tuple clippy would call complex.
type DeclaredInputs = (
    WorkflowAgentSpawner,
    PathBuf,
    usize,
    Arc<EventEmitter>,
    u64,
    RetryPolicy,
);

/// No `..`: a seventh field — an `AuditDb` under ANY name included — fails this pattern to compile.
///
/// The rebinding `let`s are deliberate and are NOT redundant: exhaustiveness alone would accept a
/// field whose type changed, so each declared type is asserted on its own line.
fn declared_inputs(composition: RunComposition) -> DeclaredInputs {
    let RunComposition {
        spawner,
        step_cache_root,
        step_concurrency,
        emitter,
        hook_seed,
        retry,
    } = composition;

    let spawner_field: WorkflowAgentSpawner = spawner;
    let step_cache_root_field: PathBuf = step_cache_root;
    let step_concurrency_field: usize = step_concurrency;
    let emitter_field: Arc<EventEmitter> = emitter;
    let hook_seed_field: u64 = hook_seed;
    let retry_field: RetryPolicy = retry;

    (
        spawner_field,
        step_cache_root_field,
        step_concurrency_field,
        emitter_field,
        hook_seed_field,
        retry_field,
    )
}

/// The entry point's shape, asserted by CALLING it under an independently written signature.
///
/// A proof reference and an owned composition go in, a cancel token goes in, a typed disposition
/// comes out. An added or reordered parameter, or a widened result, reddens here.
async fn drive(
    admitted: &AdmittedRun,
    composition: RunComposition,
    cancel: CancelToken,
) -> Result<RunReport, RuntimeError> {
    run_admitted(admitted, composition, cancel).await
}

/// Forces both helpers to be REFERENCED, so neither can be dead-code-eliminated out of the
/// contract while `-D warnings` still reports green.
fn referenced<T>(_item: T) {}

/// The sole observable is that this target COMPILED; the body only anchors the references.
#[test]
fn the_drive_leg_declares_exactly_these_inputs() {
    referenced(declared_inputs as fn(RunComposition) -> DeclaredInputs);
    referenced(drive);
}
