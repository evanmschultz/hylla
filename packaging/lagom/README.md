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
| [`orchestrator.toml`](./orchestrator.toml) | a hand-launched orchestrator; **mint it, never wire it directly** (below) | `hylla_board_get`, `hylla_board_entry_get`, `hylla_card_children`, `hylla_board_search`, `hylla_board_columns`, `hylla_board_column_change`, `hylla_card_move`, `hylla_card_pin`, `hylla_card_edit`, `hylla_card_style`, `hylla_card_reparent`, `hylla_card_history`, `hylla_card_archive`, `hylla_card_unarchive`, `hylla_card_attach`, `hylla_card_delete` + the corpus reads, each pinned to one artifact+branch+snapshot | every corpus write, GDD, shadow, ingest, admin, settings, workflow run, and the pinned card tools |
| [`builder.toml`](./builder.toml) | a hand-launched builder session on the board; mint it with `--board-channel` and `--card-scope free` | `hylla_board_get`, `hylla_board_entry_get`, `hylla_board_search`, `hylla_board_columns`, `hylla_card_get`, `hylla_card_children`, `hylla_card_history`, `hylla_card_comment`, `hylla_card_create`, `hylla_card_move`, `hylla_card_attach`, `hylla_card_ack`, `hylla_card_archive` | every corpus tool and every other board write |
| [`board-agent.toml`](./board-agent.toml) | a hand-launched board session (cards, board, questions) | the builder set + `hylla_question_ask`, `hylla_question_answer` | every corpus tool and every other board write |
| [`planner.toml`](./planner.toml) | a hand-launched planner session | the board-agent set + `hylla_card_edit` | every corpus tool and every other board write |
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

Nothing. lagom is linked into `hylla`. Every gated entry runs
`/abs/path/to/hylla lagom-gate refire --record <mint.json> -- <upstream>`, so no
`lagom` on PATH is needed or used.

## Wiring a projection into `.mcp.json`

Mint it (below). The printed entry is the wiring; see
[`.mcp.json.example`](../../.mcp.json.example) at the repo root. The env block a
harness gives the entry is what the spawned `hylla serve` child inherits.

A workflow step declaring a `for_each` fan-out (the shipped `enrich` definition
names the ready feed, the context tool and `node_id`) never needs this: Hylla
reads the declared feed and each item's context itself, and mints each summary agent a session that keeps only its own write. **Do not wire `gdd-editor.toml` yet:** it is a fail-closed
legacy inventory that omits current edit/commit/resume/abandon tools and the
spawned server still lacks WFAUTH-2/3 authority materialization/pinning. G12b
will replace it with a live-registry-derived lock before dogfood.

## Minting a session you launch yourself

A workflow spawn is minted for you. A session you start by hand is not. Mint it:

```sh
HYLLA_DATA_DIR=/abs/data-dir hylla policy mint \
  --ceiling orchestrator \
  --artifact-id github.com/me/repo --branch main --version-pin @LATEST \
  --serve unbound --session orch-1 > orch.mcp.json
```

- Stdout is the `mcpServers` entry. Merge it into the session's `.mcp.json`.
- `HYLLA_DATA_DIR` names the data directory whose `settings.db` the mint reads;
  omit it for the platform default. Hylla reads no settings file.
- It launches this `hylla` binary's gate over a persisted record, under
  `<data-dir>/agent-runs/runs/session-<name>/lagom/mint.json`.
- Every kept corpus read has `artifact_id`, `branch` and `version_pin` pinned:
  hidden from the agent and overwritten on every call.
- `--version-pin @LATEST` resolves to one snapshot at mint time. Re-mint to move it.
- The corpus flags come together, and only for a ceiling that keeps a corpus tool. A
  ceiling that keeps none is refused them; one that keeps one is refused without them.
- Each mint needs its own run id so retained records cannot be overwritten. Omit
  `--session` to generate one. Explicit run ids are used once; reuse is refused.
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

**Who may archive.** Unpinned contributor ceilings keep archive for their handoff
lifecycle and drop `hylla_card_unarchive`. They pin `archive_reach` to `own`:
the channel's stored identity must match the card's creator, not its last writer.
A custom ceiling that keeps unarchive can pin the same reach for restore.
A plain channel serve has no such limit. A ceiling with this pin cannot keep either
nested batch tool; mint refuses it. A card-pinned agent serve refuses archive for
every card, its own included; `workflow-step.toml` does not keep it.

**Card reach.** The contributor ceilings keep `hylla_card_create`; board-agent and
planner also keep `hylla_question_ask`. These need explicit `--card-scope free` when
minted without a card pin.

## Minting a board session

A board session (builder, planner, board-agent) reads no corpus, so it names none:

```sh
hylla policy mint --ceiling builder --board-channel builder-an --card-scope free \
  --serve unbound --server-name hylla_board > builder-an.mcp.json
```

- `--board-channel <name>` is checked as `hylla serve` checks it: a name the board cannot
  hold is refused, and an older name resolves to the name it means. The recorded upstream
  is `serve --board-channel <name>`, so a launch naming another is refused by the gate.
- Every kept tool declaring `author` has it pinned to the name: hidden, and overwritten on
  every call. A free-reach `agent_id` is pinned the same way where it is the writer, and
  forbidden where the tool names its writer `author`.
- `--card-scope free` lets kept card tools name their card; the serve's own reach check is
  then the only card boundary. The record shows it: each open card argument is an explicit
  `passthrough`. Without it, a ceiling keeping a card tool is refused.
- The entry names the real binary, even when `hylla` is a link to it.
- Mint holds a temporary board-name claim, so a name a live session holds is refused
  until that session ends. Discovery runs without a channel and registers no identity.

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
- **No upstream env flag.** The spawned `hylla serve` child inherits the
  gate's own process env in full. Non-issue here since Hylla is the trusted
  upstream being wrapped, not an untrusted third party.
- **A pre-flight failure closes stdout.** When the gate cannot start (missing
  record, upstream spawn, probe, drift) it writes the cause to stderr and exits;
  the harness sees a closed connection. lagom's own CLI answers the harness's
  `initialize` with the cause instead, but that reply is not in `lagom-proxy`'s
  library API, so the built-in gate cannot give it.
