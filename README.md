# Hylla — rebuild (`polyglot-foundation` branch)

Hylla is a polyglot code-graph ingest and query engine. This branch (`polyglot-foundation`) is the active rebuild trunk. The Go source tree lives at the worktree root — no subdirectory separation.

## What Hylla is for

Hard questions about a codebase or a corpus — *"does this dependency's CVE actually reach our code?"*, *"do the versions we ship in Docker, CI, and `go.mod` agree?"*, *"what deep idea connects these two papers that never cite each other?"* — are simple to ask and brutal to answer, because the answer is scattered across code, docs, dependency manifests, lockfiles, CI, Dockerfiles, and prose. Hylla builds all of it into **one graph** so a seemingly simple question becomes a single, **bounded, context-limited** query instead of a sprawling manual hunt.

Hylla works in two layers:

- **Hylla provides `debrief`s** — deterministic, token-free pulls over the graph. You ask about one thing; you get back the current static graph truth, its explicit *unknowns*, and the leads to investigate next. A debrief never renders a verdict — it reports what the graph knows and shows you where to go look for real. (Think of sending a capable team and having it report back so you can dispatch other teams to research, test, and confirm — then re-run the debrief and repeat.)
- **The agent harness above Hylla runs `skills`** — the fluid investigations that *act* on those leads (CVE sweeps, supply-chain triage, live testing). Hylla is one tool that behaves like many; it shortens the path to finding issues, but the ongoing cat-and-mouse work is the harness's job.

> **Naming note:** internal code and current MCP wire names (`hylla_skill_run`, `hylla_skill_list`) still use `skill`; a staged rename to `debrief` (the public-facing noun) is in progress — internal `Recipe`/`RecipeClass` type names are stable and will not change.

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
- **Beyond-code vulnerability coverage:** the cross-surface JOIN (manifest vs lockfile vs Docker vs CI drift) and which checks are deterministic vs need an agent.

Architecture behind these: `docs/investigation-layer-design-2026-06-15.md`.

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
