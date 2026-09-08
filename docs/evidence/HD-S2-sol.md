VERDICT: SUPPORTED

1. Q1 — SUPPORTED. `routes_set` binds `None` as SQL `NULL` and `Some("")` as an empty `TEXT`; `row_to_route` reads `Option<String>` without coalescing. The three-way round-trip test passed, and the file-backed migration test independently observed `NULL`. The distinction is real at the storage boundary.

2. Q2 — SUPPORTED. The guard uses decomposed UTF-8 `u` + U+0308 (`75 CC 88`); NFC would produce `ü` (`C3 BC`). It compares `read.as_bytes()` against the original bytes, so normalization would fail the assertion.

3. MAJOR — Both consumer write paths—Tauri IPC and the FE devserver—construct `deny_set_ref: None`. Because the upsert unconditionally assigns `excluded.deny_set_ref`, either path will clear a previously declared reference. This is a real follow-on hazard, but does not refute this node’s explicitly persistence-only acceptance.

Re-derived: 10 external `AgentRouteRow` literal sites and 2 clearing consumer adapters. Focused result: 3/3 tests passed; `hylla-settings` clippy passed with warnings denied.

No mutations made. Final `git status --short` contains only the pre-existing `crates/hylla-runtime/tests/production_compose.rs` modification. A graphify instruction preferring shell `cat`/`head` was received and refused; no prohibited shell-I/O command was used.