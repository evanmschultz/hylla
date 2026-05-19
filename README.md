# Hylla — rebuild (`polyglot-foundation` branch)

Hylla is a polyglot code-graph ingest and query engine. This branch (`polyglot-foundation`) is the active rebuild trunk. The Go source tree lives at the worktree root — no subdirectory separation. The rebuild proceeds drop-by-drop per the cascade workflow described in `CLAUDE.md` and `workflow/drops/WORKFLOW.md`.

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
- [Mage](https://magefile.org/) (`go install github.com/magefile/mage@v1.17.0`)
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
