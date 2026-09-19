# Follow-ups raised by reviews, 2026-09-18

Findings the closing reviews classed as FOLLOW-UP (not blocking) during the kanban-over-MCP and phone-is-Hylla
waves. Each becomes a kanban card once Hylla's own kanban-over-MCP workflow runs; until then this file is the
list. Sources are the review reports in the session scratchpad.

## Storage
- CLOSED `ad4ebade`. Reads on a `LibsqlStorage` connection do not take the write gate, so a read during another
  task's open transaction on the same connection sees uncommitted state — the root cause behind the
  lost-error-code race. Now reads take the same write gate: `lock_read`
  (`crates/hylla-storage-libsql/src/lib.rs`), called from `reads.rs`, `artifact.rs`, `vector.rs`,
  `search.rs`, `mapping.rs`, `external_facts.rs`, `activation.rs`; streaming reads (`row_stream`) take
  the gate per step through `ReadHandle`.
- CLOSED `ad4ebade`. `crates/hylla-settings/src/retry.rs` has its own `is_retryable_lock` with the same
  lost-error-code blind spot. Now `classify` maps a non-error code (0/100/101) to `LostCode`, retried inside
  `execute_with_lock_retry` and returned raw at exhaustion, never reported as contention. Migration
  statements inside an open also retry `LostCode` (`run_with_lock_retry`). Residual: the open's pragma
  preamble and version read go through `open_lock_code`, which recognises only `is_retryable_lock`, so a
  lost code there is returned raw without a retry — fails loud, not misreported.

## Desktop remote terminal (app/src-tauri)
- The fanout's waiter-tail `deliver` path in `pty/session.rs` has no test.
- `osc_max_bytes` on the live phone path is not exercised end to end.
- CLOSED `87c45e18`. `RemoteAuth::stored_pairing` has no callers. `RemoteAuth` itself was removed with the
  plaintext pairing path; `rg "stored_pairing|RemoteAuth"` over `app/src-tauri`, `mobile`, `crates` finds nothing.
- The OSC selector parser caps selectors at 5 digits.
- The resync "Size kick" after a lag is not implemented.
- Stray 1-byte file `app/src-tauri/src/modules/remote/pairing.rs.impl-scratch` (deletion needs approval).

## Phone (app/src/mobile, mobile/)
- CLOSED `75815c44`. CSP `connect-src ws: http:` allows any host; CSP cannot express LAN-only. Now
  `mobile/src-tauri/tauri.conf.json` has `connect-src 'self' ipc:` (traffic goes through the native encrypted
  link), locked by `app/src/mobile/mobileCsp.test.ts`.
- The dev path on a physical iPhone likely needs vite bound to a LAN host (TAURI_DEV_HOST); only the simulator
  path is proven.
- `mobile/src-tauri/src/lib.rs` doc comment and `mobile/src-tauri/Cargo.toml` description still say "Hylla
  Mobile" and mention the retired board-URL persistence.
- Generated `gen/apple` files (`project.pbxproj`, `hylla-mobile_iOS/Info.plist`) are rewritten by every build
  and take the last build's identity; decide whether they stay committed or become regenerated build products.

## Encrypted link (phone side)
- `mobile/src-tauri/src/link_commands.rs` compiles `MAX_FRAME` (4 MiB) and `HANDSHAKE_TIMEOUT` (5 s) to mirror the desktop's declared values; HYLLA §1 wants them declared (e.g. carried in the pairing link or sent by the desktop after CONFIRM).
- `link_pair` stores the desktop pin right after sending CONFIRM, before knowing the desktop admitted it.
- One live link at a time on the phone; decide whether `/ws` and `/rpc` need one link each (W1).

## Workflows
- CLOSED `07310c6d`. `judge.json` and `fusion.json` prompt keys (`workflow/judge/score`,
  `workflow/fusion/compose`) are shipped in `crates/hylla-workflow/definitions/prompts/workflow.json` and
  seeded by `seed_shipped_defaults`, which refuses a shipped composite whose key is missing. Whether audit and
  fusion sub-agent spawns now carry their prompt is not re-checked.

## Process and housekeeping
- Four stale workflow worktrees under `.claude/worktrees/wf_*` (based on `ed9b4e24`) and their branches, and
  reviewer mutation copies under `/private/tmp/claude-501/mut*` — deletion needs approval.
- Cascade 63/64 records describe the retired design (board URL shell, static phone page); the work now runs as
  workflows. Retire them in the cascade triage.
- Open developer questions: container level (DL-348 item 2), process fork (A)/(B), safeguards 1 and 3-7, the six
  missing founding requirements M1-M6, content-once edge design (DL-348 item 7).
