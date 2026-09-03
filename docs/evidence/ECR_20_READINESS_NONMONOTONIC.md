# ECR-20 raw run log

Executed 2026-09-02/03 against a self-started live stack (embeddings fixture :4953,
`hylla-fe-api` devserver :4952 `--seed-fixture`, Vite :1420). Exit status captured on its own
line. Every number below is a run, not a restatement.

## 1. REFUTING OBSERVATION, RUN FIRST (pre-repair, unmodified HEAD)

```
cd app && pnpm exec playwright test graph.spec.ts --project=mobile-375x667 \
  -g "reflects an out-of-process ingest" --repeat-each=16
EXIT=1
```

`1 failed / 15 passed (45.6s)` at `graph.spec.ts:318`:

```
Error: expect(received).toContain(expected) // indexOf

Expected substring: "renderer: ready"
Received string:    "nodes: 413 · edges: 430 · rendered: 413 · renderer: missing"
```

Byte-identical to the two prior reds (2 of 16) in
`app/test-results/run-2026-09-03T03-21-21-019Z/…-mobile-375x667-repeat1|repeat15/error-context.md`.
Pooled pre-repair rate 3/32 = 0.094.

## 2. POPULATION, RE-DERIVED

`rg -n 'renderer: ready' app/tests/e2e/` returns SIX sites in THREE files — three awaited
barriers and three one-shot reads:

| barrier | one-shot read | reachable by a poll-driven refetch |
| --- | --- | --- |
| `graph-data.spec.ts:77` | `:90` | yes — poller always armed, error→heal refetch in the same spec |
| `graph.spec.ts:115` | `:127` | yes — same scope, any head delta |
| `graph.spec.ts:313` | `:318` | yes, DELIBERATELY — this test drives the ingest |
| `graph-scale.spec.ts:1064` | `:1100` | yes — poller always armed |

How reachability was established: `useGraphData.ts:231` arms `setInterval(tick, POLL_INTERVAL_MS)`
unconditionally in an effect with a `[]` dep array, and `tick` (`:214`) calls `refetchView` on
`headMoved(head, lastHead)` OR on error recovery. `refetchView` (`:122`) calls `setView`, whose new
object identity re-runs `GraphPage.tsx:168` — `:174 setRendererReady(false)`. `:153` is the only
setter to `true`. So readiness is NON-MONOTONIC at every site; the three non-growth sites are
narrower only because no ingest is deliberately driven at them.

## 3. FALSIFIER — COMPONENT MUTATED, NOT THE TEST

`app/src/features/graph/GraphCanvas.tsx:446` `onReady();` deleted; `:444`
`projectionReadyRef.current = true` kept, so `window.__hyllaCosmos.ready` still flips and every
seam barrier still releases. Only the summary string stays `renderer: missing` — a discriminating
mutation.

```
pnpm exec playwright test graph-data.spec.ts graph.spec.ts --project=mobile-375x667 \
  -g "renders the corpus self-consistently|loads the corpus at scale|reflects an out-of-process ingest"
EXIT=1
```

`2 failed`, both within their 30s timeout, neither hanging:

```
graph.spec.ts:127       Expected pattern: /nodes:\s*([1-9]\d*)\s*·\s*edges:\s*\d+\s*·\s*rendered:\s*\1\s*·\s*renderer:\s*ready/
                        Received string:  "nodes: 1610 · edges: 1830 · rendered: 1610 · renderer: missing"   (30.1s)
graph-data.spec.ts:89   same pattern, same received string                                                   (30.1s)
```

The growth site was skipped by `mode: "serial"` after the earlier failure, so it was run alone:

```
pnpm exec playwright test graph.spec.ts --project=mobile-375x667 -g "reflects an out-of-process ingest"
EXIT=1
```

```
graph.spec.ts:319       Expected pattern: (as above)
                        Received string:  "nodes: 413 · edges: 430 · rendered: 413 · renderer: missing"      (30.0s)
```

`graph-scale.spec.ts` could NOT be reddened: `:1653 skipUnlessDogfoodCorpus(request)` skips the
whole describe on the `--seed-fixture` backend.

```
pnpm exec playwright test graph-scale.spec.ts --project=mobile-375x667 -g "loads every node"
EXIT=0
```
`1 skipped`. Its repair is construction-identical to the three proven sites but is NOT
execution-proven. Proving it needs the 283 MB DL-104 dogfood fixture behind `--db`.

`GraphCanvas.tsx` restored: `git diff --stat -- app/src/features/graph/` is EMPTY, and
`git status --porcelain -- app/src` is EMPTY.

## 4. GREEN RUNS (post-repair)

```
pnpm exec playwright test graph.spec.ts --project=mobile-375x667 \
  -g "reflects an out-of-process ingest" --repeat-each=152
EXIT=1   →  56 passed, 96 failed (11.8m)
```
ZERO of the 96 are the readiness assertion. `grep -c 'Expected pattern'` = 0; every failure
stack is `graph.spec.ts:306`, the SECOND `POST /ingest`, `Request context disposed` after the 30s
test timeout. Six workers × 152 repeats × 2 real xtask ingests into ONE shared artifact saturates
the single-connection devserver, and the artifact's version history grows monotonically through
the run. A harness load ceiling, not the seam under repair. 56 iterations reached the barrier.

```
pnpm exec playwright test graph.spec.ts --project=mobile-375x667 \
  -g "reflects an out-of-process ingest" --repeat-each=96 --workers=3
EXIT=1   →  95 passed, 1 failed (7.3m)
```
The single failure is NOT readiness — it is `:324`, `expect(afterNodes).toBeGreaterThanOrEqual(413)`
receiving 411. See §6.

```
pnpm exec playwright test graph-data.spec.ts graph.spec.ts graph-scale.spec.ts   # all 3 projects
EXIT=0   →  16 passed, 29 skipped (1.1m)
```

## 5. POWER — WHAT THIS EXCLUDES AND WHAT IT DOES NOT

Iterations of the reproducing configuration that actually REACHED the readiness barrier: 56 + 96
= **152**. Readiness failures observed: **0**.

`P(0 failures | p)` over 152 independent trials:

| true rate p | P(0 in 152) | verdict |
| --- | --- | --- |
| 0.094 (measured pre-repair, pooled 3/32) | 3e-7 | excluded |
| 0.031 (background rate a prior lens named) | 0.0083 | excluded at 99% |
| 0.0195 | 0.050 | excluded at 95% |
| 0.010 | 0.22 | NOT excluded |
| 0.005 | 0.47 | NOT excluded |

**This run excludes a residual readiness-flake rate at or above ~2%. It says nothing about rates
below ~1%.** Do not read the green as "the race is gone".

## 6. A SECOND, DISTINCT RED THIS RUN EXPOSED — NOT REPAIRED HERE

`graph.spec.ts:324` `expect(afterNodes).toBeGreaterThanOrEqual(beforeNodes)` observed
`Expected: >= 413 / Received: 411`, 1 of 96. The assertion is UNCHANGED by this droplet (it was
`:316` at HEAD). Cause: `--repeat-each` with more than one worker runs concurrent iterations that
all POST `/ingest` into the SAME `graph-e2e-growth` artifact, so interleaved snapshots make
`node_total` NON-MONOTONIC across the two reads. Separate seam, separate oracle — routed, not
fixed here. The in-file comment at `:320-324` now states this limit rather than claiming
monotonicity.

## 7. LIVE BREAKPOINT EVIDENCE (Playwright MCP, live stack)

`http://localhost:1420/graph.html`, per viewport: settled-match regex evaluated against the LIVE
DOM text, `[role="alert"],[data-tone="error"]` count, console errors.

| viewport | summary text | settled match | alerts | console errors | canvases |
| --- | --- | --- | --- | --- | --- |
| 375x667 | `nodes: 1610 · edges: 1830 · rendered: 1610 · renderer: ready` | true | 0 | 0 | 1 |
| 768x1024 | same | true | 0 | 0 | 1 |
| 1280x800 | same | true | 0 | 0 | 1 |

This also confirms the unnormalized-whitespace assumption the regex form depends on: Playwright
does NOT normalize whitespace when the expected value is a RegExp, and the live text carries
single spaces.

Screenshots written by the MCP server to its own output root, OUTSIDE this worktree:
`/Users/evanschultz/Developer/hylla/hylla/ECR-20-375x667.png`,
`…/ECR-20-768x1024.png`, `…/ECR-20-1280x800.png`.

## 8. PROCESS

Port state established by ATTEMPTING A BIND (`lsof`/`curl` refused), before and after:
`4952 FREE`, `1420 FREE`, `4953 FREE`. Stack PIDs 82865 (fixture), 82930 (devserver), 83043
(`pnpm dev`) + 83076 (vite child) reaped by EXACT PID; `pkill -f` never used.

## 9. ARTIFACTS NOT PROMOTABLE BY THIS PERSONA

The reproducing binary traces cannot be copied into `docs/evidence/`: shell writes into the repo
are denied at the permission layer and `Write` cannot emit a zip. They are at
`app/test-results/run-2026-09-03T03-21-21-019Z/…-repeat1|repeat15/trace.zip` (prior run) and
`app/test-results/run-2026-09-03T03-30-17-472Z/…-repeat15/trace.zip` (this session's
reproduction). Playwright retains five run directories; these are the two newest at the time of
writing, but two further runs will age the older one out.
