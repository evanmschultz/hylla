# Hylla × lagom — sealed MCP projections

[lagom](https://github.com/hylla-io/lagom) is a stdio MCP proxy: it spawns an
upstream MCP server as a child process, runs its own `initialize` handshake
against it, and narrows the `tools/list` surface + per-tool argument schema
the harness actually sees down to a sealed allowlist declared in a
`lagom.toml` projection file. Hylla's own [`ScopeBinding`] (in `hylla-mcp`)
is the in-server gate every consumer gets regardless of how it's launched;
lagom is the *consumer-side* sealed sandbox layered on top — an integrator
narrows the surface a given agent role can even see, before Hylla's own
scope check ever runs.

This directory ships sealed projections narrowing the Hylla MCP surface per
agent role:

| Projection | Role | Keeps | Drops |
|---|---|---|---|
| [`researcher.toml`](./researcher.toml) | strictly non-mutating exploration (`hylla_search.reinforce=false` is pinned and hidden) | search/nav/node/analytics/skill tools | activation telemetry, `hylla_ingest`, `hylla_graph_edit`, `hylla_shadow_*`, `hylla_submit_summary`, `hylla_submit_concepts` |
| [`summary.toml`](./summary.toml) | one summary agent, one node (the shipped `enrichment` route) | `hylla_submit_summary` only, its `node_id` and `caller_id` pinned per spawn | everything else, the ready feed and context read included |
| [`concept.toml`](./concept.toml) | one concept agent over the summaries in its prompt | `hylla_submit_concepts` only, its artifact and branch pinned | everything else |
| [`enrichment.toml`](./enrichment.toml) | an agent that drains the frontier itself (not the shipped route) | the enrichment trio (`hylla_enrichment_context`/`hylla_submit_summary`/`hylla_enrichment_ready`) | everything else |
| [`orchestrator.toml`](./orchestrator.toml) | a hand-launched orchestrator; **mint it, never wire it directly** (below) | `hylla_board_get`, `hylla_card_move`, `hylla_card_archive`, `hylla_card_unarchive` + the corpus reads, each pinned to one artifact+branch+snapshot | every corpus write, GDD, shadow, ingest, admin, settings, workflow run, and the pinned card tools |
| [`gdd-editor.toml`](./gdd-editor.toml) | **non-operational legacy projection pending WFAUTH-2/3 + G12b** | legacy `hylla_graph_edit`, shadow copy/diff/merge, search/nav | current mode-2 edit tools, `hylla_gdd_commit`/`abandon`/`resume`, and correct spawned serve authority |

Each file is a **sealed allowlist**: `default-presence = "drop"` means every
`hylla_*` wire name lagom's spawn-time drift probe discovers on the upstream
is dropped from `tools/list` unless a `[tools.<wire_name>]` stanza with
`presence = "keep"` says otherwise. Kept tools also carry a slimmed
`description` — a Tier-1 override of Hylla's own (broader) tool doc, scoped
to what that role actually needs to know.

## Sealed-bounds narrowing story

lagom's `merge(base, overlay)` is **narrow-only**: an end-user overlay
composed on top of one of these files may drop more tools or tighten an arg
constraint further, but re-adding a dropped tool, loosening a constraint, or
un-pinning an arg is a **load-time error**. That means these three files are
a hard ceiling an integrator can compose an end-user's own config against
without ever having to trust the end-user not to widen it back open — the
enforcement lives in lagom itself, not in a convention Hylla has to police.

Nothing here replaces Hylla's own `ScopeBinding` gate: `hylla serve` still
enforces its scope (kinds/language allow-deny, out-of-scope-write) on every
request regardless of what already got dropped upstream by lagom. The two
layers are independent and both apply — lagom narrows what a harness can
even *see*; `ScopeBinding` narrows what the *server* will actually do.

## Install

```sh
cargo install --git https://github.com/hylla-io/lagom lagom-cli --tag v0.1.0
```

(Or from a local clone: `cargo install --path crates/lagom-cli`, or
`cargo build --release -p lagom-cli` for a `./target/release/lagom` binary.)

## Wiring a projection into `.mcp.json`

lagom wraps the real `hylla serve` invocation, trailing it after `--`; the
env block a harness gives the `lagom` entry is what the spawned `hylla`
child inherits (lagom does not scrub or rewrite env — see the caveats
below). See [`.mcp.json.example`](../../.mcp.json.example) at the repo root
for a worked example wiring `researcher.toml`:

```json
{
  "mcpServers": {
    "hylla": {
      "command": "lagom",
      "args": [
        "serve",
        "--config",
        "packaging/lagom/researcher.toml",
        "--",
        "hylla",
        "serve"
      ],
      "env": { "...": "Hylla's env vars go here — the child inherits them" }
    }
  }
}
```

A workflow step declaring a `for_each` fan-out (the shipped `enrich` definition
names the ready feed, the context tool and `node_id`) never needs this: Hylla
reads the declared feed and each item's context itself, and mints each summary agent a session that keeps only its own write. **Do not wire `gdd-editor.toml` yet:** it is a fail-closed
legacy inventory that omits current edit/commit/resume/abandon tools and the
spawned server still lacks WFAUTH-2/3 authority materialization/pinning. G12b
will replace it with a live-registry-derived lock before dogfood. Add
`"--audit", "<path>.jsonl", "--run-id", "<id>"` before the trailing `--` for
a refirable JSONL trace (`lagom refire`).

## Minting a session you launch yourself

A workflow spawn is minted for you. A session you start by hand is not. Mint it:

```sh
hylla --config /abs/hylla.toml policy mint \
  --ceiling packaging/lagom/orchestrator.toml \
  --artifact-id github.com/me/repo --branch main --version-pin @LATEST \
  --serve unbound --session orch-1 > orch.mcp.json
```

- Stdout is the `mcpServers` entry. Merge it into the session's `.mcp.json`.
- It launches `lagom refire` over a persisted record, under
  `<data-dir>/agent-runs/runs/session-<name>/lagom/mint.json`.
- Every kept corpus read has `artifact_id`, `branch` and `version_pin` pinned:
  hidden from the agent and overwritten on every call.
- `--version-pin @LATEST` resolves to one snapshot at mint time. Re-mint to move it.
- A session name is used once. Reuse is refused.
- `--upstream-env NAME` passes a variable the served `hylla` needs. Its value is
  read for the mint's probe only; the entry carries `${NAME}`.

**Why `--serve unbound` for the orchestrator.** `hylla_board_get` is
orchestrator-only, and `hylla serve` refuses every orchestrator-only tool once it
binds an authority tuple. So the orchestrator's branch boundary is lagom's pin
alone; the server does not re-check it. `--serve bound` adds the server-side check
for a ceiling that keeps no orchestrator-only tool.

**Board writes.** The orchestrator moves, archives and unarchives cards here. Those
three name their card `card_key`, so they need no card pin. Archive hides a card from
`hylla_board_get` and deletes nothing; `include_archived` shows it again.

**Who may archive.** Only the orchestrator. The board writes are orchestrator-only: a
card-pinned agent serve refuses them for every card, its own included, and
`workflow-step.toml` does not keep them.

**Not kept here yet.** `hylla_card_create` and `hylla_question_ask` take a `card_id`
argument, which the gate reads as needing a card pin, so this ceiling drops them.

## Caveats specific to wrapping Hylla's rmcp stdio server

- **Double initialize.** lagom completes its own `initialize` →
  `notifications/initialized` → `tools/list` drift probe against the
  upstream at spawn time, then forwards the harness's own later
  `initialize` verbatim. Hylla's rmcp server therefore receives
  `initialize` twice on the same stdio session — proven tolerated by
  `crates/hylla-cli/tests/lagom_compat.rs`.
- **Only `tools/list` and `tools/call` are intercepted.** Everything else
  (initialize, notifications, resources, prompts, pagination, and tool
  *results* — structured content included) passes through verbatim,
  unfiltered. If a future Hylla tool result embeds sensitive fields, lagom
  will not redact them.
- **Single-page drift probe.** The probe issues one `tools/list` with no
  cursor follow-up, so Hylla must keep returning its full tool table in one
  page (the current `rmcp` wiring already does).
- **No upstream env flag.** lagom's CLI has no `--env` — the spawned `hylla`
  child inherits lagom's own process env in full. Non-issue here since
  Hylla is the trusted upstream being wrapped, not an untrusted third party.
