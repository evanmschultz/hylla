# Hylla — rebuild (`polyglot-foundation` branch)

Hylla is a polyglot code-graph ingest and query engine. This branch (`polyglot-foundation`) is the active rebuild trunk. The Go source tree lives at the worktree root — no subdirectory separation.

## What Hylla is for

Hard questions about a codebase or a corpus — *"does this dependency's CVE actually reach our code?"*, *"do the versions we ship in Docker, CI, and `go.mod` agree?"*, *"what deep idea connects these two papers that never cite each other?"* — are simple to ask and brutal to answer, because the answer is scattered across code, docs, dependency manifests, lockfiles, CI, Dockerfiles, and prose. Hylla builds all of it into **one graph** so a seemingly simple question becomes a single, **bounded, context-limited** query instead of a sprawling manual hunt.

Hylla works in two layers:

- **Hylla provides `debrief`s** — deterministic, token-free pulls over the graph. You ask about one thing; you get back the current static graph truth, its explicit *unknowns*, and the leads to investigate next. A debrief never renders a verdict — it reports what the graph knows and shows you where to go look for real. (Think of sending a capable team and having it report back so you can dispatch other teams to research, test, and confirm — then re-run the debrief and repeat.)
- **The agent harness above Hylla runs `skills`** — the fluid investigations that *act* on those leads (CVE sweeps, supply-chain triage, live testing). Hylla is one tool that behaves like many; it shortens the path to finding issues, but the ongoing cat-and-mouse work is the harness's job.

> **Naming note:** the rename to `debrief` is complete in code. MCP wire tools are now `hylla_debrief_run` / `hylla_debrief_list`; config dir is `.hylla/debriefs/`; the Go type is `DebriefResult`; the package is `internal/debrief`. The old `hylla_skill_run` / `hylla_skill_list` names continue to work as **deprecated aliases** (same handlers, alias gate in `internal/mcp/server.go`) — harness authors wired to the old names will see a deprecation note in the tool description and should migrate to `hylla_debrief_*`. Internal `Recipe`/`RecipeClass`/`RecipeSet` Go type names are unchanged.

The design bet is **near-pure-programmatic navigation**: a debrief returns a small connected starting set plus the handles to walk further — so a *cheap* model can mechanically trace an issue and find it, and a *premier* model can go far deeper with much higher confidence, both starting from the same simple question and drilling to their heart's content.

### The feature that makes Hylla shine: cross-domain concept groups

Hylla builds the structural graph **and** decides how things get *hierarchical summaries*, bottom-up. Lower-level summaries are produced first, and a higher-level summary must be **grounded in all of its children** — Hylla enforces that ordering and that completeness even when the summarization is driven by an external agent over MCP. Those grounded, layered summaries feed **concept groups**: the mechanism that connects *disparate* sources which never reference each other — a biology paper and a knot-theory paper that share a deep topological idea get an edge. Making that cross-domain linking real, fast, and trustworthy is the north star.

### Honesty: security is a cat-and-mouse game

Hylla does **not** claim to solve vulnerability detection. Dependencies, supply-chain worms, CI/version drift, and prompt-injection are a permanent arms race, and our coverage is partial and always catching up. What Hylla aims to do is make the *investigation* fast, cheap, and graph-native — and stay honest about its limits. We are building this **in the open** and want the community building with us.

### Open questions (we want your help)

- **Prompt-injection resistance** in summary/enrichment: structuring prompts + the enrichment protocol so malicious content in ingested code/docs can't hijack a summary. We treat this as a first-class goal and will build the system for it — but not at the expense of shipping the core.
- **Re-examination:** when and how to re-summarize / re-group as code, deps, or surrounding knowledge change (and as new CVEs land).
- **Human-in-the-loop:** where human input belongs in summarization, concept grouping, and verdicts — without poisoning determinism.
- **Cross-domain concept quality:** what makes a good cross-paper / cross-domain edge, and how to keep them trustworthy.
- **Beyond-code vulnerability coverage:** the manifest-vs-lockfile dependency-drift JOIN is now shipped (`ports.DriftChecker.DepDrift`, `hylla_vuln_drift` MCP tool, `App.DriftForArtifact` Wails binding, `DriftPanel` FE). The broader forward roadmap — ingesting commodity SARIF output (OSV-Scanner, govulncheck, zizmor, hadolint, Trivy) and building cross-surface JOIN predicates across Docker/CI/config — is still ahead.
- **Cheapest-model tiering for ingestion:** how to detect that a cheap model has failed or produced below-threshold output, what the tier boundaries should be, and how to account for cost across a heterogeneous artifact corpus. Cheap-first with escalation-on-failure is the goal — the detection heuristics are the open problem.
- **Multimodal / image embeddings:** ColPali-style per-page-image embeddings for figure and table search (find "the diagram that shows the attention mechanism" without reading every page). Choosing an embedding backend, handling large image corpora efficiently, and integrating image-retrieval results with text-retrieval results are all open questions.
- **Blob-store and page-render backend choices:** the current design uses a local filesystem blob store and go-pdfium for rendering — neither is obviously correct at scale or in hosted environments. Alternatives (object storage, remote render services, GPU-accelerated extractors) have different cost, latency, and portability tradeoffs, and we have not committed to a final shape.

Architecture behind these: `docs/investigation-layer-design-2026-06-15.md`.

## Lossless ingestion, cheap consumption

Hylla's ingest pipeline is built around one non-negotiable: **never discard the source**. Everything else — extraction quality, embedding strategy, model tier — is a dial you can turn later. Losslessness is what makes every later dial meaningful.

### Three-layer architecture

**Layer 0 — the original bytes.** Every ingested artifact is hashed and kept verbatim in a content-addressed blob store (`.hylla/blobs/<sha256>`). The blob is the source of truth. Bytes never go into DGraph; graph nodes carry a `{hash, content-type, byte-length}` reference to the blob, not the content itself.

**Layer 1 — per-page renders.** Every page is rendered to an image and stored as a blob alongside the original. This is visually lossless and multimodal by construction: equations, figures, two-column layout, tables — everything text extractors silently discard — is preserved at ingest time. MCP sampling can hand a page-image content block directly to a multimodal consumer model, token-free. The node model flows `doc.Doc` (raw blob ref) → `doc.Page` (page-image blob ref + extracted page text) → `doc.Section / Paragraph / Image / Figure / Table`.

**Layer 2 — structured extraction.** A best-effort markdown or structured text extraction sits on top of the image layer as a *derived*, cheap navigation aid. It is deliberately lossy — it exists to make the graph traversable without fetching blobs — and it never replaces or modifies the Layer 0 source. Tools are swappable behind a `ports.DocLoader` interface: go-pdfium (MIT, Go-native, no-GPU) for page rendering; MinerU (Apache, strongest on math/LaTeX) or Docling (MIT, strongest on tables) as sidecar extractors; EPUB keeps the zip and extracts XHTML and images directly, no OCR needed.

### Ingest expensive, consume cheap

Ingestion is where you spend. You capture the original, the page images, and the structured extraction once, with whatever compute it takes, and you do it completely. After that, the lossless graph becomes cheap to consume: cheaper models can summarize, traverse the graph, sharpen edges, propose concept-node groupings, and surface cross-artifact connections — increasingly via the MCP surface where the consumer's own model does the heavy lifting, token-free, against blobs it can actually see.

The design bet is that a one-time, thorough ingest pays for itself the first time you ask a question that would otherwise require re-reading the source.

### Goal: cheapest-model-first tiering (not yet built — community-open)

The target behavior for ingestion is **cheap-first, escalate on failure**: try the cheapest model tier that can handle the artifact; promote to a more capable tier only when the cheaper tier fails or produces below-threshold output. This tiering strategy is **not yet implemented** — it is an open design problem and one of the places we most want community input. The tradeoffs (failure detection heuristics, tier boundaries, cost accounting) are non-trivial and we would rather get them right than ship a bad default.

### Our default tiering (a belief, not a rule)

While the detection heuristics and tier boundaries are still open problems (see above), the hylla-org has a working default we run for our own ingestion — stated here as a **belief**, not a specification, and certainly not an enforcement:

1. **Cheap models do the initial hierarchical summaries.** Each node's summary only needs its own content plus its children's summaries in the prompt. That is exactly what the enforced bottom-up grounding provides, which means a cheap model has everything it needs and nothing more. It is a well-scoped, local task; we believe cheap models handle it well.

2. **A mid-level model creates the concept nodes.** Per-artifact concept-group extraction, and then the cross-artifact concept nodes and edges, need more semantic judgment than plain summarization. We run a mid-tier model for this step in our own ingestion.

3. **Concept connections are cross-checked with vector-similarity search over 5–10 variants.** This catches cross-artifact links that a single cheap pass might miss. Because the lossless graph makes re-running cheap, the cost of a few extra similarity passes is low and the recall gain is real.

Hylla does **not enforce** which model does what. Nothing in the codebase or the protocol mandates this split — you can run a single model for everything, or invert the tiers entirely, and Hylla will not complain. This is simply the default we have settled on for the hylla-org's own use, and we are stating it openly so the community has a concrete starting point to react to, not because we believe it is optimal.

We actively **welcome and encourage community discussion and input** on the cost/quality tiering problem. If you have run different splits, seen failure modes in cheap-model summarization, or have ideas on the right detection heuristics — open an issue or start a discussion. The goal is to get this right, not to defend a default.

### Limitations (stated plainly)

- **Multimodal capture must happen at ingest time.** You cannot cheaply reconstruct what was not captured. If page images were not rendered at ingest, a later re-index is needed — there is no retroactive losslessness.
- **Cheap-model graph-directed edits are limited to text and code.** In the domain where Playwright, visual verification, or runtime behaviour matters, cheap models cannot substitute for the full verification stack. Graph-directed edits work well for text-form and code-form artifacts; visual/rendered surfaces require the multimodal pipeline and appropriate QA.

## Repository layout

```
cmd/hylla/          CLI entrypoint
internal/           implementation packages (ports, adapters, core, ...)
magefile.go         build + test automation (mage targets)
go.mod / go.sum     module: github.com/evanmschultz/hylla
CLAUDE.md           project rules, orchestrator role boundaries, build discipline
PLAN.md             cascade drop index
SPEC.md             foundational rebuild specification
workflow/drops/     per-drop planning, build, and QA artifacts
```

## Prerequisites

- Go 1.26+
- [Mage](https://magefile.org/) (`go install github.com/magefile/mage@v1.17.2`)
- Docker (required for `mage check` — uses testcontainers for integration tests)

## Common commands

```sh
mage build       # compile the binary
mage check       # full deterministic verification (format, vet, test, coverage)
mage checkPkg <pkg>  # verify one package (used per-droplet during build)
mage fix         # run gofumpt formatting
```

**Never use raw `go build` / `go test` / `go vet`.** Always go through mage. See `mage -l` for the full target list.

## Design documents

- `SPEC.md` — canonical rebuild specification (DROP_2, closed 2026-05-11).
- `POLYGLOT_GDD_DESIGN_NOTES.md` — cross-drop design input for rebuild drops DROP_5 onward.
- `CLAUDE.md` — orchestrator rules, agent bindings, tech stack, Go quality rules.
- `AGENT_CASCADE_DESIGN.md` — cascade workflow concept source.

## Branch history note

The `polyglot-foundation` branch previously carried the old Hylla tree at root alongside the rebuild under a `next/` subdirectory. DROP_6.5 (2026-05-18) collapsed the rebuild to root and removed the old tree. Git history for earlier drops reflects the pre-collapse layout.
