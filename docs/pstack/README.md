# pstack: six skill texts, kept as reference

These six files are copied, unchanged, from pstack by Lauren Tan, MIT licence (see `LICENSE` here):
<https://github.com/cursor/plugins/tree/7a583913eb1b8d1a0ee76753d1a2cf072e7b54f9/pstack/skills>,
version 0.15.46. The developer chose text only, kept in this repository, on card
`tooling-install-and-start-using-pstack-in-our-development-flow-2026-11-23`. The plugin is not
installed. Do not edit these files: to take a newer version, copy it whole and change the commit above.

## How to use them

A workflow brief names a file here, and the agent reads it and applies its idea. They are not
Hylla skills and nothing loads them by itself.

| File | Use it for |
| --- | --- |
| `principle-prove-it-works.md` | Before "done": check the real thing, not a stand-in. |
| `blast-radius.md` | Saying how sure a claim about a change's reach is. |
| `interrogate.md` | The refute stage: a finding survives only when a run proves it. |
| `benchmark-checklist.md` | Seven questions to ask of a measured number. |
| `correct.md` | Turning a repeated mistake into a check that fails on a real past case. |
| `principle-encode-lessons-in-structure.md` | A rule becomes a check, not more text. |

## Hylla's rules win

These texts were written for another setup. Where one tells you to do something Hylla's rules do
not allow, follow `AGENTS.md` and your role's limits, and take only the idea:

- `interrogate.md` names other pstack skills ("arena", "in-your-own-words") that are not here, and
  tells adversaries to work in worktrees. In Hylla a refuter is a read-only workflow agent; it runs
  only the tests its brief names.
- `correct.md` says to commit fixes and to keep a rule table in the agent instruction file. In
  Hylla a builder commits only on its own branch, and a rule changes only through
  `constitutions/hylla.json` with the developer's yes.

## Left out on purpose

The rest of pstack is not copied: its main mode needs a Cursor-only kit; some playbooks merge,
delete simulators or read transcripts in the home folder; one tells a worker never to ask a person.
