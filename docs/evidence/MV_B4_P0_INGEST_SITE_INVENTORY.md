# MV-B4-P0 — enumerated ingest-site inventory

Executed 2026-08-26. Produced for `MV-B4-e2`'s sizing, which may not rest on an estimate.

## The three integers

| figure | value | what it measures |
|---|---|---|
| total call sites | **63** | every call to any ingest entrypoint, minus one internal forwarder |
| sites with NO runtime | **54** | 51 `cfg(test)` + 2 production unconditional + 1 production conditional |
| no-runtime sites ingesting ELIGIBLE content | **51** | the migration set |
| of those, sites that actually reach the guard | **42** | the assertions that go RED |

**The circulating estimate of ~44 was SEVEN LOW, not high.** It coincidentally approximates the
42 that break, but it was never a bound on the migration set. Nine of the 51 reject before reaching
the eligibility stage — cancelled, dirty-tree, non-committed-snapshot and non-committed-meta arms —
so they need the runtime attached but produce no red assertion.

## Reproducible commands

Run from the worktree root. **A count whose command is not stated cannot be re-derived**
(METHODOLOGY §11.3 rule 4).

```
# A — enumeration across all five public entrypoints
rg -n --no-heading -e '\.ingest\(' -e '\.ingest_allow_dirty\(' -e '\.ingest_with_cancel\(' \
  -e '\.ingest_with_operation_identity\(' -e '\.ingest_with_publication\(' crates app/src-tauri/src | sort

# B — which sites already attach a runtime
rg -n --no-heading with_content_embedding crates app/src-tauri/src

# C — COMPLETENESS ORACLE. This is the command that matters.
rg -no '\.ingest[a-z_]*\(' crates app/src-tauri/src | rg -o '\.ingest[a-z_]*\(' | sort | uniq -c

# D — private-forwarder sites that even the five-pattern set misses
rg -n '\.ingest_inner\(' crates app/src-tauri/src
```

## Why the completeness oracle is the load-bearing step

The pattern set has now been wrong **twice**, in the same direction, and each time the error was
invisible to the pattern being used:

1. The original two-pattern set (`ingest`, `ingest_with_cancel`) missed **10** sites — eight of them
   inside `pipeline.rs`'s own `#[cfg(test)]`.
2. The corrected five-pattern set still missed **2** — `pipeline.rs:2147` and `:2165` call the
   PRIVATE `ingest_inner` directly, to vary concurrency in
   `parallel_run_report_is_identical_to_serial_baseline`.

Command C is what found the second miss: it enumerates every `.ingest*(` spelling that exists and
counts them, rather than asking whether a chosen list matches. **Any future re-derivation runs C
first and builds its pattern set from the output** — never the reverse.

## Production sites (3, plus one internal forwarder)

| site | entrypoint | runtime |
|---|---|---|
| `crates/hylla-cli/src/cmd/ingest.rs` | `ingest_allow_dirty` | CONDITIONAL — none when the declaration is absent |
| `crates/hylla-fe-api/src/api.rs` | `ingest_with_publication` | NONE — via `code_only_pipeline` |
| `crates/hylla-mcp/src/tools/ingest.rs` | `ingest` | NONE — built with a turbofish, so a literal `IngestPipeline::new` grep misses it |

`pipeline.rs`'s in-crate forwarder is not a distinct site.

**Their eligibility is NOT statically resolvable** — all three ingest a user-supplied repository. That
is reported as an honest gap and excluded from the 51 rather than guessed at.

## Test sites

Nine already attach a runtime and are unaffected. Fifty-one do not; every one of their fixtures
writes non-empty parsed source, and **zero contentless fixtures were found**. Two cells
(`pipeline.rs:2489`, `:2526`, tsconfig + README only) rest on a routing assertion rather than an
executed eligibility read — if `MV-B4-e2` needs them exact, run the ingest and read the report's
ineligible count.

The head case the guard directly refutes is in `crates/hylla-ingest/tests/embedding_pipeline.rs`,
which asserts a vector-less ingest of a real fixture repo SUCCEEDS. It must be INVERTED, not deleted.

RE-DERIVE every line number before acting on it; this inventory names files and anchors, and the
files move.

## Measured consequence for the ruled arm

Attaching a runtime costs about one line per site **given a shared helper**. Declaring vector-less
explicitly would cost about one line per site **too** — so the alternative arm's ergonomic saving
over the ruled arm is **zero** once the helper exists, while it additionally ships a production
escape hatch from the embeddings invariant. The measurement independently supports the arm-A ruling
rather than merely agreeing with it.

## Ordering tension this probe surfaced

`reconcile_working_band` is a WRITE — it deletes stranded GDD working residue — and it runs BEFORE
the `ChangeSet` exists, so before eligibility can be known. A guard keyed on eligibility is therefore
pre-publication but NOT pre-mutation.

There is a precedent guard above reconcile, and an existing test locking that stronger ordering for
the committedness check. The precedent does not transfer: that guard inspects CONFIG, which is
available at entry, while eligibility requires the built `ChangeSet`. See the ruling recorded on
`MV-B4`.
