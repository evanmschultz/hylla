# Hylla Refactor Plan (Distribution + Modular Components)

Status: 2026-02-06 (draft)

## Intent

Hylla should be remote-first and consumption-first. Non-dev users should be able
to query/consume remote graphs without installing local developer dependencies
like `git` or Docker. Local graph creation should be optional via additional
components.

## Goals

- Modular distribution: a small base install plus optional components.
- Keep non-dev install lightweight and dependency-free.
- Enable power users to add local graph creation and language support as needed.
- Keep all Hylla components compatible and easy to update.

## Confirmed Decisions

- A single monolithic binary is not acceptable long-term due to multi-language
  support.
- The base install is remote-first and retrieval-only (consume before create).
- Graph management and retrieval are separate SDK/MCP surfaces; graph creation
  requires the management components, retrieval does not.
- Each language is a separate binary. Languages are never combined into one
  binary.
- Go is the first supported language package; it will include additional
  language modules needed for Go (exact list TBD).
- `brew upgrade hylla` must update all internal Hylla components to their
  latest versions, even when versions do not match.
- Component versions are independent (no global version lockstep).
- The base binary checks installed Hylla components at launch; if out of date,
  it prompts to update.
- External deps (`git`, Docker, etc.) are not managed by Hylla; they are
  detected and version-checked and must be present for local dev workflows.
- The internal manager is called **components**.
- Cross-OS builds and smoke tests will run in a CI matrix for macOS, Linux, and
  Windows.

## Component Model (Confirmed)

Base binary (`hylla`):
- Remote SDK and/or MCP for retrieval use cases.
- No local graph construction or management.
- Bundles TUI dependencies for ease of use.

Graph management components (separate from base):
- Separate SDK and MCP for graph creation/maintenance.

Language modules:
- One binary per language.
- Additional language modules can be grouped into install packs (e.g., Go pack).

Go language module:
- May bundle `gopls` with Hylla-provided binaries.
- Local dev workflows may still require external tools (`git`, Docker).

## Update and Install Behavior (Confirmed)

- A Hylla components manager handles installation and updates of Hylla
  components only.
- On every base launch, Hylla checks component versions and prompts to update
  if out of date.
- If required external deps are missing or unsupported, Hylla blocks the
  workflow and shows an actionable modal.

## Distribution Targets (Known)

- Homebrew is a first-class distribution channel.
- Other OS package managers (Scoop/apt/yum/winget) should be supported, but
  testing strategy is TBD.

## Open Questions (Need Decisions)

- What exactly is in the base “remote” install: retrieval SDK, retrieval MCP,
  or both?
- Should there be a separate `hylla-cli` binary for flags/one-shot commands,
  or keep everything under `hylla`?
- Are TUI dependencies acceptable in headless/cloud installs, and are there
  build or size concerns?
- Where should Hylla components be installed by default (e.g., `~/.hylla/bin`),
  and should that be configurable?
- What is the initial Go dependency module list (json/toml/tmpl/etc.) and how
  are those grouped into packs?
- What is the update security model (signatures, checksums, trust root)?
- How should cross-OS artifacts be built and validated given limited local
  testing capacity?
