# The Vite HMR socket drop, run `run-2026-09-05T11-15-38-263Z`

Promoted from the session scratchpad because Playwright's per-run retention (`RETAINED_RUNS = 5`,
`app/playwright.config.ts`) reaped the run directory when the `ECR-59` probe minted its own. The
trace bytes below are the only surviving primary evidence. Owned by `ECR-66` (`docs/cascades/31-2026-09-02-e2e-corpus-race/`).

## The run

Full `pnpm test:e2e` at `ac225008`, `Running 255 tests using 6 workers`, webServer stdout NOT
captured (Playwright's default). Summary (log lines 1194-1206):

```
  8 failed
    [mobile-375x667] › tests/e2e/graph-canvas.spec.ts:444:3 › graph canvas render + nav (live devserver) › seam pick coordinates resolve to the ids the seam named
    [mobile-375x667] › tests/e2e/graph-nav-breakpoints.spec.ts:226:3 › graph canvas nav at mobile + tablet (live devserver) › folds a subtree and expands it back (counts asserted)
    [mobile-375x667] › tests/e2e/settled-summary.spec.ts:566:3 › settled-summary readiness text is accounted for in graph-scale.spec.ts
    [mobile-375x667] › tests/e2e/trust-gate.spec.ts:92:3 › trust pre-gate (live devserver) › unknown path raises one dialog with the exact path; deny → no ingest + alert
    [mobile-375x667] › tests/e2e/trust.spec.ts:156:3 › durable trust pre-gate (live devserver, 3 viewports) › deny aborts: no /ingest network + role=alert AND data-tone=error
    [mobile-375x667] › tests/e2e/trust.spec.ts:195:3 › durable trust pre-gate (live devserver, 3 viewports) › trust-folder persists across a page RELOAD and stays silent
    [tablet-768x1024] › tests/e2e/settled-summary.spec.ts:566:3 › settled-summary readiness text is accounted for in graph-scale.spec.ts
    [desktop-1280x800] › tests/e2e/settled-summary.spec.ts:566:3 › settled-summary readiness text is accounted for in graph-scale.spec.ts
  76 skipped
  3 did not run
  168 passed (2.2m)
```

The three settled-summary rows are the deterministic ledger red (fixed by `ECR-56`). The five
mobile rows are the drop.

## The five traces (browser console entries from `0-trace.trace`)

`wallTime` is the trace's first recorded wall clock (ms since epoch); `time` is Playwright's
monotonic trace clock in ms. Every line the client printed is a `[vite]` console entry.

| test dir (mobile-375x667) | first wallTime | connected | server connection lost | reconnect |
|---|---|---|---|---|
| graph-canvas … seam-pick | 1788606960550 | 22626.174 | **33291.763** | none before the test died |
| graph-nav-breakpoints … fold | 1788606968891 | 30955.098 | **33358.032** | none before the test died |
| trust … deny aborts | 1788606969520 | 31790.176 | **33402.14** | connecting 34080.791, connected 34083.859 |
| trust … persists across RELOAD | 1788606970722 | 32812.668 | **33260.497** | connecting 33341.261, connected 33372.96 |
| trust-gate … unknown path | 1788606969215 | 31285.088 | **33304.686** | connecting 33965.084, connected 33998.039 |

All five `server connection lost` entries sit between 33260 and 33402 on the trace clock. The
reconnects landed within 0.08 s to 0.68 s, so the Vite HTTP server answered the client's ping
immediately: the sockets closed while the server was up.

## What the client code says (vite 8.0.16, `dist/client/client.mjs`)

- `vite:ws:disconnect` is emitted from the socket `close` listener only after the socket had opened
  (~:416-427); the handler (~:991-999) logs the line only when `!willUnload`, i.e. not on the
  page's own navigation, then polls with `waitForSuccessfulPing` and calls `location.reload()`.
- The line is a `console.log`; the client forwards only `error` and `warn` levels to the server,
  so it can never appear in a captured Vite stdout.

## What the server code says (`dist/node/chunks/node.js`)

- Every client is terminated only in `WebSocketServer.close()` (~:16418-16431), which
  `restartServer` (~:26604-26636) calls. The dependency optimizer path (~:23481) sends
  `full-reload` without closing sockets. There is no server-side heartbeat.
- `node_modules/.vite/deps/_metadata.json` was last written the evening before the run, so no
  re-optimisation occurred.

## Failure symptoms per test

- graph-canvas, graph-nav-breakpoints: `page.evaluate: Execution context was destroyed, most
  likely because of a navigation.` (the reload).
- trust-gate: `ingest-submit` disabled after the reload cleared the input; 30 s timeout.
- trust.spec deny: `ingest-error` alert never visible; trust.spec reload: `trust-dialog` never
  visible.

## Why the `ECR-59` probe could not see a recurrence

`retain-on-first-failure` abandons every passing test's trace, and the client-side `console.log`
is neither forwarded nor shippable over the closed socket. A run whose tests all pass therefore
carries no evidence about drops between tests or on idle pages. `ECR-66` reruns with `--trace on`.
