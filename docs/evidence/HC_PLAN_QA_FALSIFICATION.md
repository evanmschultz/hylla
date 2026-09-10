OPUS FALLBACK LENS — cross-family independence NOT satisfied (codex exhausted).

VERDICT: REFUTED · node HC-plan-qa-falsification · 2 BLOCKING, 3 MAJOR, 2 MINOR

- **BLOCKING** | `HC-10.json:64` | `"Implement both transport adapters over the same projector. Test their in-process handlers/off-Tauri cores... Register the Tauri command and HTTP route."` | Wire claimed, function tested. Acceptance says "through HTTP and Tauri"; oracle uses a transport-boundary adapter and `HC-10.json:63` forbids a listener. Omitting the `.route` at `crates/hylla-fe-api/src/bin/devserver.rs:667` and the `generate_handler` entry at `app/src-tauri/src/lib.rs:246-350` leaves every assertion GREEN. Only router-level test is a `Router::` text heuristic at `devserver.rs:2907-2941`.
- **BLOCKING** | `HC-4.json:43` | `"fail with the typed Interrupted outcome carrying the low declared budget"` | False against bytes. `Halt::Ops(n)` at `hooks.rs:704-705` carries `budget+1` interrupt ticks, not the budget; existing lock asserts `ops > 10_000` (`hooks.rs:1196`). Deadline is checked first (`hooks.rs:698-703`), so `DeadlineExceeded` can pre-empt.
- **MAJOR** | `HC-6.json:10` | `"HC-5 is not a prerequisite; after HC-4, HC-5, HC-6 and HC-7 have disjoint paths."` | Contradicts its own `blocked_by ["HC-5","HC-4"]` (`:13-16`) and `HC-SEAL.json:10`. Paths re-derived disjoint. This is round-1 MAJOR-3 with operands swapped — the repair fixed HC-5 and minted the mirror in HC-6.
- **MAJOR** | `HC-6.json:51` | `"peak active bage-file work of exactly 1 and 3"` | Race observable; `HC-6.json:135` forbids the barrier that would make 3 deterministic. Correct code can go RED (`pipeline.rs:962-971`).
- **MAJOR** | `HC.json:40` | `"require_children_complete": false` | Contradicts `HC.json:36`; checker GREEN.
- **MINOR** | `HC-10.json:10` | objective with no `PLANNER_SIZING:` | 9 of 10 children carry one; `HC-SEAL.json:29` clause unevaluable for HC-10.
- **MINOR** | `HC-2.json:64` | `"replace closure-authorizing DL-10 docstrings"` | Does not name the false docstring at `audit_agent.rs:63-64`.

Failed attacks (do not repeat): FeApi ownership — events bypass `FeApi` entirely; TS barrel `index.ts`; all other shared-file pairs correctly ordered.

recorded: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/44-2026-09-08-hardcode-conformance/HC-plan-qa-falsification.json`

Process: `brief.py` refused by the planner/QA allowlist; graded from records directly. No shell-I/O-preference instruction received.
