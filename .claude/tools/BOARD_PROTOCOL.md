# Board protocol — every agent

Your work lives on a board card. Chat and `.md` notes are not the record; the card is.

Every command below is complete. Fill in the `<...>` parts. Do not put the command in a shell
variable: the hook refuses a command that starts with one.

1. **Read your card first**, and again after any compaction:
   `python3 -B .claude/tools/board.py --data-dir <data dir> --as <agent id> get <card id>`
2. **Post progress as you go**, one short comment per step:
   `python3 -B .claude/tools/board.py --data-dir <data dir> --as <agent id> comment <card id> --body "..."`
3. **Record the result** when done:
   `python3 -B .claude/tools/board.py --data-dir <data dir> --as <agent id> outcome <card id> --body "what landed, where, what is left"`
4. **Long or multi-line text?** Write it to a file and pass `--body-file <path>` instead of
   `--body`. `--body-file -` reads stdin.
5. **Find prior work:**
   `python3 -B .claude/tools/board.py --data-dir <data dir> --as <agent id> list --column <column>`
   `python3 -B .claude/tools/board.py --data-dir <data dir> --as <agent id> search "<text>"`
   Add `--archived` to either to include archived cards.

**Orchestrator only** — agents never run these. Ask in an outcome instead ("ready to move to
<column>", "done, archive it").

- Ask the developer:
  `python3 -B .claude/tools/board.py --data-dir <data dir> --as orchestrator ask --card <card id> --title "one line" --body "..."`
- Post a card, optionally under a parent card:
  `python3 -B .claude/tools/board.py --data-dir <data dir> --as orchestrator create --title "..." --body "..." --parent <parent card id>`
- Move a card:
  `python3 -B .claude/tools/board.py --data-dir <data dir> --as orchestrator move <card id> <column>`
- Archive or restore a card. Archive hides it from `list`; it deletes nothing:
  `python3 -B .claude/tools/board.py --data-dir <data dir> --as orchestrator archive <card id>`
  `python3 -B .claude/tools/board.py --data-dir <data dir> --as orchestrator unarchive <card id>`

Every command fails loud with the server's own error; never retry around one. `--json` gives
raw output.
