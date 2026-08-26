# EMB2-ALL-SURFACES — durable node table

## Status: **OPEN — PARTIALLY SHIPPED, NOT RE-DISPATCHABLE.** Amended 2026-08-09 by a seven-lane audit.

> **⚠ THIS PLAN MUST BE RE-CUT BEFORE ANY FURTHER EMB2 DISPATCH.** Six byte-verified defects; two
> would cause a builder to redo shipped work, and one invalidates the file's own dependency graph.
> AMENDMENT only — the re-cut is still owed; the claim sweep it waited on is complete.
>
> **E1 · THE `blocked_by` GRAPH HAS 19 DANGLING IDS — the rule this file states at `:160` is
> violated wholesale by this file.** Ids referenced in a `blocked_by` with no row in this file:
> `J4` (`:137`) · `J1, J2b, J3` (`:147`) · `F2-r, F2-w` (`:144`) · `F3-r, F3-w` (`:145`) ·
> `B-2, B-3` (`:139, :333`) · prose-only `C1a…C7` (`:158`), `C6b` (`:353`), `SF1a` (`:77`),
> `SF1b` (`:82`), F4's `a1/a2/P` (`:159`).
> **WORST: `A-fn` is struck through as SUPERSEDED at `:138`, yet is still named in FIVE live edges**
> — B (`:139`), C (`:140`), D (`:141`), F1 (`:142`), Z (`:149`) — and its stated replacements
> `A-fn-a`/`A-fn-b` have no rows either. Every consumer edge points at a retired id.
> `:156-160` ADMITS the graph "is NOT CLOSED" but omits `A-fn`, `F2-r/w`, `F3-r/w`, `B-2/B-3` — the
> admission is itself incomplete on 8 ids, including the 5-edge breakage.
>
> **E2 · TWO NODES RE-PLAN WORK THAT IS ALREADY SHIPPED.**
> `:41-46` calls a typed timeout discriminator "load-bearing for EMB2-P" and says "without one,
> EMB2-P's acceptance is unexecutable", requiring J to add it. **`LlmError::Timeout` ALREADY EXISTS**
> — `crates/hylla-llm/src/traits.rs:36`, with `openai_compat.rs:374,408` shipping tests that assert
> `Timeout` ≠ `Transport`. A named unexecutable-acceptance blocker that is already closed.
> `:29,:35-36` claims `ContentEmbeddingRuntime::new` takes `Arc<dyn Embedder>` so structural
> exclusion "REQUIRES changing that signature ⇒ EMB2-J necessarily edits `embedding.rs`, file count
> rises to ≥3". **The newtype is SHIPPED** — `embedding.rs:559-560 pub fn new(embedder:
> BoundedEmbedder, …)`, struct field `:515`. **J's entire ≥3-file / over-budget / RISKY
> justification rests on an edit already made.** Re-size J from scratch.
>
> **E3 · THE `Z` ORACLE'S BASELINE IS STALE AND THE NEAR-MISS IT WARNS ABOUT HAS HAPPENED.**
> `:313-314` says `rg 'EMBED_CONTENT_ALGO: &str' crates app/src-tauri` gives a "pre-drop baseline:
> THREE" and that "the required transition is 3→1, never 3→2+1". Re-executed: **FOUR** —
> `content_runtime.rs:31` (the canonical const A-const landed) plus the three originals at
> `hylla.rs:243`, `common.rs:178`, `devserver.rs:112`. **The canonical was added and none of the
> copies were removed: that IS 3→2+1, already.** The oracle now under-reports survivors.
> `resolve_content_embedding_runtime` is duplicated the same way (`content_runtime.rs` and
> `hylla-cli/src/cmd/common.rs:277`).
>
> **E4 · ARITHMETIC AND UNDERIVABLE FIGURES.** `:353` — "deletes 98 lines and adds ~4 … that is
> **106**"; 98 + 4 = **102** (the >100 conclusion survives, the number does not). `:188-191` derives
> ~80 LOC then states a "re-derived floor **~76**" that is both underivable by any command and
> LOWER than the figure it claims to floor. `:82` puts `spawn_repeating_fixture_server` at
> `guard.rs:324`; it is **`:292`**.
>
> **E5 · ANCHOR DRIFT** (re-derive all): `IngestSummary` is `dto.rs:295` not `:267-281`, and
> `ingest_summary` is `api.rs:413` not `:402` · `openai_compat.rs` `pub fn new` = `:47`,
> `with_api_key` = `:64`, not `:41,57`.
>
> **E6 · SELF-CONTRADICTION AND AN UNBUDGETED COST.** `:390` says "TWO inverted edges in one artifact
> is a pattern" while `:377`, thirteen lines up, says "this is the THIRD inverted edge in this one
> artifact". (It is now the FOURTH — see `docs/HANDOFF.md`'s F-ORDER-2 bullet.) Separately, F4-b's
> "3 call sites in 2 other files" (`:367`) is true as scoped but the arity flip forces **19 further
> edits inside `api.rs`'s own `#[cfg(test)]`**, never stated — DL-143 is not breached (test LOC is
> excluded) but this is exactly the no-test-budget omission SF1 exists to prevent.
>
> **VERIFIED AND HOLDING, do not re-check:** `SF1a` shipped and `rg 'fn spawn_fixture_server'
> crates/` returns exactly ONE (`fixture_server.rs:28`) · `hylla-test-support`'s 10 deps contain no
> `hylla-llm`/`hylla-ingest`, so there is NO dependency cycle · the `NonZeroU32` row-verification
> contract and `traits.rs:2344` · Z oracles 2/3/4 · the corrected F-ORDER edges at `:144-146` and
> `:373-378` · `content_embedding: None` is exactly one site (`pipeline.rs:496`).

Content embeddings on EVERY production ingest surface, under DL-161/162/163.
Plan-close artifact (CASCADE_METHODOLOGY §12). Line numbers are hints — RE-DERIVE.

## Governing rules
- **DL-161** — EMBEDDINGS REQUIRED is a GRAPH-VALIDITY invariant, not a provider policy. Users declare
  provider/model/dimension/guards/fallback; **Hylla chooses NONE**. A missing declaration is invalid
  input and every surface REJECTS before publication. Eligible content exits with an embedding or a
  persisted REPORTED rejection. **Contentless and zero-eligible ingests legitimately yield ZERO rows.**
- **DL-162** — `HyllaServer` carries a RESOLVED runtime (fail-loud at `build_server`) · timeouts
  REQUIRED + DECLARED, **no compiled-in default** · authless concept path stays with E8.
- **DL-163** — Tauri reaches the resolver via a `hylla-fe-api` RE-EXPORT, never a new `app/src-tauri`
  dep · J precedes A · A splits · F2/F3 delete their `EMBED_CONTENT_ALGO` copies · `code_only.rs` owned
  by B · `Z.blocked_by` includes J and B · every child carries falsifiable acceptance.

## ORCH RULING — EMB2-J fork (2026-08-08): option (a)
Requiring timeouts on ALL `OpenAiCompat` constructors would break
`crates/hylla-mcp/src/tools/concepts.rs:766-767`, which is authless, has no provider table to declare
from, and is **E8-owned** (DL-162). Forcing it would either widen E8 into this drop or require a
compiled-in default there — both forbidden.
**RULED: add NEW bounded constructors that REQUIRE declared `timeout_ms`/`connect_timeout_ms`. The
existing `new`/`with_api_key` remain, marked in rustdoc `E8-OWNED, UNBOUNDED — do not use on any new
path`.**

**AMENDED after Sol plan-QA — the control must be TYPE-LEVEL, not a grep.** The original mitigation
was an `EMB2-Z` allowlist grep. Sol refuted it and it does not hold: the grep is ONE-TIME and evadable
through aliases, helper functions, crates added later or excluded from the scan, or simply a DIFFERENT
unbounded `Embedder` — and `ContentEmbeddingRuntime::new` (`embedding.rs:544`) accepts ANY
`Arc<dyn Embedder>`, so nothing structurally stops an unbounded client entering the runtime.
**REQUIRED, and BUILD-SCOPED (Sol round 2): an OPAQUE `hylla_llm::BoundedEmbedder` NEWTYPE that WRAPS
the exact embedder, has PRIVATE internals, and is produced ONLY by the timeout-requiring constructors.
`ContentEmbeddingRuntime::new` must REQUIRE that newtype.** A bare marker TOKEN is insufficient — it
could authorize a substituted unbounded `Arc<dyn Embedder>` alongside it; the bound must travel WITH
the embedder it bounds. `embedding.rs:544` is today
`pub fn new(embedder: Arc<dyn Embedder>, …)`, so **structural exclusion REQUIRES changing that
signature ⇒ EMB2-J necessarily edits `crates/hylla-ingest/src/embedding.rs` and its file count rises to
≥3.** **EMB2-A-const ALSO edits `embedding.rs` (the `derive(Clone)`), so `A-const blocked_by J`** — see
the node table. The Z grep is retained as defence-in-depth ONLY, never as the primary control.

**TYPED TIMEOUT DISCRIMINATOR (Sol round 2, load-bearing for EMB2-P).** `openai_compat.rs:141` maps
EVERY send failure to `LlmError::Transport(e.to_string())` (`traits.rs:25`), so **a timeout and an
`ECONNREFUSED` are the SAME Rust variant** and no probe can discriminate by error class. EMB2-J must
either add a typed timeout/connect-timeout variant to `LlmError` — in which case
`crates/hylla-llm/src/traits.rs` joins J's scope — or define another machine-checkable class oracle.
Without one, EMB2-P's "assert the error class" acceptance is unexecutable.

## PROD-LOC CONVENTION
**CHURN = added + deleted production lines** (`crates/**`, `app/src-tauri/**`), rustdoc INCLUDED
(mandatory §8); `#[cfg(test)]` and `tests/` EXCLUDED and stated separately. Net understates by ~2×
where a child deletes (EMB2-C deletes ~95 lines).

## PRE-DECLARED SHARED ABSTRACTIONS (§2.2.1 — one owner each; no lane may re-invent)
| id | symbol | sole owner |
|---|---|---|
| S1 | `ProviderConfig.timeout_ms` / `.connect_timeout_ms` (+ carrier type) | EMB2-J |
| S2 | bounded `OpenAiCompat` constructor(s) | EMB2-J |
| S3 | `hylla_ingest::ContentRuntimeError` (thiserror) | EMB2-A-err-core (shell) → EMB2-A-err-payload |
| S4 | `hylla_ingest::resolve_content_embedding_runtime(&Cascade, &Resolved<NonZeroU32>)` | EMB2-A-fn |
| S5 | `pub const hylla_ingest::EMBED_CONTENT_ALGO` (the ONE definition) | EMB2-A-const |
| S6 | `hylla_fe_api` re-export of S3/S4/S5 + `ContentEmbeddingRuntime` | EMB2-F1 |
| S7 | vector-less receipt on `IngestSummary` | EMB2-F4 |
| **SF1** | **embeddings loopback fixture server (openai-compat wire)** | **`hylla-test-support` (DL-190)** |

New module for S3/S4/S5: `crates/hylla-ingest/src/content_runtime.rs` — NOT `embedding.rs` (2400+
lines; B edits its neighbours).

**⚠ SF1 WAS ADDED 2026-08-09 AFTER ITS OMISSION REFUTED ALL THREE SUB-PLANS (DL-191). READ THIS
BEFORE PLANNING ANY LANE.** *(It was first minted as `S8`, which COLLIDED with `docs/cascades/d2-5.md`'s
`S8`/`S8a-d` engine-composition unit. Renamed to `SF1`; `S8` in THIS file always meant the substrate
and now appears nowhere.)* This table listed S1-S7 and **never listed a test substrate**, so three planners
each invented a different private answer — C planned an unbudgeted loopback server, F4 invented a
`StubEmbedder` plus two dependency changes, F2/F3 pushed 22 constructor migrations onto `F4-b` with no
test budget. **§2.2.1 failed by OMISSION, not by violation: nothing in the process catches a shared
abstraction that was never declared.**
**SF1 = MOVE `spawn_fixture_server` into `hylla-test-support`. MOVE, never copy. ✅ SHIPPED as
droplet `SF1a` at `3035eb02`** — `rg 'fn spawn_fixture_server' crates/` now returns exactly ONE hit,
`crates/hylla-test-support/src/fixture_server.rs:28`; gate re-run by the orchestrator, 53 passed.
**The ruling named ONE definition; there were THREE** (`openai_compat.rs:291`, `guard.rs:286`, and
the sibling `guard.rs:324 spawn_repeating_fixture_server`) — `spawn_fixture_server` was ALREADY
forked in-crate and diverged on the non-2xx reason phrase. Both copies are now deleted and 10 call
sites rewired. **`SF1b` IS OWED:** `spawn_repeating_fixture_server` survives and still emits
`HTTP/1.1 400 OK` for a non-2xx status, directly contradicting the shared server's `500 ERROR` in the
same test module. Split because moving both measured ~104 prod lines, past DL-143's HARD 100. The dep already
exists for exactly this: `crates/hylla-cli/Cargo.toml:44-47` carries a committed **EMB2-C** comment
naming the server, and `hylla-test-support = { path = "../hylla-test-support" }` on the next line. **A
dependency was added for a server that was never written.** `hylla-test-support/Cargo.toml:11-21` deps
`hylla-model`, `hylla-storage`, `tokio`, `futures`, `serde`, `serde_json`, `smol_str`, `anyhow`,
`tempfile`, `pretty_assertions` — **no `hylla-llm`, no `hylla-ingest`, so no cycle** (an orchestrator
claimed otherwise and was refuted; see DL-190).

**⚠ ROW-VERIFICATION ORACLE — GLOBAL, SUPERSEDES the bare `count(node_id)` wording everywhere below
(DL-192, resolved by executed probe).** Use the PUBLIC port, which already works cross-crate and is
already used at `crates/hylla-ingest/tests/embedding_pipeline.rs:182-197`:
`Storage::vector()` → `top_k(&vec![0.0; dim().get()], NonZeroU32::MAX, Some(&scope))` → `hits.len()`.
**⚠ `NonZeroU32::MAX`, NOT `u32::MAX` — an earlier version of this line said `u32::MAX` and DOES NOT
COMPILE.** `hylla-storage/src/traits.rs:2344` declares `k: NonZeroU32`. Four lanes were told to copy
this oracle verbatim; re-derive the parameter type rather than trusting any quoted form.
It is an EXACT count because `vector.rs:818-830` sets `fetch_k = total` and early-returns on zero, so
the candidate pool is the whole table and only `LIMIT ?k` truncates. All four surfaces already dep
`hylla-storage-libsql`; **no manifest change.**
- **MANDATORY: `k` must exceed the expected row count.** Measured: **`k=1` returns 1 on a 2-row
  table** — a too-small `k` is a SILENT CAP. Use `NonZeroU32::MAX`.
- **SEMANTICS: `top_k` is HEAD-only** (`hylla-storage/src/traits.rs:2338-2340`) — it counts OPEN
  windows. For "eligible content has a LIVE embedding" that is the CORRECT oracle, not a compromise.
  Only a surface needing CLOSED windows falls back to a file-backed `SELECT COUNT(node_id)`.
- **`count(*)`/`count(rowid)` STAY FORBIDDEN, and the reason is sharper than the docs said:** the
  external-`sqlite3` misplan is **ANALYZE-STATE-DEPENDENT** — same corpus, `count(*)=0` before
  `ANALYZE`, `=2` after, with IDENTICAL `EXPLAIN QUERY PLAN` text. Do not relax the ban on the
  strength of "pinned libsql plans it correctly today."

## WORKTREE LANES (§2.1)
**A worktree does NOT create ordering — `blocked_by` is the only ordering primitive. Nodes sharing a
worktree execute SERIALLY in `blocked_by` order; two nodes that are genuinely parallel need SEPARATE
worktrees.** (An earlier draft claimed F2 ∥ F3 inside one worktree, and drew LANE-1 as
`J → A-err-core` when `A-err-core` has ZERO predecessors — both contradicted the edge set. Lane arrows
below now mirror actual edges.)

- **LANE-1 `emb2-core`** — `hylla-config`, `hylla-llm`, `hylla-ingest`. Two independent roots:
  `J` and `A-err-core` (neither blocks the other). Chain: `A-err-core → A-err-payload → A-const`, and
  `{J, A-err-payload, A-const} → A-fn → B`. Run `J` and the `A-err-*` chain in SEPARATE worktrees if
  they are to overlap; otherwise serialize them in one.
- **LANE-2 `emb2-cli-mcp`** — `hylla-cli`, `hylla-mcp`. ONE lane, serial: `serve.rs:132,136,142,150,157`
  call `common::*` helpers EMB2-C rewrites, and `D blocked_by C`.
- **LANE-3 `emb2-fe`** — `hylla-fe-api`, `app/src-tauri`. Disjoint from 1/2, SERIAL through F4
  (`LiveFeApi` signature). **F2 and F3 are file-disjoint from each other, so they may overlap ONLY in
  separate worktrees; in a single LANE-3 worktree they run serially.**

Each worktree gets its own branch and its own `CARGO_TARGET_DIR`.

## NODES
| id | struct | kind | blocked_by | sym | prod churn / test LOC | files | RISKY |
|---|---|---|---|---|---|---|---|
| EMB2-J | drop | plan | — | ≥3 | over budget | **≥3** (providers.rs, openai_compat.rs, embedding.rs, +traits.rs if typed variant) | YES |
| EMB2-A-err-core | droplet | build | — | 1 | ~40 / ~12 | 2 | no |
| EMB2-A-err-payload | droplet | build | A-err-core | **1** | ~40 / ~13 | 1 | no |
| EMB2-A-const | droplet | build | A-err-payload, **J4** (both edit `embedding.rs`) | 2 | ~8 / ~10 | 2 | no |
| ~~EMB2-A-fn~~ | ~~drop~~ | **SUPERSEDED — SHIPPED as A-fn-a + A-fn-b** | — | — | measured 91 + 103 churn, NOT the ~100 estimated for one unit | — | — |
| ~~EMB2-B~~ | ~~drop~~ | **SUPERSEDED by DL-239 — replanned as `docs/cascades/10-2026-08-26-mcp-vector/`. DL-162's four forks carry across VERBATIM and are NOT re-asked.** | — | — | — | — | — |
| EMB2-C | drop | plan | A-fn ~~B~~ | ≥4 | over budget (~150) | 2 | YES |
| ~~EMB2-D~~ | ~~drop~~ | **SUPERSEDED by DL-239 — replanned as `docs/cascades/10-2026-08-26-mcp-vector/`. DL-162's four forks carry across VERBATIM and are NOT re-asked.** | — | — | — | — | — |
| EMB2-F1 | droplet | build | A-err-payload, A-const, A-fn | 1 | ~18 / ~20 | 1 | no |
| EMB2-F4 | drop | plan | F1 ~~B~~ | **≥5** (`IngestSummary`, `ingest_summary`, `LiveFeApi`, `LiveFeApi::new`, `LiveFeApi::ingest_start`) | over budget | 2 | YES |
| EMB2-F2 | drop | **plan** | **SPLIT:** `F2-r blocked_by F1` · `F2-w blocked_by F2-r` **(CORRECTED — see F-ORDER-2)** | **3 — HARD over** | re-derive: ~47-55 prod | 1 | no |
| EMB2-F3 | droplet | build | **`F3-r blocked_by F1`. `F3-w` DELETED as vacuous — but see the caveat in F-ORDER-2 before relying on it.** | 2 | re-derive: ~47-60 prod | 1 | no |
| **↳ F4-b** | — | — | **`blocked_by F1, F2-w, F3-r`** (gained `{F2-w, F3-r}` per DL-191) | — | — | — | — |
| EMB2-P | droplet | probe | **J1, J2b, J3** (NOT J wholesale — P needs declared values, a bounded client, and the class oracle; it does NOT need J4/J5) | 0 | 0 / ~60 | 0 | — |
| EMB2-H | segment | qa-proof | C, D, F2, F3, F4, B, J | 0 | 0 | 0 | — |
| EMB2-Z | confluence | audit | J, A-err-core, A-err-payload, A-const, A-fn, B, C, D, F1, F2, F3, F4, P, H | 0 | 0 | 0 | — |

**⚠ ARROW DIRECTION IS NOT CONSISTENT IN THIS FILE — read each occurrence carefully (Sol, 2026-08-09).**
In **F-ORDER** below, `C→A-fn` means **dependent → prerequisite** (matching `blocked_by`). In
**F-ORDER-2**, `F1 → {F2-r,F3-r} → F4-b` means **prerequisite → dependent** (execution order). The
`blocked_by` COLUMN of the table is always authoritative; the prose arrows are not.

**The blocker graph is acyclic among the nodes DEFINED HERE, but it is NOT CLOSED:** `A-const
blocked_by J4` and `P blocked_by J1, J2b, J3` reference J-subnodes that have **no node-table
definition** in this file (they live in the J sub-planner's output). Same for EMB2-C's `C1a…C7` and
F4's `a1/a2/P`. **Write a sub-plan into this file before dispatching it, or its edges are
unresolvable to a reader.** **J has zero predecessors and precedes A-fn ⇒ no surface is ever wired to an
unbounded client.**

## ACCEPTANCE (falsifiable; the full text QA must verify)

**EMB2-J** — **DECIDABLE call-site guard (an earlier `rg 'Client::new\(\)'` clause was NOT falsifiable:
it returns TWO hits permanently, `openai_compat.rs:41,57`, because the ORCH ruling KEEPS both
constructors, and "reachable from the shared resolver" is a human judgement no grep performs):**
```
rg -n 'OpenAiCompat::(new|with_api_key)\(' crates/hylla-ingest/src crates/hylla-cli/src \
   crates/hylla-fe-api/src crates/hylla-mcp/src app/src-tauri/src
```
MUST yield **exactly** `crates/hylla-mcp/src/tools/concepts.rs:766` and `:767` (the E8 carve-out) and
nothing else. A cascade declaring `[providers.p]` WITHOUT `timeout_ms` is a typed `ConfigError` naming
the missing key, NOT a fallback.
**DO NOT COPY the reference implementation's CONSTANTS:** `retraction/mod.rs:30,34` are
`Duration::from_secs(30)`/`(10)` — compiled-in defaults. It is the correct client SHAPE and the WRONG
declaration policy; J's own guard grep must keep excluding it.
**§1 no-default guard — the grep is NOT decisive and is retained only as a smoke check.**
`rg -n "from_secs|from_millis|Duration::"` cannot distinguish a numeric DEFAULT from a legitimate
CONVERSION of a declared `ProviderConfig` field, and scanning two files misses a default introduced in
`content_runtime.rs`. **REQUIRED: an AST/static guard over ALL changed production code that rejects
numeric timeout initialization or defaulting while permitting conversion from `ProviderConfig`
fields.** J's sub-planner owns its shape. Per the ORCH
ruling above, the unbounded `new`/`with_api_key` survive with an `E8-OWNED, UNBOUNDED` rustdoc.
`cargo nextest run -p hylla-config -p hylla-llm` green.

**EMB2-A-err SPLIT (plan-QA F1).** The ~55 prod figure was arithmetically unsupported by DL-163's OWN
calibration: `EmbeddingRuntimeError` (`embedding.rs:516-535`) = 20 LOC / 3 variants = **6.67
LOC/variant**, and 12 variants are required ⇒ **~80 before** the new module's `//!` header and `use`
block. Re-derived floor **~76**, realistic ~85-100 — over the 60-line justification line with no
headroom under the 100 HARD line. Split into two droplets, each comfortably in budget:

**EMB2-A-err-core** — module skeleton + `ContentRuntimeError` enum shell with the SIX simple (payloadless
or single-field) variants. `rg -n "anyhow" crates/hylla-ingest/src/content_runtime.rs` = ZERO.
**`cargo check --locked -q -p hylla-ingest` succeeds with the enum having NO constructor yet** — the
direct falsifier of the earlier "splitting fn from error yields a non-compiling intermediate" claim
(a `pub enum` re-exported from `lib.rs` triggers no `dead_code`). One `Display` assertion.

**EMB2-A-err-payload** (`sym=1` — it CHANGES the existing top-level `ContentRuntimeError` enum; an
earlier draft recorded `0 (variants)`, which understates it) — the SIX payload-carrying variants,
`blocked_by A-err-core`, same file.
`DimensionMismatch` alone carries four values and TWO provenances (per `common.rs:289-296`); the set
must cover every fallible branch presently at
`common.rs:285,288,289-296,305,311,315,316,318,320,323,330,332`. Acceptance: one `Display` assertion
per payload variant proving the variable NAME (never a secret VALUE) is what surfaces, and
`format!("{err:?}")` on the key-resolution variant does NOT contain the key value.
**`cargo check --locked -q -p hylla-ingest` succeeds with the enum having NO constructor yet** — this
is the direct falsifier of the earlier "splitting fn from error yields a non-compiling intermediate"
claim. **(The stale "Two `Display` assertions" clause that previously sat here is DELETED — it
contradicted A-err-payload's one-assertion-per-payload-variant requirement above. The authoritative
acceptance is: A-err-core = ONE `Display` assertion; A-err-payload = ONE per payload variant PLUS the
secret-safe `{err:?}` assertion. Re-estimate A-err-payload test LOC upward from ~13 accordingly.)**

**EMB2-A-const** — `pub const EMBED_CONTENT_ALGO: &str = "embed_content";` exported from
`hylla_ingest`. `ContentEmbeddingRuntime` gains `#[derive(Clone)]`; `cargo check -p hylla-ingest` green
(proof all six fields are Clone). Test: `clone().model()` byte-equal.

**EMB2-A-fn** — signature returns `Result<ContentEmbeddingRuntime, ContentRuntimeError>`, **NOT
`Option`** (DL-161: missing declaration is a REJECT, not a `None`). Taking `&Cascade` rather than a
config path is what **kills the width mismatch by construction** — two independently-built cascades can
no longer disagree because only one is passed. **Correct citation:** the two independent cascade builds
are `common.rs:244` and `common.rs:284`; `serve.rs:132,136,142,150,157` each pass `config_path` and
build their own, while `serve.rs:158` is `HyllaServer::with_gdd_wal(...)` — a constructor call, not a
cascade build (an earlier draft cited `:158` as the second site; that was wrong). Tests (real cascade, no
network): declared+agreeing → `Ok`; `embedding_dim` disagreeing with the passed width → typed
`DimensionMismatch` naming BOTH provenances; absent `tokenizer`/`max_input_tokens`/`fallback_policy` →
three distinct variants; `auth_mode="api_key"` with the named var unset → error naming the VARIABLE
only, and `format!("{err:?}")` does NOT contain the key value.

> **SUPERSEDED by DL-239 — replanned as `docs/cascades/10-2026-08-26-mcp-vector/`. DL-162's four forks carry across VERBATIM and are NOT re-asked.**

**EMB2-B** — **CORRECTED PRE-STATE:** `rg -n 'content_embedding: None' crates app/src-tauri` returns
**exactly ONE production hit today — `pipeline.rs:496`.** `code_only.rs:79`'s `None` is the **DOC
LOADER** (`from_shared(storage, doc_loader, blobs)`, `pipeline.rs:490`), NOT the embedding runtime; an
acceptance grep written against the false two-site pre-state would already read as satisfied for
`code_only.rs` and could never catch a builder that fixed `pipeline.rs:496` alone. After B that grep
returns ZERO in production. **The `code_only_pipeline` surface is covered by the COMPILE/TYPED-ERROR
clause below, not by the grep.** `code_only_pipeline` can no longer produce
a vector-less pipeline from a caller supplying no runtime. **Falsifier must be ONE deterministic
oracle, not a choice:** either a NAMED `trybuild` compile-fail fixture, or a concrete `Result::Err`
test — the sub-planner picks one and states which. "Fails to compile OR returns a typed error" is two
different oracles and is not executable as written. An ingest over a fixture with ≥1 eligible content node and no runtime → typed
error AND storage shows ZERO new nodes (no partial publication). **DL-161 exemption locked by test:** a
contentless fixture SUCCEEDS with zero `node_embeddings` rows and that is a PASS.

**EMB2-C** — DELETION PROOF: `rg -n 'EMBED_CONTENT_ALGO: &str' crates/hylla-cli` → ZERO; remaining hits
are only the `hylla_ingest::EMBED_CONTENT_ALGO` import. `rg -n 'fn resolve_content_embedding_runtime'
crates/hylla-cli` → ZERO (moved, not copied). `common.rs:223-228`'s `tracing::info!` becomes a typed
error. `hylla ingest` on eligible content with NO `[models.embed_content]` → **exit non-zero**, stderr
names the missing key, corpus `count(node_id)` unchanged. WITH the declaration → exit 0 and
`count(node_id) > 0`.

> **SUPERSEDED by DL-239 — replanned as `docs/cascades/10-2026-08-26-mcp-vector/`. DL-162's four forks carry across VERBATIM and are NOT re-asked.**

**EMB2-D** — `HyllaServer` (`crates/hylla-mcp/src/lib.rs:288`) gains a field
`content_embedding: ContentEmbeddingRuntime` (**NOT `Option`**), resolved at `build_server` per DL-162.
**POSITIVE assertion required:** `rg -n 'content_embedding: ContentEmbeddingRuntime'
crates/hylla-mcp/src/lib.rs` → exactly ONE hit. (A negative `rg 'content_embedding: Option'` clause is
VACUOUS — `HyllaServer` has fields `scope/storage/gdd/trust/audit/settings` and no `content_embedding`
at all pre-drop, so that grep is already zero and cannot distinguish "D landed" from "D did nothing".)
`build_server` with no declaration returns `Err` **before `serve_stdio` is reached** —
falsifier: no byte is served. The `hylla_ingest` tool output carries the receipt derived from
`IngestReport.embedding.embedded()` — no new report type.

**EMB2-F1** — `hylla_fe_api` re-exports `EMBED_CONTENT_ALGO`, `resolve_content_embedding_runtime`,
`ContentEmbeddingRuntime`, `ContentRuntimeError`. **DL-163 falsifier: `rg -n "hylla-ingest"
app/src-tauri/Cargo.toml` MUST remain ZERO after the whole drop.**

**EMB2-F4** — `LiveFeApi::new` takes the runtime; `api.rs:402` attaches it; `IngestSummary`
(`dto.rs:267-281`) gains the receipt sourced from `embedded()`. Eligible content → populated receipt
AND `count(node_id) > 0`; contentless fixture → zero-receipt and PASSES.

**EMB2-F2** — DELETION PROOF: `rg -n 'EMBED_CONTENT_ALGO: &str'
crates/hylla-fe-api/src/bin/devserver.rs` → ZERO. `devserver.rs:130-136`'s tracing-and-continue is
gone: startup with no declaration **exits non-zero before binding the port** (falsifier: `curl` →
connection refused). With it: `POST /ingest` on eligible content → 200 with a populated receipt.

**EMB2-F3** — DELETION PROOF: `rg -n 'EMBED_CONTENT_ALGO: &str' app/src-tauri/src/hylla.rs` → ZERO.
`hylla.rs:264-271` becomes fail-loud: state construction with no declaration returns `Err` and no
`LiveFeApi` is built. **GATE: `cd app/src-tauri && cargo nextest run --locked`** — `app/` is
workspace-excluded (§10), so `cargo nextest run -p …` from the root does NOT build it and is NOT
acceptable evidence.

**EMB2-P** (executed probe, artifact retained) — stand a listener that accepts TCP and never responds;
call the bounded embedder; assert it returns a timeout error within the DECLARED `timeout_ms` (+
tolerance) rather than hanging. Second leg: **`10.255.255.1:9` is NOT acceptable — it is RFC1918 and
VPNs, corporate networks, and containers may route it, reject it immediately, or return `ENETUNREACH`,
none of which proves `connect_timeout_ms` fired.** Use a CONTROLLED SYN-blackhole: a network namespace
with an explicit DROP rule, or an equivalent controlled fixture. Assert BOTH the elapsed time (≈ the
declared `connect_timeout_ms`) AND the error CLASS — a fast `ECONNREFUSED` must FAIL the probe, since
it would pass a naive "returned an error" check while proving nothing.

**EMB2-H** (qa-proof) — **Row verification uses `count(node_id)` or explicit row enumeration;
`count(*)` and `count(rowid)` on `node_embeddings` are FORBIDDEN.** Precise mechanism, not overstated:
the `libsql_vector_idx` EXPRESSION index has an empty b-tree by design, and **stock external `sqlite3`
misplans `count(*)`/`count(rowid)` over it and returns 0 on a fully populated table**. Pinned libsql
0.9.30 currently plans it correctly, and `count(rowid)` can become correct once statistics exist — so
this is an **external-sqlite/query-plan hazard**, not a universal "these always return 0". The
`count(node_id)` rule is safe under every observed plan state and is what the acceptance requires.
Four surfaces on a shared fixture, each with ONE declared `[models.embed_content]`:
1. CLI — `hylla ingest`, then `count(node_id) > 0`.
2. **MCP over stdio** — spawn `hylla serve`, drive `hylla_ingest` through the stdio JSON-RPC
   transport. **Driving the CLI instead does not test this surface and is a FAIL.**
3. devserver — `POST /ingest`, then `count(node_id) > 0`.
4. Tauri — **a NAMED test performing all three legs (eligible / contentless / declaration-removed) and
   asserting the receipt plus `count(node_id)`. A whole-suite `cd app/src-tauri && cargo nextest run
   --locked` green is VACUOUS as evidence** — the existing Tauri ingest test (`hylla.rs:652,666`)
   invokes `ingest_start_impl` but asserts only graph-head growth, so it would pass with embeddings
   entirely absent. The suite run is the GATE; the named test is the EVIDENCE.
**DL-161 EXEMPTION, explicit:** for each surface, a second run over a contentless / zero-eligible
fixture MUST produce ZERO rows and **that is a PASS**. Only eligible content published with no
embedding and no persisted reported rejection is a failure.
Negative leg, all four: remove the declaration → every surface REJECTS before publication.

**EMB2-Z** (confluence audit, read-only) —
`rg -n 'EMBED_CONTENT_ALGO: &str' crates app/src-tauri` → **exactly ONE hit**, in
`crates/hylla-ingest/src/content_runtime.rs`. **Pre-drop baseline: THREE. The required transition is
3→1, never 3→2+1** (that near-miss is why §2.2.1 exists).
`rg -n 'OpenAiCompat::(new|with_api_key)\(' crates/hylla-ingest/src crates/hylla-cli/src
crates/hylla-fe-api/src crates/hylla-mcp/src app/src-tauri/src` → **exactly** `concepts.rs:766,767`
(the E8 carve-out) and nothing else. **Do NOT use `rg 'Client::new\(\)'` — it returns two permanent
hits by design and decides nothing.**
`rg -n 'content_embedding: None' crates app/src-tauri` → zero in production (**pre-drop baseline is
ONE, `pipeline.rs:496` — not two**).
`rg -n "hylla-ingest" app/src-tauri/Cargo.toml` → zero (DL-163 held).
No compiled-in provider/model/dimension/timeout literal added anywhere by this drop.
EMB2-P and EMB2-H artifacts exist and are non-empty.

## ORCH RULINGS — EMB2-B sub-plan (2026-08-09)

**F-ORDER — ACCEPTED. The parent edge set above was INFEASIBLE and is corrected in the table.**
Making the pipeline runtime-mandatory breaks every caller that does not attach one, and
`hylla-mcp/src/tools/ingest.rs:457` + `hylla-fe-api/src/api.rs:402` have NO runtime to attach until D
and F4 land. Both are workspace members, so B cannot leave the tree red. Conversely **C, D and F4 need
NOTHING from B** — only `A-fn` (resolver) / `F1` (re-export) and the already-shipped
`with_content_embedding`. So the dependency ran BACKWARDS: `C→A-fn`, `D→A-fn,C`, `F4→F1`, and B's
CLOSING droplets `{B-2, B-3}` are blocked_by `{C, D, F4}`. Graph stays acyclic; `H`/`Z` unchanged.
**This was an inherited plan defect nobody had tested against the real caller set** — the sub-planner
found it by enumerating callers instead of trusting the table.

**EMB2-C FORK-1 — DEV-RULED 2026-08-09: UNIVERSAL REJECT ACROSS `hylla-cli`.**
The typed rejection lands in `resolve_embed_content_dim` (`common.rs:227`), which is **NOT
ingest-local** — it feeds `resolve_dirs_and_embedding_dim` → `open_storage`, reached by
`serve.rs:132`, `skill.rs:196`, AND `retraction.rs:298`. **So FOUR CLI commands reject a missing
`[models.embed_content]`, not one.** It is the literal reading of DL-161's acceptance, and it kills
the width mismatch BY CONSTRUCTION (one borrowed cascade cannot disagree with itself). It also
pre-satisfies half of EMB2-D for free: `build_server` Errs before `serve_stdio` is reached, via
`open_storage`.
**STATED COST, do not let this be discovered by a user:** anyone holding an existing VECTOR-LESS
corpus can no longer run `hylla skill`, `hylla serve`, or retraction until they declare an embedding
model. That is a real breaking change for a mid-migration user, accepted deliberately. Rejected:
ingest-only (leaves the two-cascade width mismatch alive on read paths and keeps "vector-less corpus"
a reachable state the codebase must keep handling) and universal-with-escape-hatch (a flag that
disables an invariant becomes the default in the wild).

**EMB2-C FORK-2 — ORCH-RULED: measure PURE-DELETION droplets on ADDED lines; report BOTH.**
`C6b` deletes 98 lines and adds ~4. Under added+deleted churn that is 106 — over the 100 HARD line —
while the added-only reading is 4. **DL-143 exists to keep a droplet REVIEWABLE, and deleting a
symbol whose absence is proven by a grep oracle is not the risk it guards against.** A rule that makes
deletion harder than addition would push the codebase toward accretion, which is the opposite of the
intent. Builders state BOTH numbers so the convention stays auditable.
**Scope of this ruling: PURE deletion only** — a droplet that deletes AND rewrites is measured on
added+deleted as usual.

**DEP APPLIED BY ORCH (builders never add deps, §2):** `hylla-cli` `[dev-dependencies]` +=
`hylla-test-support = { path = "../hylla-test-support" }`. **Zero new EXTERNAL crates.**

**F-ORDER-2 — ACCEPTED. A SECOND inverted edge, same class as F-ORDER, found by the F4 sub-planner.**
The table had `F2, F3 blocked_by F4`. **Circular.** `LiveFeApi::new` has 3 call sites in 2 OTHER files
(`devserver.rs:470`; `app/src-tauri/src/hylla.rs:292` prod and `:351` test helper), and **NEITHER
resolves a `ContentEmbeddingRuntime` today** — both only probe the corpus width and log-and-continue
(`devserver.rs:130-136`, `hylla.rs:264-271`). So an arity flip on `new` has no runtime to pass until
F2/F3 land, while F2/F3 wait on F4.
**RULED: split F2 and F3 into `-r` (resolve) and `-w` (wire) legs.**

**❌ THE EDGE LINE BELOW WAS ITSELF REFUTED (DL-191, both lenses). DO NOT USE IT.**
~~`F1 → {F2-r, F3-r} → F4-b → {F2-w, F3-w}`~~ — **unsatisfiable.** `open_corpus_storage` returns only
storage, so `F4-b`'s arity flip **cannot compile** until `F2-w` has plumbed the runtime into `main`.
Taking this direction while the table stands creates a real `F2-w ↔ F4-b` cycle.
**✅ AUTHORITATIVE: `F2-r → F2-w → F4-b` and `F3-r → F4-b`**, and `F4-b.blocked_by` GAINS
`{F2-w, F3-r}`. **This is the THIRD inverted edge in this one artifact** — F-ORDER, F-ORDER-2, and
F-ORDER-2's own replacement. All three were written by reasoning about conceptual dependency; all
three were caught by enumerating call sites.

**⚠ AND THE JUSTIFICATION BELOW IS FACTUALLY FALSE (DL-191).** The `-r` legs CANNOT source the width
from `ContentEmbeddingRuntime::dimension()` instead of the probe:
`content_runtime.rs:239-242` takes `corpus_dim: &Resolved<NonZeroU32>` as an **INPUT**, checked at
`:251-258`. **The width is an input, not an output — sourcing it from the runtime is circular.** The
probe is not removed; it becomes REQUIRED (`None` → typed reject). **The split survives; its stated
reason does not.**
**⚠ `F3-w`'s deletion is NOT SAFE until `F4-b`'s file list is written into this table and shown to
own `app/src-tauri/src/hylla.rs:292` and `:351`** — otherwise deleting it orphans that work and
strands EMB2-H leg 4, which needs a Tauri named test asserting the receipt.
**TWO inverted edges in one artifact is a pattern, not bad luck:** both were written by reasoning about
what a unit *conceptually depends on* rather than enumerating who actually calls what. Both were found
only because a sub-planner enumerated call sites.

**F-ORDER-2b — DL-143 EXCEPTION GRANTED for `EMB2-F4-b`: 3 production symbols.**
`LiveFeApi` field + `LiveFeApi::new` signature + `ingest_start` body are ONE atom — any 2-of-3 split
leaves the tree red or the field `dead_code`, and `-D warnings` makes `dead_code` a hard failure.
Indivisible **by construction**, not by convenience. All other caps met (~21 prod churn, 3 files).
Written justification recorded here so plan-QA attacks the reasoning rather than the omission.

**F-ORACLE — ACCEPTED, third option approved: a COMPILE-TIME SIGNATURE LOCK.**
```rust
const _: fn(Arc<dyn Storage>, ContentEmbeddingRuntime) -> CodeOnlyIngestPipeline = code_only_pipeline;
```
Neither offered oracle was takeable: **`trybuild` is absent from the entire repo and is a new dev-dep,
which builders may NEVER add** (§2, deps are orchestrator-only), and there is no `Result::Err` to
return once the runtime is a required PARAMETER rather than an option. The signature lock is the same
oracle — the crate compiles **iff** the parameter exists at that exact type — with zero deps and no
brittleness to rustc diagnostic-text drift. **ONE deterministic oracle, as the acceptance demands.**

**FORK — option (i) CONFIRMED:** `code_only_pipeline(storage, runtime)`, required parameter. Most
direct reading of "incapable of producing a vector-less pipeline from a caller supplying no runtime",
and greppable in the signature. The builder-returning alternative (ii) leaves arity unchanged and is
harder to audit.

**Scope carve-out ACCEPTED:** `EmbeddingRunReportState::Vectorless` and its siblings STAY.
`EmbeddingRunReportWire::Vectorless` decodes **already-persisted** checkpoints and reports; deleting it
is a wire-compat break that would drag `report.rs`, the digest, and the F4 DTO into this drop. Only the
pipeline's `(None, None)` arms die. A retained test must prove a persisted `Vectorless` payload still
DECODES — that is the reason those variants live.

## OPEN
- EMB2-J's sub-plan must not widen into E8 (`concepts.rs:766-767`) — ruled option (a) above.
- **F2 decomposition is MANDATORY, not conditional** — it is a proven THREE-symbol hard overage
  (const deletion + `open_corpus_storage` + `main`), independent of churn. Split into
  `delete-const + fail-loud storage` then `resolve + inject in main`, ordered. **The `>60` conditional
  applies to F3 ONLY.**
- Zero new crate deps required. `hylla-fe-api` already deps `hylla-ingest` and `hylla-config`;
  `hylla-ingest` already deps `hylla-config` (orch-applied) and `hylla-llm`.
