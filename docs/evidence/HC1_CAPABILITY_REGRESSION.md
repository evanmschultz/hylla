# HC-1 shipped a §1 violation and a capability REGRESSION — re-derived by the orchestrator

`HC-1`'s build-QA falsification returned REFUTED with two BLOCKING, both VERIFIED. I re-derived both
against real bytes rather than accepting the lens, and both hold.

## BLOCKING-1 — the composite feature is unreachable end to end, and the transports LOST capability

`load_declared` has exactly ONE production caller: `crates/hylla-cli/src/cmd/workflow.rs:199`. The
devserver and the Tauri command still call plain `WorkflowDefinition::load`. Every transport
typed-deserializes BEFORE persisting, and `Node` carries `deny_unknown_fields` over exactly five
variants, so `{"kind":"composite",…}` is REFUSED at both.

**The regression is the sharper half.** Before `80923418`, `def.rs` carried `Judge` and `Fusion` as
live serde variants, so `{"kind":"judge",…}` was declarable over HTTP and IPC. At HEAD **neither
`judge` nor `composite` is declarable over either transport.** Removing the compiled variants was
correct; removing them without moving the transports to `load_declared` traded a working declaration
surface for none. `CompositeLibrary::resolve` has no reachable production input — the CLI reads
declarations nothing can create.

`app/src-tauri/src/settings_cmds.rs` is named in `HC-1.paths` and received ZERO bytes in that commit,
against an objective that says "migrate the HTTP/Tauri declaration fixtures within paths".

## BLOCKING-2 — DL-196 is RELOCATED, not removed

`const SHIPPED_COMPOSITES: [&str; 2]` at `def.rs:373` is two `include_str!` calls. `insert_json` has
exactly two occurrences in that file and none in any production consumer, so adding a composite means
editing a file inside the crate source tree and RECOMPILING. HYLLA §1: *"Our own defaults ship as
downloadable, user-editable DEFINITIONS, never as compiled-in behaviour."* A compiled `Node::Judge`
was traded for a compiled JSON string literal, and the user-facing property DL-196 exists for is
still unmet.

The acceptance clause's own oracle exercises edit-changes-trace through `std::fs::read_to_string` +
`insert_json` inside `e2e_golden.rs` — a route with zero production callers. It proves a MECHANISM,
not a shipped capability, which is the distinction the fixture rule exists to force.

## Why this is recorded here rather than fixed in HC-1

`HC-1` is `complete` and terminal. The obligation belongs to the `HC-R3` chain, which exists for
exactly this: `HC-R3-1` owns `resolve` validation, `HC-R3-2` shipped the `workflow_composites` store
(the run-time admission path `insert_json` needs), and the transport migration to `load_declared` is
what closes BLOCKING-1. **Both findings must appear in HC-R3's acceptance, or the chain can complete
with the feature still unreachable and still compiled in.**

*Falsifiable: a transport accepting `{"kind":"composite",…}` today; a production `insert_json` caller
outside `def.rs`; a composite added without recompiling.*
