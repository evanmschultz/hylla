# Hylla

**A deterministic graph-context provider for coding agents.**

Hylla ingests polyglot code, documents, and configuration into a versioned
knowledge graph, enforces bottom-up hierarchical summaries, mints cross-domain
concept-analogy edges, and serves grounded **skills** and search over MCP.

Hylla does not reason and it does not decide. The agent harness above it does
that. Hylla's job is to supply grounded, bounded, provenance-tracked context —
the current static truth of the graph, its explicit *unknowns*, and the leads
worth investigating next — so a coding agent can trace an issue mechanically
instead of hunting across code, docs, dependency manifests, lockfiles, CI, and
prose by hand. **The agent reasons; Hylla informs.**

> **Status:** a from-scratch **pure-Rust rebuild**, in active development toward `v0.1.0`.
> There is no installable binary yet. The prior Go/Wails implementation proved
> the core mechanisms end-to-end; this
> rewrite rebuilds them on a Rust workspace with a cleaner storage seam, real
> time-travel versioning, and a search-first MCP surface. Licensed under
> Apache-2.0. Expect `0.x` churn.

## Why Hylla

Hard questions about a codebase or a corpus are simple to *ask* and brutal to
*answer*, because the answer is scattered:

- *Does this dependency's CVE actually reach our code?*
- *Do the versions we ship in Docker, CI, and the lockfile agree?*
- *What deep idea connects two papers that never cite each other?*

Hylla builds all of it — source, docs, config, dependency graph — into **one
versioned graph**, so a question that used to require a sprawling manual hunt
becomes a single bounded query.

### The primitive: skills

A **skill** is Hylla's deterministic, token-aware graph pull. You ask about
one thing; you get back a small connected starting set of nodes, the findings
the graph already knows, `suggested_next` leads, and the explicit UNKNOWNS.

A skill **never renders a verdict** and never makes a decision. It reports
what the graph knows and shows the agent where to look next — the agent
dispatches follow-up work (tests, sweeps, deeper reads), then re-runs the
skill and repeats. Because navigation is near-pure-programmatic, a *cheap*
model can mechanically trace an issue from the same simple question that a
*premier* model uses to go far deeper with higher confidence.

### The killer feature: cross-domain concept groups

Hylla builds the structural graph **and** governs how things get hierarchical
summaries, bottom-up: lower-level summaries land first, and every higher-level
summary must be **grounded in all of its containment children**. Hylla enforces
that ordering and completeness even when the summarization is driven by an
external agent over MCP.

Those grounded, layered summaries feed **concept groups** — the mechanism that
connects *disparate* sources which never reference each other. A biology paper
and a knot-theory paper that share a deep topological idea get an
`analogous-to` edge; code, a paper, a dataset, and a config that express the
same concept are linked across domains. Cross-domain edges are **LLM-judged
analogy, not slug string-match**: an embeddings prefilter proposes candidates,
an LLM pairwise judge confirms them, and every edge carries provenance and a
confidence tier. Making that linking real, fast, and trustworthy is the north
star.

Concept identity is deliberate: **one global physical concept node per slug at
corpus scope**, so two artifacts writing the same slug collapse onto a single
node.

## Architecture

Hylla is a **hexagonal Rust workspace** — ports as traits, adapters behind
them, no speculative abstraction.

- **Storage — one trait, one embedded adapter.** A single storage trait is
  implemented by an embedded **libsql** adapter (Graph + Keyword + Vector +
  GraphRAG on libsql, in-process, no external server). libsql
  natively provides keyword and vector indexes, so the search tools are thin
  projections over storage capabilities rather than a bolted-on layer. Writes
  land through a single atomic `apply(ChangeSet)`; reads are cursor-drained by
  default (any truncation is an explicit, reported `limit`).
- **Parsing — tree-sitter via [bage](https://github.com/hylla-io/bage).**
  `bage` is the Rust tree-sitter parsing crate (consumed directly, no FFI, no
  sidecar). It supplies structural nodes across ~20 grammars plus a text
  fallback; config and vulnerability surfaces are text-only.
- **Ingestion — lossless.** The original bytes are content-addressed and kept
  verbatim; documents also keep per-page renders and a derived, cheap
  structured extraction as a navigation aid. Losslessness at ingest is what
  makes every later dial (extraction quality, embedding strategy, model tier)
  meaningful.
- **Versioning — real time-travel.** History rows are written on an atomic
  apply with window-closing, so `as_of_version` reads reflect the graph as it
  was. A persistent slug registry plus rename-alias edges keep node identity —
  and the agent-written summaries and concept edges anchored to it — stable
  across structural drift.
- **Enrichment — agent-driven over MCP.** Summaries and concepts are produced
  by an agent through an MCP tool trio (pull enrichment context → submit
  grounded summary → submit concepts), scoped to containment edges and gated on
  child-completeness. *(Corrected 2026-08-09: an earlier version of this bullet described MCP
  **sampling** as an optional fast path. No sampling code exists —
  `rg 'sampling|create_message|CreateMessageRequest' --type rust` returns nothing repo-wide. Summary
  generation is RULED to run through spawned harness agents (DL-193) — that is the decision, not
  yet the state: the assembly layer `hylla-runtime` still ships empty `admission`/`run` modules with
  zero reverse dependencies, so no generation path is wired today. Corrected 2026-08-09.)*
- **Surfaces.** A **Tauri v2 + React 19 + TypeScript** desktop app — a hard fork of
  **terax v0.8.5**, Apache-2.0 attribution retained — and an **MCP stdio**
  server. *(Corrected 2026-08-09: this previously read "SolidJS … built from scratch". Both halves
  were wrong; SolidJS was dropped 2026-07-12 and the app is a fork, not original work.)*
  The MCP surface is search-first: **keyword** search, path and
  neighborhood traversal, graph stats, and skills. *(Corrected 2026-08-09: this previously
  advertised "keyword + vector search". Embeddings are WRITTEN on the configured CLI ingest path,
  but no MCP tool reads them — `vector_search` has zero production callers, and
  `LibsqlStorage::search()` is FTS5 only. Vector search is the differentiator and it is not yet
  exposed; wiring the read leg is a named, unshipped unit.)*

Dependency pins live in `Cargo.toml` and `Cargo.lock` — this README intentionally
does not hardcode version numbers.

## Designed and in development — settings you will be able to change

These are ratified design decisions, **not shipped behaviour**. Each is listed so it is not lost and so
you know what you will be able to change. Every value below is a declaration you own, set in
`settings.db` through the desktop app or MCP; nothing is compiled in unless it says so.

- **Development happens on a copy (GDD).** When agents edit through Hylla, they work on a copy: a new
  branch of your project's graph paired with a git worktree in a temp directory for code, or a temp
  directory of file copies for non-code work. Your live graph and your checkout are never edited
  directly. Finished work merges back files first — git merges, and a conflict fails loudly exactly as
  git does — and Hylla then updates the graph from the merged files. For non-code work, a merge fails
  loudly if the original changed since the copy was made.
  - *You choose* what shares a copy: the grouping unit is your declaration, not a built-in workflow.
  - *You choose* how long a copy's history is kept: default 30 days, "forever" allowed.
- **Content is split so search works and nothing is lost.** A unit too large to embed is split into new
  nodes that keep the same path id with a `_N` suffix. Every byte of eligible content lands in a node.
  - *You choose* the split size, in characters, globally and per ingest. A size your embedding model
    cannot take fails loudly — it is never silently clamped. **We recommend a smaller size than your
    model's limit**, because very large chunks make vector search worse.
- **What gets embedded.** Code embeds its summary, never its raw text. Documents embed each chunk's
  content and its summary. **A summary is always embedded** — this one is deliberately fixed.
- **Ingest modes.** Full ingest (structure, embeddings and summaries) is the default. A structural-only
  ingest is allowed, and the graph and its metadata say plainly that it has no embeddings or summaries.
- **Every record has a uuid**, and code and content nodes also carry a deterministic path id.

## Honesty

- **Reducing attack surface is a cat-and-mouse game.** Hylla does not claim to
  solve vulnerability detection. Its value is JOINING findings across surfaces in
  the graph — ingesting commodity scanner output (OSV-Scanner, govulncheck,
  zizmor, hadolint, Trivy) as SARIF and correlating it — not re-detecting what
  those tools already find. Coverage is partial and always catching up.
- **Prompt-injection is a tracked, first-class open question**, not a solved
  problem. It does not block shipping the core; mitigation is iterative.
- Other open questions we want help on: re-examination (when to re-summarize as
  code and knowledge change), human-in-the-loop, cross-domain edge quality, and
  cheapest-model-first ingestion tiering.

## Building (in development)

Hylla builds with **Cargo**. No Docker is required — the embedded libsql
store runs in-process, so storage tests use a real store on a temp path; all
paths use real infrastructure — no behavioral mocks.

```sh
cargo build              # compile the workspace
cargo xtask ci           # full deterministic gate (fmt, clippy, test, coverage)
cargo test               # fast-tier unit/integration tests
```

`cargo xtask ci` is the canonical merge gate — always run it rather than raw
`cargo` sub-commands piecemeal. The storage tier runs in-process (no Docker);
only live LLM/embedding provider integration tests are opt-in (and require
provider credentials).

The workspace is organized as focused crates behind the hexagonal seam: a core
ports crate; the embedded libsql storage adapter (`hylla-storage-libsql`); ingest,
enrichment, and concept-analogy crates; the MCP server; the CLI; the Tauri app;
and an `xtask` build-automation crate.

## Reference

- `SPEC.md` — the normative specification.
- `CLAUDE.md` — project constitution: methodology, product design constraints,
  and contributor rules.
- `docs/archive/` — superseded planning and evaluation documents from the Go
  build and the rewrite decision, retained for provenance only. Not current
  state; do not cite.

## Licensing

Hylla is **Apache-2.0**, end to end. Our own packages — [`bage`](https://github.com/hylla-io/bage)
(tree-sitter parsing and region-anchored edits) and [`lagom`](https://github.com/hylla-io/lagom)
(the MCP authority gate) — are Apache-2.0 and developed in the open alongside it.

A few dependencies are **MPL-2.0**, which is file-level copyleft: it obliges publishing changes to
*those libraries' own files* and reaches no code of ours. We do not modify them. With thanks to their
authors: [`nucleo-matcher`](https://github.com/helix-editor/nucleo) (fuzzy matching), and the Mozilla
CSS crates [`cssparser`](https://github.com/servo/rust-cssparser) and
[`selectors`](https://github.com/servo/stylo). The desktop app is a fork of
**[terax](https://github.com/terax-editor/terax) v0.8.5**, Apache-2.0, whose attribution and LICENSE
we retain in full.

No GPL, LGPL-only, or AGPL code ships in any Hylla binary.

---

Hylla is built **in the open**, and we want the community building with us.
Apache-2.0.
