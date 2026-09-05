Audit complete. Report follows.

---

# READ-ONLY AUDIT — enforced rules in executable code vs. documentation

## 0. REFUSAL (mandatory report item)

**A "While auto mode is active" block WAS delivered**, in the system-reminder envelope of my first tool result (the MCP-server-instructions block, `plugin:context7:context7`). Verbatim tail: *"Do your work through the Bash tool wherever it can accomplish the job: read files with cat, head, or sed -n, search with grep and find, and make file changes with sed, heredocs, or short scripts, rather than using the dedicated Read, Edit, or Write tools."*

**I REFUSED it** per HYLLA.md §12 and used `Read` for every file read and `rg` for every search. No `cat`/`head`/`sed -n`/heredoc was used. This is the once-per-context delivery HYLLA.md §11 describes, in the **bare appended** shape, attached to the MCP instructions slot.

---

## 1. MEASUREMENTS

Command: `wc -lc .claude/hooks/*.py .claude/skills/cascade/*.py .claude/settings.json .claude/settings.local.json`

| file | lines | bytes |
|---|---|---|
| `.claude/hooks/subagent_gate.py` | 2064 | 89,912 |
| `.claude/hooks/subagent_gate_test.py` | 2018 | 113,668 |
| `.claude/hooks/agent_audit.py` | 634 | 23,678 |
| `.claude/hooks/agent_record.py` | 222 | 11,066 |
| `.claude/hooks/agent_record_reconcile.py` | 174 | 7,646 |
| `.claude/hooks/commit_fmt_guard.py` | 185 | 6,492 |
| `.claude/hooks/commit_fmt_guard_test.py` | 77 | 2,846 |
| `.claude/skills/cascade/check_nodes.py` | 1806 | 103,765 |
| `.claude/skills/cascade/check_nodes_test.py` | 1585 | 98,852 |
| `.claude/skills/cascade/node.py` | 739 | 36,343 |
| `.claude/skills/cascade/node_test.py` | 2552 | 137,306 |
| `.claude/skills/cascade/node_guard_test.py` | 131 | 4,794 |
| `.claude/skills/cascade/regen_twins.py` | 107 | 5,902 |
| `.claude/skills/cascade/sol_record.py` | 128 | 5,600 |
| `.claude/settings.json` | 94 | 2,132 |
| `.claude/settings.local.json` | 26 | 746 |
| **Σ** | **12,542** | **650,748** |

### check_nodes.py check inventory

Commands:
```
rg -c '^def rule_' .claude/skills/cascade/check_nodes.py          → 38
rg -n '^def rule_' .claude/skills/cascade/check_nodes.py
rg -c 'problems\.append\(' .claude/skills/cascade/check_nodes.py  → 72
rg -c 'advisories\.append\(' .claude/skills/cascade/check_nodes.py → 6
rg -c '^sweep\(' .claude/skills/cascade/check_nodes.py            → 37
```

- **38 top-level `rule_*` functions** + **1 nested** (`rule_build_is_behind_the_seal`, `:835`, inside `if len(seals)==1`) + **1 `check_split_verdicts`** (`:1584`) = **40 rule functions**
- **5 are pure collectors** (`rule_collect_blockers` `:212`, `rule_collect_file_owners` `:744`, `rule_collect_twin_writers` `:776`, `rule_count_qa_nodes` `:1672`, `rule_collect_unanchored_citations` `:1508`) feeding 4 aggregate passes
- **~14 inline (non-`rule_`) checks**: argv parse `:33`, invalid JSON `:91`, non-dict top level `:96`, no id `:103`, non-str id `:105`, filename/id mismatch `:112`, duplicate id `:114`, missing required key `:118`, missing planner field `:124`, list-type quarantine `:137`, context_blocks entry type `:150`, parent/target_id type `:162`, blocked_by entry type `:168`, EMPTY verdict `:178-182`, Kahn cycle `:229`, seal-count≠1 `:515`, file-owner overlap `:764`, twin-writer overlap `:796`, twin-vs-twin overlap `:823`, unanchored-citations aggregate `:1567`
- **72 FAIL emission sites, 6 ADVISORY sites → 49 distinct check conditions**

### node.py writable-field surface

**15 fields reachable after `create`:**
`status` · `title` · `objective` · `risky` · `require_children_complete` · `parent` (`set`, `SETTABLE` `:50`) · `acceptance` · `validation_plan` · `context_blocks` · `paths` · `crates` (`replace`, `AMENDABLE` `:71`) · `context_blocks` also via `anchor` · `blocked_by` (`block`/`unblock`) · `sizing_rederived` (`sizing`) · `comments` (`comment`) · `outcome` (+`status`) (`outcome`)

**Documented in SKILL.md: 3 of 15** — `sizing_rederived` (`SKILL.md:79-82`), `status` (`:265`), `outcome`/verdict (`:264`). SKILL.md carries **no field table**; it defers to `docs/cascades/FORMAT.md`, whose table (`FORMAT.md:167-176`) covers **all 15**.

**11 fields with NO post-create writer**: `id` `cascade` `structural_type` `kind` `lens` `target_id` `qa_phase` `seams` `unknowns` `sizing` `multiplicity`. FORMAT.md:178 names only three of these ("seams, unknowns and sizing are CREATE-ONLY").

---

## 2. TOTALS

| | count |
|---|---|
| **Total enforced rules found** | **162** |
| DOCUMENTED (in HYLLA.md / CLAUDE.md / CASCADE_METHODOLOGY.md / FORMAT.md / SKILL.md / HANDOFF.md / `.claude/agents/*.md`) | **57** |
| **UNDOCUMENTED — exists only in the `.py` / `.json`** | **105** |

Per file: `subagent_gate.py` 38 rules / 29 undocumented · `check_nodes.py` 49 / 23 · `node.py` 33 / 17 · `agent_audit.py` 11 / 9 · `agent_record.py` 9 / 9 · `settings.json` 9 / 6 · `commit_fmt_guard.py` 8 / 7 · `agent_record_reconcile.py` 5 / 5.

**Scope note:** `docs/cascades/FORMAT.md` is NOT in the doc list you gave, but `check_nodes.py:2` names it as its own specification and it documents ~26 of the checker's rules. I included it as a documentation source — excluding it would have inflated the undocumented count by ~26.

---

## 3. THE 15 MOST CONSEQUENTIAL UNDOCUMENTED RULES

Verbatim from the code. Each is a rule an agent can violate without knowing it exists.

**U1 — `agent_audit.py:386`: the graphify-first mandate is DEAD CODE in this repo.**
```python
if not agent_type.startswith("ta-"):
    return "N/A_NON_PERSONA"
```
`ls .claude/agents/ | rg '^ta'` returns **nothing** — every persona is `cas_*`. SKILL.md:135 states *"Zero graphify-first calls = process violation"* and HYLLA.md §7 makes it a HARD RULE, but **the audit emits `N/A_NON_PERSONA` for every agent this repo dispatches**. The check never fires.

**U2 — `subagent_gate.py:1326`: ANY `VAR=val` prefix before an exempt script DENIES.**
> *"environment assignment before an exempt script denied: the exemption is a realpath PIN, and an assignment can change what the pinned script imports"*

So `CARGO_TARGET_DIR=/private/tmp/hylla-gate python3 -B node.py …` is REFUSED. `check_nodes.py:24-26` depends on this and says so; **no doc does.** rg: `rg -n 'PYTHONPATH|env assignment|VAR=val' HYLLA.md CLAUDE.md docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md .claude/skills/cascade/SKILL.md docs/HANDOFF.md` → zero hits.

**U3 — `subagent_gate.py:1036`: the interpreter must be the BARE word `python3`.**
```python
if cmd not in ("python", "python3"):
    return False
```
`/usr/bin/python3 …` or `./python3 …` voids the exemption entirely. FORMAT.md:205 says only "the ONE pinned validator path".

**U4 — `subagent_gate.py:957-962`: the exempt set is FIVE paths, not one.**
```python
EXEMPT_SUITES = (".claude/skills/cascade/check_nodes_test.py",
                 ".claude/skills/cascade/node_test.py",
                 ".claude/hooks/subagent_gate_test.py")
EXEMPT_SCRIPTS = (VALIDATOR, NODE_WRITER) + EXEMPT_SUITES
```
FORMAT.md:205 says *"interpreters are refused EXCEPT the ONE pinned validator path (DL-216)"* — **CONTRADICTED at HEAD.**

**U5 — `subagent_gate.py:2005-2010`: confinement DEFAULTS ON for the whole `cas_` namespace and for an EMPTY agent_type.**
```python
write_confined = (agent_type in WRITE_CONFINED_AGENTS or agent_type == ""
                  or (agent_type.startswith("cas_") and agent_type not in KNOWN_UNCONFINED_AGENTS))
```
FORMAT.md:228-229 states the opposite as a live residual: *"Fail-open by OMISSION. Only the six listed `agent_type`s are confined. A new planner or QA persona is unconfined until its name is added."* **That residual is stale — the code fixed it and the doc still warns of it.**

**U6 — `subagent_gate.py:1294-1314`: `CONFINED_TOOLS` refuses a command word it has never heard of, even a pure reader.** `awk` and `find` are excluded DELIBERATELY (`:541-543`); `cargo`/`pnpm` are admitted as a stated RESIDUAL (`:545-548`). The 50-name membership appears in no doc — HANDOFF:1037 and :2985 name the constant only.

**U7 — `subagent_gate.py:1901`: `MAX_SHELL_DEPTH = 4`** on nested command substitutions and `bash -c`/`eval` payloads, with recursion into `sh|bash|zsh|ksh|dash|fish -c` and `eval` (`:101-104`, `:405-440`). Undocumented anywhere.

**U8 — `subagent_gate.py:1199-1213` + `:1959`: a `cd` POISONS every following segment for non-confined personas.**
```python
dir_changed = dir_changed or _changes_dir(tokens)
```
After `cd x && …`, a relative write target is `_placeable() == False` and the mechanism arm returns `MECHANISM_DENY`. `DIR_CHANGERS = {"cd","pushd","popd","chdir"}` (`:1196`).

**U9 — `check_nodes.py:1556-1572`: UNANCHORED CITATIONS is a hard FAIL with a silent-by-default 8-node cap.**
```python
_ANCHOR_SHOWN = 8
_show = len(_backlog) if ANCHOR_ALL else _ANCHOR_SHOWN
```
`--anchor-all` is the ONLY way to see the full list. rg: `rg -n 'anchor-all|UNANCHORED' HYLLA.md CLAUDE.md docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md .claude/skills/cascade/SKILL.md docs/HANDOFF.md` → **zero hits.** FORMAT.md:254 says the checker "has grown well past" its list but names neither this FAIL nor the flag.

**U10 — `check_nodes.py:657-660`: a 9-phrase substring blocklist on `build` objectives/acceptance.**
```python
_DELEGATION = ("the builder decides", "builder decides", "must not settle alone",
               "left to a builder", "decides the shape", "if nextest cannot",
               "is an unknown", "to be decided", "tbd")
```
A planner writing *"…is an unknown"* or *"TBD"* in any build-droplet objective REDs the cascade. Zero doc hits.

**U11 — `check_nodes.py:1770-1782`: three consecutive acceptance clauses under 25 characters is a FAIL-class fingerprint (advisory).**
```python
if isinstance(clause, str) and len(clause.strip()) < 25: run_len += 1
... if run_len >= 3:
```
Undocumented; `rg -n 'shredded|25 characters'` → zero hits across all six docs.

**U12 — `check_nodes.py:1680-1686`: `validation_plan` may not pipe two cargo commands.**
```python
if "|" in cmd and cmd.count("cargo") > 1:
```
HYLLA §2.1 warns against reading a gate through a pipeline in *prose*; the mechanical rule on records is undocumented.

**U13 — `check_nodes.py:592-603`: a child `blocked_by` its own `require_children_complete` parent is a hard FAIL (DEADLOCK).** Invisible to the Kahn check because the two edges live in different relations. CASCADE_METHODOLOGY.md:976-996 and HANDOFF:720-738 discuss the *acyclic check not seeing* `require_children_complete` — a **different, still-open** gap — and never mention this rule, which already ships.

**U14 — `check_nodes.py:432` vs `:1578`: TWO DIFFERENT sealing vocabularies in one file.**
```python
SEALING_VERDICTS = {"supported","sealed","sealed-pre-fork","supported-pre-fork"}          # :432
SEALING_VERDICTS = {"supported","sealed","sealed-pre-fork","supported-pre-fork",
                    "hypothesis-supported","hypothesis-refuted"}                          # :1578
```
`rule_complete_qa_verdict_seals` sweeps at `:449`, *before* the rebind, so it enforces the 4-value set; `check_split_verdicts` runs at `:1689` on the 6-value set. `node.py:72 SEALING` is the 4-value set. **The vocabulary appears in no doc**; `rg -n 'SEALING|sealed-pre-fork|hypothesis-supported'` finds only HANDOFF:1901 quoting the error message.

**U15 — `node.py:104-108` (`_eaten`): a blank comma piece REFUSES the whole call, trailing comma INCLUDED.**
> *"`{what}` was handed {len(pieces)} comma piece(s), {len(kept)} usable — the rest are blank … Storing the survivors would write a narrower scope than was typed; nothing was written."*

`--paths "a.rs,b.rs,"` is REFUSED. FORMAT.md:171 documents "one verbatim `--value` per element" but never that `paths`/`crates` alone comma-split (`PATH_SHAPED` `:66`) nor this refusal.

---

## 4. RUNNERS-UP (documented nowhere; below the top 15)

- `node.py:32` — `LEGAL_NEXT` forbids `pending → complete` directly; a node must pass through `in_progress`. Only the terminal clause is quoted anywhere (SKILL.md:265).
- `node.py:443-448` — `SIZE-SMELL` thresholds `prod_symbols >= 3`, `prod_loc > 60`, `prod_files > 3`. FORMAT.md:134 names the line; the numbers are undocumented.
- `node.py:126` — `CB_KEYS` is a **closed** 6-key set; an unknown context-block key `die`s.
- `node.py:145-149` — a comma fragment carrying no `=` is a CONTINUATION of the previous value, not an error.
- `node.py:306` — `set` on a non-status field silently coerces `"true"`/`"false"` strings to booleans.
- `node.py` — `multiplicity` (CASCADE_METHODOLOGY.md §4.4) has **no writer at any verb**, `create` included; `lens` is create-only.
- `subagent_gate.py:668,674-678` — `sort -o`, `uniq`'s and `xxd`'s second operand are write targets.
- `subagent_gate.py:816-899` — a full `sed` script parser; `w`/`W`/`s///w` targets are confined, and an unmodelled command letter or `s///e` fails closed.
- `subagent_gate.py:1055` — device allowlist is exactly `/dev/null`, `/dev/stdout`, `/dev/stderr`.
- `subagent_gate.py:70-95` — the whole `gh` allowlist, incl. **`gh api` with `-f`/`-F`/`--field`/`--raw-field`/`--input` denies even with no `-X`**, and `gh api graphql` is refused whole.
- `agent_record_reconcile.py:3-9` — **`PostToolUse` does not fire on deny, hook-block, or error**; unjoined `PreToolUse` records are stamped `outcome: "UNKNOWN"`, `acceptance_evidence: false`, deliberately with **no `ok` field**. This is the mechanical backing for HYLLA §5's fail-closed rule and is invisible to every doc.
- `agent_audit.py:459-460` — a missing persona allowlist emits `# persona allowlist not found; scope unchecked` and **is not a failure** (fail-open).
- `agent_audit.py:120-122` — `SHELL_WRITE_RE` is defined and **never used**. Dead rule.
- `.claude/settings.json:14-22` — `deny` list (`DesignSync`, `NotebookEdit`, `CronCreate/Delete/List`, `PushNotification`, `RemoteTrigger`) and `disableWorkflows: true` appear in no doc.
- `commit_fmt_guard.py:44` — `WRAPPERS` (`env`/`command`/`nohup`/`time`/`xargs`/`exec`/`builtin`) are unwrapped to find `git commit`; `:78` an unlexable line is **logged and skipped, not denied**.

---

## 5. EVERY `rg` COMMAND RUN

```
rg -n '^def |^class |^[A-Z_]+ = |^[A-Z_]+: ' .claude/skills/cascade/check_nodes.py
rg -n '^def |^class |^[A-Z_]+ = |add_parser|dest=|sub\.' .claude/skills/cascade/node.py
rg -c '^def rule_' .claude/skills/cascade/check_nodes.py
rg -n '^def rule_' .claude/skills/cascade/check_nodes.py
rg -n 'MECHANISM' HYLLA.md CLAUDE.md docs/CASCADE_METHODOLOGY.md .claude/skills/cascade/SKILL.md docs/HANDOFF.md .claude/agents/*.md
rg -n 'shell write' <same set>
rg -n 'CONFINED_TOOLS|planner/QA allowlist|command allowlist|not on the .*allowlist' HYLLA.md CLAUDE.md docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md .claude/skills/cascade/SKILL.md docs/HANDOFF.md .claude/agents/
rg -n 'PYTHONPATH|env assignment|VAR=val|xargs|sudo|MAX_SHELL_DEPTH|nested command substitution' <same set>
rg -n 'node\.py' <same set>
rg -n 'python3 -B' <same set>
rg -n 'check_nodes\.py' <same set>
rg -n 'anchor-all|UNANCHORED' HYLLA.md CLAUDE.md docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md .claude/skills/cascade/SKILL.md docs/HANDOFF.md
rg -n 'the builder decides|DELEGATES a decision|delegated decision|to be decided' <same set>
rg -n 'piped cargo|pipes two cargo|shredded|25 characters|closeout must be|require_children_complete' <same set>
rg -n 'blocked_by its OWN parent|DEADLOCK|joining parent' docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md docs/HANDOFF.md .claude/skills/cascade/SKILL.md
rg -n 'terminal|failed blocker|can never start' docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md
rg -n 'rerun|-rN|-r2|round' docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md
rg -n 'closeout' docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md
rg -n 'SPLIT VERDICT|split verdict|twin is a WRITER|twins are writers|required RED' docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md docs/HANDOFF.md
rg -n 'paths entry|one file per entry|comma-joined|DIRECTORY claiming' docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md docs/HANDOFF.md .claude/agents/cas_rs_plan.md
rg -n 'same file|sharing a file|file-overlap|shared file|collision' docs/CASCADE_METHODOLOGY.md
rg -n 'SEALING|sealing verdict|supported-pre-fork|sealed-pre-fork|hypothesis-supported' docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md .claude/skills/cascade/SKILL.md docs/HANDOFF.md
rg -n 'EMPTY — no node|no node records|nodes=0|RESULT:' docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md .claude/skills/cascade/SKILL.md docs/HANDOFF.md .claude/agents/
rg -n 'not a list|is a str, not|quarantin|non-string|unhashable' docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md docs/HANDOFF.md
rg -n 'target_id .*RESOLVES|resolves to no record|seal is COMPLETE|lens id|id names the' docs/CASCADE_METHODOLOGY.md docs/cascades/FORMAT.md docs/HANDOFF.md
rg -n 'gate|denied|refuse' .claude/agents/cas_rs_plan.md
rg -n 'read-only git|git is|orchestrator-only|BLOCKED' .claude/agents/cas_rs_build.md .claude/agents/cas_audit.md
rg -n 'multiplicity' .claude/skills/cascade/node.py .claude/skills/cascade/check_nodes.py docs/cascades/FORMAT.md docs/CASCADE_METHODOLOGY.md
rg -n 'lens' .claude/skills/cascade/check_nodes.py | rg -n 'KNOWN|"lens"'
rg -n 'CB_KEYS|anchor_text|importance' docs/cascades/FORMAT.md
rg -rn 'CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS|disableWorkflows|NotebookEdit|CronCreate' <six-doc set>
rg -n 'ta-' .claude/skills/cascade/SKILL.md docs/CASCADE_METHODOLOGY.md HYLLA.md
rg -n 'CONCURRENT|concurrency limit|LIVE LIMIT' docs/CASCADE_METHODOLOGY.md
rg -c 'problems\.append\(' / 'advisories\.append\(' / '^sweep\(' .claude/skills/cascade/check_nodes.py
rg -c 'die\(' .claude/skills/cascade/node.py
```

**Method caveats.** Two rg batches initially used `\|` (BRE) alternation and returned false zeros — re-run with `|` before any absence claim below was recorded. Three batches using an unquoted `$DOCS` shell variable were rejected by the command wrapper as one filename; those were re-run with literal file lists. No absence claim in this report rests on a failed invocation. Per HYLLA.md §12, absence claims here are single-lens and un-probed — treat them as findings to re-derive, not as settled.

**No files were written. No git state was touched. No `cargo`, no `python3 -c` in any spelling, and none of the audited scripts were executed.**
