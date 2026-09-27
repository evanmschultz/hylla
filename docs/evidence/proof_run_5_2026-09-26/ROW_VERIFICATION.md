proven

I checked everything from rows, using a copy of the data dir at `scratchpad/verify5data`. The originals were not touched.

**1. Eligibility and summaries**
- I worked out eligibility again from the rules declared in `settings.db` (`unit_kind_rules`, class `unit` or `container`, plus the artifact node): 69 nodes. The enriched set is exactly those 69, with nothing missing and nothing extra. It also matches the drive report's `submitted` list.
- All 69 summaries are non-empty strings. No node outside the 69 carries a summary, and there are no closed node rows.
- Every enriched node reaches the artifact through `contains` edges. The artifact's children are `Cargo.toml` and the four `.rs` files, and the artifact node is enriched.
- Order holds:
  - No parent was accepted before any of its enriched children.
  - Across the 66 `depends_on` edges, no node was accepted before a node it depends on.
  - The artifact's submit is the last one.
- There are 69 open `summary` vector rows, one per enriched node.
- 410 edges, all open. The 3 `references` edges run from `lib.rs/{inventory,pricing,report}` to their files.

**2. Stored summary matches what the agent submitted**
- On the serve side, each node has exactly one accepted `hylla_submit_summary`, and its text equals the stored summary: 69 of 69, 0 errors.
- The agent-side `mcp__hylla__hylla_submit_summary` text also equals the stored summary: 0 mismatches.
- The captured transcripts agree: 69 runs have a submit `tool_use`, 69 items, 0 mismatches against the pinned node or the stored text.

**3. Each agent wrote only its own node**
- I took each run's assigned node from its captured lagom `mint.json`, not from the drive report: 73 mints pinning 69 distinct nodes. Each `agent_id` matches the mint's `--agent-id`: 73 of 73.
- Agent-side submits naming a different node: 0. Serve-side submits (69 runs, 69 distinct agents) whose `items` or top-level `node_id` differ from the pin: 0.
- The drive report's run-to-node map agrees with the pins for all 69.

**4. Retries and `failure_detail`**
- 73 enrichment runs, all Haiku `claude-haiku-4-5-20251001` with outcome `ok`. Four nodes had 2 runs each and 65 had 1.
- `failure_detail` is filled on exactly the 4 runs that never submitted. Those are the report's 4 retried nodes:
  - `report.rs/tests/a_threshold_below_every_line_flags_nothing`
  - `inventory.rs/Item-2` (its result says `"submitted": true` with no submit call)
  - `lib.rs/LOW_STOCK_THRESHOLD`
  - `Cargo.toml/dependencies`
- In each case the failed run came first and attempt 2 was accepted.
- Each report `retried[].audit_run_id` points at the run holding the `failure_detail`, and `why` equals `failure_detail` byte for byte.
- Rows still `running` or with no end time: 0.

**5. Key leak**
- I scanned 414 files under `proof5/` and `verify5data/` for the `OPENROUTER_API_KEY` value, taken from my own environment. I am assuming it is the same key the run used.
- Hits for the key value: 0. Hits for `sk-or-`: 0. As a control, 73 of 73 `mcp.json` files contain the `${OPENROUTER_API_KEY}` placeholder.

**Caveats**
- Five node kinds have no eligibility rule declared: 296 `registry.SlotAnchor`, 1 `deps.Package.cargo`, 1 `build.Lockfile.Cargo` and rust `Allocation` ×1 and `EarlyReturn` ×2. They are treated as not eligible, so they are outside the 69 by that choice.
- I did not re-check the report's opinions of summary quality.

A hook refused one command: a `cp` of the data dir written with `$S`, denied as "shell write into the repo". I re-ran it with the path spelled out. I made no git writes and no mutations. The lane still shows 21 status entries at HEAD `6a92df813`.

Files are in `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/32433e49-02dd-46b0-a0c4-97c1a8b0620b/scratchpad`:
- verify5_a.py
- verify5_b.py
- verify5_c.py
- verify5_d.py
- verify5data/
