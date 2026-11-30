# pstack: six skill texts, kept as reference

These six files are copied, unchanged, from pstack by Lauren Tan, MIT licence (see `LICENSE` here):
<https://github.com/cursor/plugins/tree/7a583913eb1b8d1a0ee76753d1a2cf072e7b54f9/pstack/skills>,
version 0.15.46. The developer chose text only, kept in this repository, on card
`tooling-install-and-start-using-pstack-in-our-development-flow-2026-11-23`. The plugin is not
installed. Do not edit these files: to take a newer version, copy it whole and change the commit and the version above.

## How to use them

A workflow brief names a file here, and the agent reads it and applies its idea. They are not
Hylla skills and nothing loads them by itself.

| File | Use it for |
| --- | --- |
| `principle-prove-it-works.md` | Before "done": check the real thing, not a stand-in. |
| `blast-radius.md` | Finding what a change breaks somewhere else before it lands, and saying how sure that is. |
| `interrogate.md` | The refute stage: a finding survives only when a run proves it. |
| `benchmark-checklist.md` | Seven questions to ask of a measured number. |
| `correct.md` | Turning a repeated mistake into a check that fails on a real past case. |
| `principle-encode-lessons-in-structure.md` | A rule becomes a check, not more text. |

## Hylla's rules win

These texts were written for another setup. Take the idea of each; never follow one of its
commands where `AGENTS.md`, `.hylla/MACHINE.md` or your role's limits say otherwise. In all six:

- **Commits, pull requests, fetches and worktrees.** The texts say "commit", "one commit each",
  "pull the PR", "PR body", "your own worktree". In Hylla only orch touches main, pull requests,
  fetches and worktrees; a builder commits on its own branch; every other agent uses read-only git.
- **Runs.** The texts say to write and run a repro, a test or a benchmark ("run each side at least
  5 times"). A workflow agent runs only what its brief names, and a heavy run goes through the run
  service or the old locks, one at a time.
- **Other processes.** `benchmark-checklist.md` says to find what else is running and stop it.
  Never stop a process that is not yours, and never hold a check back for load.
- **Evidence files.** The texts say to keep scripts, notes or an artifact of a check. In Hylla
  evidence is written only when a run fails, and removed when its card is done.
- **How far a fix reaches.** `correct.md` says to fix mistake classes across the repository, hide
  internals and delete old code. In Hylla you card what you find outside your own module, a move
  between crates is its own piece agreed with orch, and code a person could still want goes only by
  the developer's ruling.
- **CI and rule tables.** `correct.md` names CI and a rule table in the agent instruction file.
  Hosted CI holds no merge: the check is the local gate. A rule changes only through
  `constitutions/hylla.json` with the developer's yes. A new lint tool is a new dependency and
  needs his approval.
- **Names that are not here.** The texts name other pstack skills (`arena`, `in-your-own-words`,
  `how`, `why`, `unslop`), the agent type `generalPurpose`, and Linux tools (`nproc`, `strace`).
  None exists here. Where a text leans on one, use the Hylla skill or workflow stage your brief
  names.

## Left out on purpose

The rest of pstack is not copied: its main mode needs a Cursor-only kit; some playbooks merge,
delete simulators or read transcripts in the home folder; one tells a worker never to ask a person.
