# Board protocol — every agent

Your work lives on a board card. Chat and `.md` notes are not the record; the card is.

Set once: `B="python3 -B .claude/tools/board.py --data-dir <data dir from your brief> --as <your agent id>"`

1. **Read your card first**, and again after any compaction: `$B get <card_id>`.
2. **Post progress as you go**, one short comment per step: `$B comment <card_id> --body "..."`.
3. **Record the result** when done: `$B outcome <card_id> --body "what landed, where, what is left"`.
4. **Blocked on the developer?** The orchestrator asks: `$B ask --card <card_id> --title "one line" --body "..."`.
5. **Find prior work:** `$B list [--column C]` · `$B search "<text>"`.
6. **Moving and archiving cards is not on the MCP surface yet** — `move`/`archive` refuse. Say "ready to move to <column>" in an outcome instead.

Every command fails loud with the server's own error; never retry around one. `--json` gives raw output.
