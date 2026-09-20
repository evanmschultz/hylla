# Cascade tooling inventory

Measured 2026-09-15 at HEAD `bbfda05d`, worktree `/Users/evanschultz/Developer/hylla/hylla/main`.
Scope: every `.py` under `.claude/skills/cascade/` and `.claude/hooks/`. Read-only pass; nothing
was executed.

## Method + limits

- **Caller search** = `rg` over `.claude/` (excluding `__pycache__/`, `*.log`, `*.jsonl`, `*.toon`,
  `agent-records/`, `agent-audits/`), plus `docs/CASCADE_METHODOLOGY.md`, `docs/cascades/FORMAT.md`,
  `docs/HANDOFF.md`, `CLAUDE.md`, `HYLLA.md`. Session transcripts, agent audit digests, cascade
  records and `graphify-out/` were EXCLUDED: they record past invocations, not current wiring.
- **A "no in-repo caller" row is not proof nothing runs it.** Most of these are invoked BY HAND by
  the orchestrator, which leaves no trace in tracked files. Where that is the only plausible caller
  the row is `UNKNOWN`, not `ONE-OFF`, unless the file's own docstring names a single finished job.
- `graphify query` was not used; the graph indexes code but these findings rest on bytes read here.

---

## 1. Per-file table — `.claude/skills/cascade/`

| path | LOC | purpose (its own words) | executed by | test | last commit | class |
|---|---|---|---|---|---|---|
| `node.py` | 1847 | "Field-level writer for cascade node records — the ONLY write path." | `supervise.py`, `board.py`, `brief.py`, `mint.py`, `mint_seal.py`, `mint_spec.py`, `mint_twins.py`, `regen_twins.py`, `recut.py`, `reanchor.py`, `amend.py`, `apply_repair.py`, `fix_tree.py`, `sol_record.py`, `sol_audit.py`, `advance.py`, `cross_cascade.py`, `evidence_orphans.py`, `check_nodes.py`, `run_sol.sh`; hooks `subagent_gate.py`, `cascade_records_guard.py`, `cascade_records_subagent_guard.py`; ALL 14 `.claude/agents/cas_*.md`; `SKILL.md`, `HYLLA.md`, `HANDOFF.md`, `FORMAT.md`, `CASCADE_METHODOLOGY.md` | `node_test.py` (2972) + `node_guard_test.py` (195) — both drive the real binary via `subprocess.run([sys.executable,"-B",NODE,...])` | 2026-09-15 | **CORE** |
| `check_nodes.py` | 2501 | "Validate a cascade node directory against docs/cascades/FORMAT.md. Fail loud." | hooks `cascade_records_guard.py`, `cascade_records_subagent_guard.py` (wired in `settings.json`), `subagent_gate.py`; `node.py`, `regen_twins.py`, `reanchor.py`, `mint_seal.py`, `cross_cascade.py`; `cas_rs_plan.md`, `cas_fe_plan.md`; `SKILL.md`, `HYLLA.md`, `HANDOFF.md`, `FORMAT.md`, `CASCADE_METHODOLOGY.md` | `check_nodes_test.py` (2214) — subprocess against real fixture dirs | 2026-09-15 | **CORE** |
| `supervise.py` | 1300 | "Run the cascade frontier to completion, firing follow-ups, until it needs a human." | `advance.py`, `routing.py`; `SKILL.md`, `HYLLA.md`; `cas_rs_plan.md`, `cas_fe_plan.md` | `supervise_test.py` (624) — imports `suite_crates`, `mutated_crates`, `crate_conflict`, `Job`, `reap`, `refutation_block`, `sibling_lens`, `forget_graded_round`, `pending_work`, `last_agent_message`, `land_builder_outcome` | 2026-09-15 | **CORE** |
| `advance.py` | 488 | "What should be dispatched RIGHT NOW, and for anything refuted, why — in one call." | `supervise.py`, `board.py` (`import advance`), `ready.py` (`from advance import seals_passed`) | `advance_test.py` (234) — `from advance import seals_passed, classify` | 2026-09-15 | **CORE** |
| `rundir_gate.py` | 851 | "PreToolUse gate for a headless cascade RunDir: read-only git, no shell file writes." | `supervise.py` (seeds it into each RunDir's settings) | `rundir_gate_test.py` (435) — `import rundir_gate as g` | 2026-09-15 | **CORE** |
| `brief.py` | 355 | "Render a dispatch brief from a record, so the orchestrator never retypes one." | `supervise.py`, `advance.py`, `mint_seal.py`; `subagent_gate.py` (exemption list); `SKILL.md`, `HANDOFF.md` | **NONE** | 2026-09-15 | **CORE** (untested — 23 commits, sits on every dispatch) |
| `routing.py` | 261 | "Which model runs each cascade role, at what effort — HYLLA.md §5's role table as data." | `supervise.py`; `SKILL.md`, `HYLLA.md`, `cas_rs_plan.md`, `cas_fe_plan.md` | `routing_test.py` (156) — `import routing` | 2026-09-15 | **CORE** |
| `copies.py` | 337 | "Isolated mutation copies: where a review lens breaks the code, watches the test go red, and restores." | `supervise.py` (`import copies`); `SKILL.md`, `CASCADE_METHODOLOGY.md` | `copies_test.py` (199) — `import copies` | 2026-09-15 | **CORE** |
| `board.py` | 334 | "The cascade board: see the work, click a node, answer on it — and the orchestrator hears you." | none in-repo; its own docstring: "THE DEVELOPER STARTS IT, NEVER AN AGENT". Imports `advance`; shells out to `node.py show` / `node.py comment` | `board_test.py` (96) — `import advance`, `import board` | 2026-09-15 | **CORE** (developer-invoked entry point) |
| `apply_repair.py` | 339 | "Apply a planner's returned repair — markdown with labelled ```json blocks — through node.py." | none in-repo (orchestrator-invoked). It EXECUTES `mint_spec.py` and `node.py` | `apply_repair_test.py` (295) — subprocess against the real script | 2026-09-10 | **CORE** (12 commits, tested entry point) |
| `sol_record.py` | 149 | "Land a headless Sol verdict on its own node without a human or model in the write path." | `evidence_orphans.py` (comment); `SKILL.md`, `HYLLA.md` | `sol_record_test.py` (97) — subprocess | 2026-09-15 | **CORE** |
| `mint_twins.py` | 157 | "Mint the missing QA twins for every gradeable node in a cascade, for one phase." | `supervise.py` | `mint_twins_test.py` (106) — subprocess | 2026-09-15 | **CORE** |
| `regen_twins.py` | 100 | "Regenerate every QA twin's graded contract from its target's CURRENT record." | `mint_twins.py`, `brief.py`, `node.py` (comment); `HYLLA.md`, `CASCADE_METHODOLOGY.md` | **NONE** | 2026-09-13 | **CORE** (untested; 10 commits; imports `node.BUILD_PREAMBLE`/`LENS_PREAMBLE`/`twin_contract`) |
| `reconcile.py` | 122 | "Which non-terminal droplets already have their work in HEAD?" | `ready.py` names it; `SKILL.md`, `FORMAT.md`, `HANDOFF.md`, `node.py` (comment) | **NONE** | 2026-09-09 | **CORE** (documented surface, untested) |
| `mint_spec.py` | 95 | "Mint a batch of droplets from a JSON spec, through node.py." | `apply_repair.py` (`subprocess.run(["python3","-B",".claude/skills/cascade/mint_spec.py",...])`) | **NONE** | 2026-09-09 | **CORE** (executed by a CORE module; also the natural fold target for `mint.py`/`amend.py`) |
| `mint.py` | 159 | "Mint planner-authored children through node.py with an argv LIST, never a shell string." | none in-repo | **NONE** | 2026-09-10 | **FOLD** → same behaviour as `mint_spec.py` (walk a planner field set into `node.py create` argv, structured fields via temp files); differs only in accepting markdown as well as JSON |
| `amend.py` | 57 | "Apply a planner's AMENDED field set to existing records, through node.py, via argv lists." | none in-repo | **NONE** | 2026-09-08 | **FOLD** → the `set`-side twin of `mint.py`/`mint_spec.py`; 1 commit |
| `ready.py` | 57 | "Which BUILD droplets could a builder be dispatched to right now?" | `reconcile.py` (names it); `SKILL.md` | **NONE** | 2026-09-14 | **FOLD** → a strict subset of `advance.classify`'s `builder` bucket; already imports `advance.seals_passed`, then re-implements the blockers-complete predicate inline |
| `census.py` | 58 | "Whole-repo cascade census: what is live, what is wedged, what is finished." | none in-repo | **NONE** | 2026-09-08 | **FOLD** → re-implements READY/WEDGED with its own terminal set; same predicate as `ready.py`/`advance.py`, widened to every cascade dir. 1 commit |
| `cross_cascade.py` | 133 | "Same-file droplet pairs that no single cascade can see." | `SKILL.md`, `CASCADE_METHODOLOGY.md`, `HANDOFF.md` | **NONE** | 2026-09-08 | **FOLD** → `check_nodes.py` already owns the same-file overlap rule (within one dir); this is the same comparison at cross-directory scope. Documented, so a fold must keep the surface |
| `planner_behind_seal.py` | 53 | "Is any kind=plan node transitively ordered BEHIND the seal?" | none in-repo | **NONE** | 2026-09-14 | **FOLD** → one `check_nodes.py` rule living outside the checker; its own docstring: "check_nodes has no rule for it, so a GREEN tree can still carry it" |
| `verify_anchors.py` | 41 | "Re-derive every context_block anchor in a cascade against real bytes." | none in-repo | **NONE** | 2026-09-08 | **FOLD** → anchor comparison is already in `check_nodes.py` (26 `anchor_text` sites) and `reanchor.py` (12); this is the read-only third copy. 1 commit |
| `reanchor.py` | 254 | "Re-derive a record's context_block line numbers from their own anchor_text." | none in-repo; executes `node.py` and `check_nodes.py` | **NONE** | 2026-09-10 | **UNKNOWN** — no caller, no test, but 6 commits (actively maintained), so not a one-off. Cannot determine whether the orchestrator still runs it |
| `recut.py` | 61 | "Fork a blocked droplet to a successor with a corrected `paths`, copying its contract verbatim." | none in-repo | **NONE** | 2026-09-09 | **UNKNOWN** — 1 commit, generic tool, writes the successor record DIRECTLY (`dst.write_text`) rather than through `node.py` |
| `mint_seal.py` | 98 | "Mint the cascade's single seal, ordered behind EVERY plan-QA twin." | none in-repo; executes `node.py`, `check_nodes.py`, names `brief.py` | **NONE** | 2026-09-14 | **UNKNOWN** — no caller, no test, 3 commits; the seal is required of every cascade so a hand caller is likely |
| `sol_audit.py` | 154 | "Tool-call audit for a `codex exec --json` capture." | none in-repo; executes `node.py` | **NONE** | 2026-09-08 | **UNKNOWN** — 2 commits; HYLLA §5 makes its job mandatory, but nothing in the repo invokes it |
| `evidence_orphans.py` | 79 | "Which docs/evidence files is nothing pointing at?" | none in-repo | **NONE** | 2026-09-08 | **UNKNOWN** — 1 commit, generic report, deletes nothing |
| `fix_tree.py` | 56 | "Repair two structural defects in the freshly-minted cascade 40 tree." | none in-repo | **NONE** | 2026-09-08 | **ONE-OFF** — docstring names a single finished tree; 1 commit; `sys.argv[1]` is a dir, `argv[2]` a seal id |

Non-`.py` siblings in the same directory, noted for completeness (not classified): `SKILL.md`,
`gate.sh` (4.9K), `run_sol.sh` (1.1K, executed by `advance.py --emit` and `supervise.launch_codex`).

## 2. Per-file table — `.claude/hooks/`

| path | LOC | purpose | executed by | test | last commit | class |
|---|---|---|---|---|---|---|
| `subagent_gate.py` | 2603 | "PreToolUse gate: subagents get READ-ONLY git." | `.claude/settings.json` PreToolUse; `HYLLA.md`, `FORMAT.md`, `SKILL.md`; referenced by `supervise.py`, `rundir_gate.py`, `commit_fmt_guard.py`, `check_nodes.py`, `agent_record_reconcile.py` | `subagent_gate_test.py` (2695) — subprocess with JSON on stdin | 2026-09-15 | **CORE** |
| `agent_audit.py` | 714 | "subagent tool-call audit hook (TOON output)." | `.claude/settings.json` (PostToolUse `Agent`, SubagentStop); all 14 `cas_*.md` personas; `agent_record.py`, `agent_record_reconcile.py`; `HYLLA.md`, `CASCADE_METHODOLOGY.md` | `agent_audit_test.py` (333) — `importlib` + subprocess | 2026-09-08 | **CORE** |
| `cascade_records_guard.py` | 317 | "Run the cascade record checker at `git commit`, on the records being committed." | `.claude/settings.json` PreToolUse; imports `commit_fmt_guard._is_commit`; parent of `cascade_records_subagent_guard.py` | `cascade_records_guard_test.py` (171) — `import cascade_records_guard as guard` | 2026-09-06 | **CORE** |
| `cascade_records_subagent_guard.py` | 237 | "Run the cascade record checker when a subagent finishes, on the records it touched." | `.claude/settings.json` SubagentStop; imports from `cascade_records_guard` | `cascade_records_subagent_guard_test.py` (189) — `import … as guard` | 2026-09-11 | **CORE** |
| `commit_fmt_guard.py` | 213 | "Deny `git commit` while the tree is rustfmt-dirty." | `.claude/settings.json` PreToolUse; `cascade_records_guard.py` imports `_is_commit`; `HYLLA.md` | `commit_fmt_guard_test.py` (77) — `from commit_fmt_guard import _is_commit` | 2026-09-09 | **CORE** |
| `agent_record.py` | 222 | "Append-only per-subagent tool-call recorder." | `agent_record.sh` (wired at PreToolUse + PostToolUse in `settings.json`); `agent_record_reconcile.py` imports `ROOT`, `_agent_id`, `_safe` | **NONE** | 2026-08-07 | **CORE** (untested; on the hot path of every subagent tool call) |
| `agent_record_reconcile.py` | 174 | "End-of-agent reconciliation pass over `agent_record.py`'s per-call JSONL." | `.claude/settings.json` SubagentStop | **NONE** | 2026-08-07 | **CORE** (untested) |

---

## 3. Dependency graph (who imports whom)

Python `import` edges only — `subprocess` execution edges are listed separately below, because the
conversion target (argv + stdin CLI) cares about both.

```
IMPORT EDGES
  node.py              <- brief.py            (BUILD_PREAMBLE, LENS_PREAMBLE)
                       <- mint_twins.py       (LENS_PREAMBLE, twin_contract)
                       <- regen_twins.py      (BUILD_PREAMBLE, LENS_PREAMBLE as KINDS, twin_contract)
  advance.py           <- board.py            (import advance)
                       <- ready.py            (seals_passed)
                       <- supervise.py        (import advance)
  copies.py            <- supervise.py
  routing.py           <- supervise.py
  commit_fmt_guard.py  <- cascade_records_guard.py             (_is_commit)
  cascade_records_guard.py <- cascade_records_subagent_guard.py (several)
  agent_record.py      <- agent_record_reconcile.py            (ROOT, _agent_id, _safe)

  (tests) advance_test->advance | board_test->advance,board | copies_test->copies
          routing_test->routing | rundir_gate_test->rundir_gate | supervise_test->supervise
          commit_fmt_guard_test->commit_fmt_guard | cascade_records_guard_test->guard
          cascade_records_subagent_guard_test->guard

SUBPROCESS EDGES (all argv lists, no shell)
  node.py         <- amend, apply_repair, board, fix_tree, mint, mint_seal, mint_spec,
                     mint_twins, reanchor, regen_twins, sol_audit, sol_record
  check_nodes.py  <- cascade_records_guard, cascade_records_subagent_guard, cross_cascade,
                     mint_seal, reanchor
  mint_spec.py    <- apply_repair.py
  brief.py        <- advance.py, supervise.py
  run_sol.sh      <- advance.py (--emit), supervise.py (launch_codex)
  claude -p       <- supervise.py (launch_claude / claude_argv)
  agent_record.py <- agent_record.sh (shell case-match on stdin, then exec)

NO INBOUND EDGE OF ANY KIND
  census.py, evidence_orphans.py, planner_behind_seal.py, verify_anchors.py,
  recut.py, fix_tree.py, mint.py, amend.py, sol_audit.py, reanchor.py, mint_seal.py, board.py
  (board.py is developer-started by design; the rest are hand-invoked or dead — UNKNOWN)
```

`node.py` is the single sink: 12 scripts shell out to it and 3 import constants from it.
`check_nodes.py` is the second sink with 5 subprocess callers. `supervise.py` is the only fan-out
root (imports 3 modules, executes 3 more plus two external CLIs).

## 4. Duplicated logic — exact symbols and files

**(a) Repo-root resolution — 7 spellings, no shared helper.**

| file:line | expression |
|---|---|
| `advance.py:32` | `REPO = os.path.dirname(os.path.dirname(os.path.dirname(SKILL)))` |
| `supervise.py:38` | same three-`dirname` form |
| `board.py:35` | same three-`dirname` form |
| `copies.py:40` | same three-`dirname` form |
| `rundir_gate.py:30` | `os.path.dirname` ×4 over `os.path.abspath(__file__)` |
| `check_nodes.py:939` | `REPO = pathlib.Path(__file__).resolve().parents[3]` |
| `evidence_orphans.py:19` | `REPO = pathlib.Path(".").resolve()` — **cwd-dependent, unlike all others** |
| `node.py:696` | `def _repo_root(p)` — a real function, used by nobody else |
| `run_sol.sh:8` | `REPO=/Users/evanschultz/Developer/hylla/hylla/main` — **hardcoded absolute path** |

Also: `apply_repair.py:223` executes `mint_spec.py` by the RELATIVE path
`".claude/skills/cascade/mint_spec.py"`, so it only works from the repo root, while every sibling
derives its target from `__file__`.

**(b) Record loading — one real function plus 12 inline re-implementations.**

- `node.py:212 def load(d, nid)` → `(path, json.loads(f.read_text()))` — the canonical one.
- `advance.py:40 def load(d)` — whole-directory dict, different signature, same name.
- `cross_cascade.py:47 def load(root, only)` — third `load`, third signature.
- `mint.py:57 def records(src, amending=False)` — fourth loader, markdown-or-JSON.
- Inline `json.loads(f.read_text())` with no helper at: `check_nodes.py:94`, `mint_twins.py:43`,
  `mint_seal.py:47`, `fix_tree.py:30`, `verify_anchors.py:16`, `planner_behind_seal.py:21`,
  `apply_repair.py:204`, `node.py:478/796/845/1314`, `cross_cascade.py:38/56`, plus `census.py`,
  `ready.py`, `reconcile.py`.

**(c) Terminal-status / blockers-complete predicate — 4 independent copies.**

| file:line | form |
|---|---|
| `advance.py:157 def classify` + `:166,:222,:234,:268,:329` | `recs.get(b,{}).get("status") != "complete"`, with `discharged` and `superseded_by` handling |
| `ready.py:42-44` | `n.get("status") in ("complete","failed","blocked")` then `all(... == "complete")` |
| `census.py:37-43` | `n.get("status") in ("complete","failed")` then `all(... == "complete")` — **different terminal set from `ready.py`** |
| `reconcile.py:26,93` | `TERMINAL = ("complete","failed")` |

`ready.py` treats `blocked` as terminal; `census.py` and `reconcile.py` do not. Only `advance.py`
accounts for `discharged` and `superseded_by`. These three answer the same question with three
different answers.

**(d) Seal gating.** `advance.py:146 def seals_passed(recs)` is the only implementation — `ready.py`
imports it (`ready.py:15`) but then re-derives the live-seal list itself at `ready.py:33`.
`census.py` has no seal concept at all, so its READY set includes droplets DL-212 forbids.

**(e) `anchor_text` verification — 3 copies.** `check_nodes.py` (26 `anchor_text` sites, incl.
`_anchor_text_unusable` at :1181), `reanchor.py` (12 sites; re-derives AND writes the fix),
`verify_anchors.py` (2 sites; read-only report of the same comparison).

**(f) Same-file collision detection — 2 scopes, 2 implementations.** `check_nodes.py:731-836`
(within one cascade directory, with ancestor/descendant and terminal-status exclusions) and
`cross_cascade.py` (across directories, with none of those exclusions).

**(g) Minting a planner field set through `node.py` — 3 copies.** `mint.py`, `mint_spec.py`,
`amend.py`. All three build `node.py` argv lists, all three route structured fields through temp
JSON files, all three own their own `REPEATED` / flag maps. `apply_repair.py` is a fourth partial
copy that delegates the create half to `mint_spec.py` but builds `set`/`sizing` argv itself.

**(h) Twin contract — correctly shared, listed as the counter-example.** `node.py:1214+` owns
`BUILD_PREAMBLE`, `LENS_PREAMBLE` and `twin_contract`; `mint_twins.py`, `regen_twins.py` and
`brief.py` IMPORT them rather than copying, with a comment at `node.py:1215-1219` explaining why.
This is the shape the other seven duplications do not have.

## 5. Shell-string composition sites (for the argv+stdin conversion)

**`shell=True` appears exactly once in the whole tree, in a test:** `node_test.py:912`
(`subprocess.run(cmd, shell=True, cwd=str(REPO))`). No `os.system`, no `os.popen`, no
`subprocess.getoutput` anywhere.

Every production Python → Python call is already an argv list. The remaining shell-string surfaces:

| site | what is composed | note |
|---|---|---|
| `run_sol.sh:16` | `codex exec … --json "$(cat "$3")"` | **The brief is `cat`-substituted into argv by the shell.** This is the one place a brief's bytes traverse a shell. Word-splitting is suppressed by the quotes, but the whole brief becomes one `argv` element via command substitution, and the file must exist and be readable at that instant. Both `advance.py:465` and `supervise.py:361` reach `codex` only through this script. |
| `run_sol.sh:19` | `errs=$(rg -c '"type":"(error\|turn.failed)"' "$4.jsonl" \|\| echo 0)` | `\|\| echo 0` masks a non-zero `rg` exit, so an unreadable capture reports `error_events=0`. |
| `agent_record.sh:4` | `printf "%s" "$P" \| exec python3 -S -B "$(dirname "$0")/agent_record.py"` | Hook payload passed on **stdin** (good), but the interpreter path is composed by `$(dirname "$0")`. |
| `supervise.py:605` | `["claude","-p",prompt,"--model",…]` | argv list; the whole prompt is one element. Not a shell string, but it is a multi-kilobyte argv element — the natural stdin candidate. |
| `advance.py:454-455` | `[sys.executable,"-B",brief.py] + brief.split()[1:]` | **`brief` is a command STRING that is `.split()` on whitespace to make argv.** Any brief argument containing a space is mis-split here. This is the closest thing to string-composed argv in the Python tree. |
| `advance.py:465` | `subprocess.Popen([runner, mdl, effort, bf, …])` | argv list into `run_sol.sh`, which then composes the shell line above. |
| `apply_repair.py:223` | `["python3","-B",".claude/skills/cascade/mint_spec.py",…]` | argv list, but a **relative** script path — cwd-dependent. |
| `fix_tree.py:22`, `mint*.py`, `amend.py`, `regen_twins.py`, `reanchor.py`, `sol_record.py`, `board.py:93,149` | `["python3"\|sys.executable,"-B",NODE,*argv]` | all argv lists, `NODE` derived from `__file__` |

Note the inconsistency to resolve during conversion: `board.py`, `apply_repair.py`, `advance.py`,
`check_nodes_test.py`, `node_guard_test.py`, `sol_record_test.py` use `sys.executable`;
`fix_tree.py`, `mint_twins.py`, `apply_repair.py:223` and `mint_twins_test.py` hardcode `"python3"`.

## 6. Files written only to carry text into another tool

Every one of these exists because `node.py` refuses inline values containing backticks (a shell-era
guard), so callers spill to disk and pass a path.

| writer | what it writes | consumed as |
|---|---|---|
| `mint.py:85-86` (`_tmp`) | `mkstemp` + `json.dumps(obj)` | `--acceptance-file` (`mint.py:131`), and the other `--*-file` routes |
| `mint_spec.py:50` | `NamedTemporaryFile(".json", delete=False)` | `--acceptance-file` (`mint_spec.py:62`) |
| `apply_repair.py:220` | `NamedTemporaryFile(".json")` holding the whole spec | argv to `mint_spec.py:223` |
| `apply_repair.py:271`, `:313` | two more `NamedTemporaryFile(".json")` | `node.py` `--*-file` flags |
| `regen_twins.py:93-94` | `f.write_text(clause)` per acceptance clause | `--value-file` — **one file per clause** |
| `reanchor.py:239` | `NamedTemporaryFile(".json")` | `node.py` `--values-json` / `--*-file` |
| `sol_record.py:120,127` | `<jsonl>.verdict.txt` beside the capture | `--evidence-file` (`sol_record.py:121`). Docstring at `:112-119` states the guard is "protecting against a hazard this path does not have" |
| `board.py:147-150` | comment body written to a file | `--body-file` |
| `advance.py:453,461-462` | `$CASCADE_SCRATCH/adv_<nid>.txt` = rendered brief + an appended orchestrator note | argv to `run_sol.sh`, which `cat`s it back into `codex` argv |
| `supervise.py:293` | evidence file | `--evidence-file` |
| `supervise.py` (brief path `bp`) | rendered brief on disk | `launch_codex(brief_path)` → `run_sol.sh` `$(cat …)`; and `launch_claude` reads it back at `:591-592` into an argv element |
| `agent_audit.py:544` | `agent-<id>.toon` | read by the orchestrator, not piped — **not** a carrier file |

`supervise.py:591-592` is the clearest round trip: the brief is written to a file, then read back
into memory, then passed as an argv element. Nothing between the two steps needs the file.

## 7. Totals

| metric | value |
|---|---|
| `.py` files | **52** (cascade 40 = 28 tools + 12 tests; hooks 12 = 7 tools + 5 tests) |
| total LOC | **26,064** |
| — cascade tools | 10,496 |
| — cascade tests | 7,623 |
| — hook tools | 4,480 |
| — hook tests | 3,465 |
| tool files with a `*_test.py` | 16 of 35 (46%) |
| tool files with **no** test | 19 — `brief`, `regen_twins`, `reconcile`, `mint`, `mint_spec`, `mint_seal`, `amend`, `ready`, `census`, `cross_cascade`, `planner_behind_seal`, `verify_anchors`, `reanchor`, `recut`, `sol_audit`, `evidence_orphans`, `fix_tree`, `agent_record`, `agent_record_reconcile` |

| classification | count | files |
|---|---|---|
| **CORE** | 22 | node, check_nodes, supervise, advance, rundir_gate, brief, routing, copies, board, apply_repair, sol_record, mint_twins, regen_twins, reconcile, mint_spec (cascade 15) + subagent_gate, agent_audit, cascade_records_guard, cascade_records_subagent_guard, commit_fmt_guard, agent_record, agent_record_reconcile (hooks 7) |
| **FOLD** | 8 | mint, amend, ready, census, cross_cascade, planner_behind_seal, verify_anchors — and `mint_spec` is the fold TARGET for `mint`/`amend` rather than a fold source. Counted here: mint, amend, ready, census, cross_cascade, planner_behind_seal, verify_anchors = **7** |
| **ONE-OFF** | 1 | fix_tree |
| **UNKNOWN** | 5 | reanchor, recut, mint_seal, sol_audit, evidence_orphans |
| tests (unclassified) | 17 | the `*_test.py` files |

Reconciliation: 22 CORE + 7 FOLD + 1 ONE-OFF + 5 UNKNOWN = 35 tool files; 35 + 17 tests = 52.

## 8. What could not be determined

- Whether the orchestrator currently hand-runs `mint.py`, `mint_seal.py`, `amend.py`, `recut.py`,
  `reanchor.py`, `sol_audit.py`, `evidence_orphans.py`, `census.py`, `verify_anchors.py` or
  `planner_behind_seal.py`. Session transcripts under `.claude/agent-records/` would answer it, but
  a past invocation is not current wiring, so the answer would be a different claim.
- Whether `gate.sh` (4.9K, cascade dir) is the §2.1 gate recipe or a variant — out of scope, no
  `.py`, not read.
- Whether any script is reached from outside this repository (a shell alias, the developer's own
  scripts). Not observable here.
