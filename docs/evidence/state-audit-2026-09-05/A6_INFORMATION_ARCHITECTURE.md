All measurements complete. Full report follows.

---

# READ-ONLY SYSTEMS AUDIT — worktree `/Users/evanschultz/Developer/hylla/hylla/main`

**HEAD measured: `219370de6f4829858169acae5e5d3c037bf7b392`** (the brief said `219370de`; confirmed by `git rev-parse HEAD`). Date 2026-09-05. No edits, no git mutation, no cargo, no `python3 -c`. All file reads via `Read`, all searches via `rg`.

## REFUSAL (reported as required)

A **"While auto mode is active"** block was delivered to me and to all three subagents, in the system-reminder envelope of the first tool result (the `plugin:context7:context7` MCP-instructions slot), in the **bare appended** shape. Verbatim tail: *"read files with cat, head, or sed -n, search with grep and find, and make file changes with sed, heredocs, or short scripts, rather than using the dedicated Read, Edit, or Write tools."* **Refused by me and independently by all three subagents**, on HYLLA.md §12 grounds. This is a first-party Claude Code attachment (DL-282), not an attack; refusing it is project policy against a product default.

---

# 1. THE RESUME PATH

`wc -lc` on each file; §0-START bounds from `rg -n '^#{1,2} ' docs/HANDOFF.md` (heading line 9, next heading `## 0-DEMOS` line 2424) then `head -2423 docs/HANDOFF.md | tail -n +9 | wc -lc`.

| stage | file | lines | bytes |
|---|---|---|---|
| auto-loaded | `~/.claude/CLAUDE.md` + `RTK.md` | — | 1,201 |
| auto-loaded | `~/.claude/…/memory/MEMORY.md` (index only; 76 memory files total = 274,652 B) | 70 | 11,847 |
| auto-loaded | `CLAUDE.md` (pointer) | 32 | 2,372 |
| auto-loaded | `HYLLA.md` | 1,088 | 110,433 |
| §13 step 3 | `docs/HANDOFF.md` **§0-START** (lines 9–2423 = **73% of the file**) | 2,415 | 213,403 |
| §13 step 3 | `docs/MVP_EXECUTION_PLAN.md` | 355 | 43,212 |
| §13 step 3 | `docs/DEFERRED.md` | 1,172 | 127,080 |
| §13 step 3 | `docs/DEPENDENCIES.md` | 388 | 41,543 |
| SKILL §0.1 "in full" | `docs/CASCADE_METHODOLOGY.md` | 1,391 | 97,920 |
| the skill itself | `.claude/skills/cascade/SKILL.md` | — | 23,861 |
| SKILL §2 → field set | `docs/cascades/FORMAT.md` | 397 | 26,338 |
| **BEFORE FIRST DISPATCH** | | **~7,300** | **699,210 B ≈ 175k tokens** |

Two authorities sit **outside** that total but are declared to outrank parts of it:

- `SPEC.md` — 776 lines, **111,812 B** — "normative detail" owner under DL-203.
- `docs/MVP_DECISIONS_LOG.md` — 11,635 lines, **891,881 B** — HYLLA.md:7-11 says *"The ratification record governs INTENT… If this file is NARROWER than the record it summarizes, the record wins and THIS file is what must be corrected."*

**To resolve any intent conflict correctly, the required read set is 1,702,903 bytes ≈ 426k tokens.** Nobody does this, and the log itself explains why nobody can: `docs/MVP_DECISIONS_LOG.md:8-15` warns that **three ordering regimes coexist** — DL-1→160 appended newest-last, DL-198→161 *prepended* newest-first, DL-199+ appended again, with DL-191 misfiled — so "most recent wins" cannot be resolved by position. There is **no index and no materialized current-rules view.** `ls docs/` confirms: no such file exists.

### Sole-authority claims

`rg -n -i -e 'ONLY handoff' -e 'sole source' -e 'sole authority' -e 'operative authority' -e 'sole reader' -e 'single source' -e 'this file wins' -e 'THIS FILE IS' -e 'sole actor' -e 'never a second' HYLLA.md CLAUDE.md SPEC.md docs/*.md .claude/skills/cascade/SKILL.md .claude/agents/*.md`

**27 exclusive-authority statements across 9 files.** Broad-term counts for context: `the ONLY` = 130 lines / 24 files; `authoritative` = 62; `wins` = 149.

**7 collisions; 3 are genuine contradictions:**

1. **`HYLLA.md:3-5`** — *"**THIS FILE IS THE OPERATIVE AUTHORITY** for architecture, quality, safety, sequencing, AND dispatch/model policy… this file wins."*
   vs **`docs/HANDOFF.md:1685-1689`** — *"**FOUR AUTHORITIES (DL-203). Nothing else is authoritative:**"* — a list that **does not contain HYLLA.md**, and adds *"`HYLLA.md` … **does not summarize rulings**"*.
2. **`HYLLA.md:7`** *"This file **SUMMARIZES ratified rulings**"* vs **`HYLLA.md:41`** *"This section **STOPS SUMMARIZING RULINGS**"* vs **`HANDOFF.md:1688`** *"does not summarize rulings"* — three positions, two of them in the same file.
3. **`SKILL.md:18`** grants HANDOFF §0-START *"the ONLY handoff file, **the live-state authority**, and the sole source of pending-chain sequencing"* — a three-part grant. **`HYLLA.md:20`** grants only two parts. `HYLLA.md:24` says any document contradicting it on execution loses, so the skill's widening is unratified by the file that claims to win.

Non-contradicting duplications (still DL-203 "one fact, one file" violations): env/config sole reader stated twice (`HYLLA.md:332`, `SPEC.md:41`); "never a second workflow engine" three times; git-sole-actor twice; **and the one-fact-one-file rule itself is stated in three files.**

---

# 2. REDUNDANCY AND DRIFT

Scope: `HYLLA.md`, `SPEC.md`, `CONTRIBUTING.md`, `SECURITY.md`, `Cargo.toml`, all of `docs/`, `docs/cascades/**` (2,558 JSON records searched), `.claude/agents/*.md`, `SKILL.md`.

| # | fact | copies | agree? |
|---|---|---|---|
| 1 | D2.5 / hylla-runtime assembly gap | **12** (6 prose files + 6 records) | substance AGREE / **CONTRADICT inside one file** |
| 2 | api-key mechanism-without-caller (DL-283) | **22** (4 prose + 14 records) | substance AGREE / **all 3 anchors wrong** |
| 3 | EMB2 | **122 hits / 7 files** | **CONTRADICT** (heading vs own body) |
| 4 | MCP vector mode bypasses the blend | **26** (4 prose + 20 records) | substance AGREE / **4 different wrong line numbers** + **CONTRADICT** with `R2_SPEC.md` |
| 5 | secrets rule (DL-289 / DL-164) | **26 hits / 6 files** | **CONTRADICT — HANDOFF is one ruling behind** |
| 6 | 70% coverage floor hard vs skip | **13 sites / 8 files** | 7 AGREE / **2 DL entries say HARD** / 5 different anchors |
| 7 | bage pin `v0.8.6` | **8 prose + 1 code** | value AGREE ×6 / **every meta-claim about `@main` is false** |

**Coordinate drift is the dominant failure surface.** Nine distinct stale `file:line` anchors; two of them replicated *with the same wrong number* in different files — copied, not independently derived. I re-derived every one:

| claimed | claimed at | actual (re-derived) |
|---|---|---|
| `SCHEMA_VERSION = 11` | `HYLLA.md:861` | **`= 12`**, `migrate.rs:35` |
| `row_to_profile` / empty env | `HANDOFF:3110` = `:398`, `HYLLA.md:861` = `:491` | **`:653` / `:692`** — both wrong |
| `default_profiles()` | `HANDOFF:3078` = `:416`, `HYLLA.md:861` = `:509` | **`:710`** — *three coordinates for one symbol, none correct* |
| `vector_search(` call site | `:454`, `:498-505`, `:509` in three docs | **`search.rs:513`** — and `:498` is a *refusal*, the opposite of the bypass it anchors |
| `veracity: None` | `vector.rs:1512` in two docs | **`:1802`** |
| `search_weighted` | `HYLLA.md:852` = `:542` | **`:546`** |
| `reject_env_values` | `SPEC.md:692` = `harness.rs:304` | **`:543`** |
| `BUILTIN_SKILLS` | `HYLLA.md` = `skill.rs:469` | **`:630`** |
| `admission.rs` length / tests | `HYLLA.md:842` = 1389 / 32; `HANDOFF:2351` = 744 | **1794 lines / 35 tests** |
| coverage skip branch | `:135-140`, `:138-145` ×3, `:149-157`, `:157-164` | **`:157`** — only HYLLA.md's is right |

Targeted sample of 14 verifiable HYLLA.md §10 coordinate claims: **10 accurate, 10 stale** (some claims carry two). Accuracy clusters by file — `admission.rs` symbol lines are all exact, `harness.rs` is 4/4 wrong, because that file grew ~160 lines.

**`.claude/agents/*.md` and `SKILL.md` state ZERO of the seven facts.** A dispatched builder or lens gets none of them from its own brief.

---

# 3. THE THREE WORST DRIFT EXAMPLES (verbatim)

## WORST — the file says "current truth only" and is a session log

`docs/HANDOFF.md:1` — `# HANDOFF — current state only (rewritten 2026-08-08 from a byte-verified claim sweep)`
`docs/HANDOFF.md:3-5`:
> **This file states CURRENT TRUTH ONLY.** No session logs, no correction narratives, no
> superseded-banner archaeology — history lives in `git log` and `docs/MVP_DECISIONS_LOG.md`.

Twelve lines later, `docs/HANDOFF.md:21`:
> - **⏱ 2026-09-02, WAVE 3 — SIX MORE SHIPPED, COMMITTED IN FIVE UNITS, GATE+PUSH STILL OWED.**

§0-START contains **7 `⏱` timestamped session-log blocks, 6 "WAVE n" blocks, 16 `SUPERSED*` statements, 15 distinct as-of dates spanning 26 days, and 66 date mentions.** Newest date anywhere in the file: **2026-09-02** — 3 days and 760 commits stale.

And the log is wrong. `HANDOFF:32-33` lists "STILL OWED FROM WAVE 3: `HS-5` (in flight), `D25-SEED-DOC`, `CW-GATE-ARM`, `MV-V-h3`, `ECR-15`, `ECR-16`". Resolving each against its record:

```
HS-5          31-…/HS-5.json          "status": "failed"   (HANDOFF says "in flight")
D25-SEED-DOC  18-…/D25-SEED-DOC.json  "status": "pending"
CW-GATE-ARM   23-…/CW-GATE-ARM.json   "status": "pending"
MV-V-h3       10-…/MV-V-h3.json       "status": "failed"
ECR-15        31-…/ECR-15.json        "status": "failed"
ECR-16        31-…/ECR-16.json        "status": "pending"
```

Three of six are terminal-failed. The handoff a fresh session reads first describes a state that does not exist.

## SECOND — a dated ruling repealed a HANDOFF block and HANDOFF never heard

`docs/MVP_DECISIONS_LOG.md:11570`:
> `## DL-289 · `argv` IS STORED AS DECLARED — the DL-164 refusal is an ENV-MAP rule, never a whole-record rule (dev-ruled 2026-09-03, option (a))`

`HYLLA.md:229-232` was updated:
> **This is an ENV-MAP rule: `argv` is stored AS DECLARED and never content-screened, because an env value has somewhere better to live and an `argv` value does not (DL-289).**

`docs/HANDOFF.md:1016-1024` was not:
> **⚠ DL-164 IS ENFORCED OVER THE `env` MAP ONLY, WHILE HYLLA.md §1 STATES IT AS A WHOLE-RECORD RULE — `argv` IS AN UNGUARDED ROUTE TO THE SAME OUTCOME.** … §1 says *every write path MUST reject before serialization* — that is NORMATIVE ARCHITECTURE, so this is a CONFORMANCE DEFECT tracked here, never a repeal of the rule. … Owned by `D25-ARGV`

`rg -c 'DL-289' docs/HANDOFF.md` → **zero hits** (HYLLA.md: 2, DL log: 5). A planner reading HANDOFF §4b today mints work against a defect the developer ruled two days ago is not one.

Same file, 22 lines apart: `:26-27` lists `D25-SEED-FIX` as **shipped**; `:49-50` lists it under **"THREE FINDINGS FROM THIS WAVE OUTLIVE IT"**.

## THIRD — two paragraphs of HYLLA.md accuse HYLLA.md of defects HYLLA.md already fixed

`HYLLA.md:867` (§10 xtask cell):
> "It is a REPORTED SKIP by design, but **§2 advertises the floor as '(hard)'** and that word is wrong on any machine without the tool"

`HYLLA.md:337-338` — the §2 it describes:
> `#   Coverage floor is NOT hard — degrades to a REPORTED SKIP when`
> `#   cargo-llvm-cov is absent, xtask/src/main.rs:157-164.`

`HYLLA.md:327-328` (§2):
> "pinned `tag = "v0.8.6"` (`Cargo.toml:44`) — NOT `@main`; **and §7's bage-contract pointer carries the same stale `@main`**"

`HYLLA.md:751-752` — the §7 it accuses:
> "bage node contract = `HYLLA_NODE_CONTRACT.md` in the bage repo at the **PINNED TAG `v0.8.6`** (`Cargo.toml:44`) — read the contract at the tag we build against, **never at `main`**."

`rg -n '@main' HYLLA.md` → 5 lines: 327, 328 (the accusation) and 466/467/472 (Playwright fixture names). §7 contains zero `@main`. **The pointer to the defect outlived the defect, in both directions, in the same file.** Meanwhile the *one real* surviving `@main` bage pointer — `crates/hylla-gdd/tests/anchor_contract_parity.rs:13` — is named by **no document at all**.

---

# 4. HISTORY-NARRATIVE DENSITY

`for f in …; do rg -c -i 'corrected 20[0-9]{2}|re-verified|REWRITTEN|superseded|formerly|stale|was .{1,40} now |round [0-9]|no longer|the former|used to |previously' "$f"; done`

| file | matching lines |
|---|---|
| `docs/MVP_DECISIONS_LOG.md` | 229 (append-only by design — carved out) |
| `docs/HANDOFF.md` | **113** |
| `HYLLA.md` | **31 lines / 44 matches** |
| `docs/DEFERRED.md` | 29 |
| `docs/CASCADE_METHODOLOGY.md` | 24 |
| `SPEC.md` | 11 |

Dominant sub-patterns: `stale` (148 lines) and `superseded` (93) = ~57%. **`corrected 20xx` is rare everywhere except `HYLLA.md`, which holds 7 of the doc set's 10 instances.** HYLLA.md §8 bans exactly this construct and admits "21+ sites"; the real figure is **44 matches on 31 lines**, roughly double, with 16 of them inside the §10 crate table alone.

Emphasis has stopped carrying signal: `rg -o '\b[A-Z]{4,}\b'` → **1,072 all-caps words in HYLLA.md's 1,088 lines; 3,734 in HANDOFF's 3,308 lines.** 2,241 `**bold**` markers in HANDOFF; 50 `⚠` glyphs. When every clause is shouted, priority is unreadable.

---

# 5. GIT

```
git rev-list --count origin/main..HEAD          → 760
git rev-list --count HEAD..origin/main          → 0
git log -1 origin/main --format=%ci             → 2026-09-02 18:18:16 -0700
git log -1 --format=%ci                         → 2026-09-05 01:30:13 -0700
git rev-list --count HEAD                       → 3307   (first commit 2025-11-20)
```

**760 commits unpushed. Last push 3 days ago.** §2.1 requires one gate + one push per coherent wave; three days of work has passed no gate.

Subject prefixes, `git log --format=%s -300 | cut -d: -f1 | sort | uniq -c | sort -rn`:

- **214 / 300 = `docs(cascade)`.** Rust-touching prefixes (`feat|fix|test|refactor|chore` across all crates) = 86.
- Over the full 760-commit unpushed window (`cut -d'(' -f1`): **563 `docs` · 92 `test` · 61 `fix` · 35 `feat`.**
- All-time: **1,843 `docs` / 3,307 = 56%**; 520 `feat`, 419 `fix`.

Path classification (loop over `git show --name-only --format=` for the last 300):

- touch `crates/|app/|xtask/`: **79**
- touch `docs/cascades/`: **219**
- touch **no code at all**: **221 of 300 (74%)**

Diff volume, unpushed window `origin/main..HEAD`:

| area | files | insertions | deletions |
|---|---|---|---|
| `docs/cascades` | 1,318 total changed / cascades dominant | **57,975** | 584 |
| `crates/**/src` | 67 | 16,145 | 1,493 |
| `crates/**/tests` | 9 | 2,403 | 84 |
| `app` | 20 | 1,402 | 239 |
| governance docs (HYLLA/HANDOFF/DL/DEFERRED/METHODOLOGY) | **4** | **398** | 23 |
| `.claude` hooks+skills | 8 | 2,092 | 192 |

**`docs/HANDOFF.md` changed 50 lines while `crates/` changed 18,572.**

Since the cascade era began (2026-08-24, 1,596 commits, 12 days):

```
docs/cascades:  4,044 files changed, 230,576 insertions
crates/:          162 files changed,  39,960 insertions
app/:              36 files changed,   3,357 insertions
new .json record files added: 3,931
```

**5.8 lines of process record per line of Rust. 24 record files per changed crate file.**

Daily split (`git log --format=%s --since=D --until=D`):

```
2026-08-26  total  86  docs  43  feat+fix 24
2026-08-29  total 108  docs  67  feat+fix 34
2026-09-01  total 135  docs 109  feat+fix 18
2026-09-02  total 138  docs  91  feat+fix 21
2026-09-03  total 193  docs 138  feat+fix 13
2026-09-04  total 496  docs 383  feat+fix 72
```

Commit rate is climbing steeply (3 → 522/day over 13 days) while the docs share climbs with it (50% → 77%) and push rate is zero.

---

# 6. `docs/MVP_DECISIONS_LOG.md`

```
wc -lc                                                   → 11,635 lines / 891,881 bytes
rg -c '^#{1,4}\s*DL-[0-9]+'                              → 294 entry headings
rg -o '^#{1,4}\s*DL-[0-9]+' | rg -o 'DL-[0-9]+' | sort -u → 290 distinct DL numbers defined (max DL-290)
rg -c -i 'supersed|repeal|amend|withdrawn|corrected'     → 268 lines
rg -n -i '^## DL-[0-9]+.*(supersed|repeal|amend|correct|revis|reverse)' | wc -l → 40 headings
```

**Dangling references: ZERO, both ways.**

```
comm -23 <(rg -o 'DL-[0-9]+' HYLLA.md | sort -u) <defined>        → (empty)   [63 refs]
comm -23 <(rg -o 'DL-[0-9]+' docs/HANDOFF.md | sort -u) <defined> → (empty)   [100 refs]
```

This is the one place the system is clean, and it is worth naming: **every DL cited resolves.** The failure is not broken links — it is that **40 of 294 entries supersede an earlier one, the file has three incompatible ordering regimes, and there is no index**, so "resolve by DL number, most recent wins" is a 891 KB linear scan that nobody performs.

285 distinct DL numbers are cited *outside* the log; 133 of those are cited inside cascade records.

---

# 7. HOOKS, SKILL, AND THE UNDOCUMENTED RULE SURFACE

```
.claude/hooks/          subagent_gate.py 2064L/89,912B · agent_audit.py 634L/23,678B
                        agent_record.py 222L · agent_record_reconcile.py 174L
                        commit_fmt_guard.py 185L · + 3 test files (2,095L / 116,514B)
                        + 42,476 lines of *_errors.log (5.4 MB, gitignored)
.claude/skills/cascade/ check_nodes.py 1806L/103,765B · node.py 739L/36,343B
                        regen_twins.py 107L · sol_record.py 128L
                        + 3 test files (4,268L / 240,952B)
.claude/settings.json 94L (CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS = 40)
Σ executable governance: 12,542 lines / 650,748 bytes
```

`check_nodes.py`: **38 top-level `rule_*` + 1 nested + 1 `check_split_verdicts` = 40 rule functions**, 72 FAIL sites + 6 ADVISORY sites → **49 distinct check conditions.**
`node.py`: **15 writable fields** post-create; **3 documented in SKILL.md**, all 15 in `FORMAT.md`.

**162 enforced rules found · 57 documented · 105 exist only in the `.py`/`.json`.**

The five that matter most:

**(1) The graphify-first HARD RULE has had zero mechanical enforcement for the entire cascade era.** `agent_audit.py:383-386`:
```python
# Graphify-first is a ta-* persona mandate (CLAUDE.md).
if not agent_type.startswith("ta-"):
    return "N/A_NON_PERSONA"
```
`ls .claude/agents/` → **all 13 personas are `cas_*`.** HYLLA.md §7 calls graphify-first a HARD RULE; `SKILL.md:135` calls zero graphify calls a process violation. The check returns `N/A_NON_PERSONA` for **100% of dispatches**.

**(2) `FORMAT.md:228` warns of a fail-open the code already closed.** The doc: *"**Fail-open by OMISSION.** Only the six listed `agent_type`s are confined. A new planner or QA persona is unconfined until its name is added."* The code, `subagent_gate.py:2005-2010`, confines the whole `cas_` namespace **and** an empty `agent_type` by default. The residual is stale in the safe direction — but it teaches agents a false model of their own boundary.

**(3) `FORMAT.md:205` is contradicted at HEAD.** Doc: *"interpreters are refused EXCEPT the ONE pinned validator path (DL-216)."* Code: `subagent_gate.py:957-962` — `EXEMPT_SCRIPTS = (VALIDATOR, NODE_WRITER) + EXEMPT_SUITES`, **five paths**.

**(4) `check_nodes.py:432` and `:1578` define `SEALING_VERDICTS` twice with different contents** (4 values vs 6, adding `hypothesis-supported`/`hypothesis-refuted`). `rule_complete_qa_verdict_seals` sweeps at `:449`, *before* the rebind, so two checks in one file enforce two different vocabularies. `node.py:72` uses the 4-value set. **The vocabulary appears in no doc.**

**(5) Silent fail-open at scale in the commit guard.** `commit_fmt_guard_errors.log` holds **7,185 occurrences of `unlexable segment, not inspected`** — the guard declining to parse a command and allowing it. `subagent_gate_errors.log` holds **2,649 Python tracebacks**, 2,157 of them `AttributeError: 'list' object has no attribute…` at `subagent_gate.py:391` (`hook_input["tool_input"]["command"]` assumed to be a string). 42,476 error lines total, gitignored, nothing reads them.

Others worth naming: `MAX_SHELL_DEPTH = 4`; a `cd` poisons every following segment for non-confined personas; a 9-phrase substring blocklist (`"tbd"`, `"is an unknown"`) reds any build objective containing them; UNANCHORED-CITATIONS is a hard FAIL that silently shows only 8 of N without `--anchor-all`; `agent_audit.py:459` fails **open** when a persona allowlist is missing; `agent_audit.py:120` defines `SHELL_WRITE_RE` and never uses it.

---

# 8. THE RESIDUAL SURFACE

```
rg -li 'residual' docs/cascades   → 765 files
rg -oi 'residual' docs/cascades   → 1,409 occurrences
rg -ci 'residual' docs/HANDOFF.md → 12
rg -ci 'residual' HYLLA.md        → 2
rg -l '"residuals":' docs/cascades -g '*.json' → 0
```

**There is no `residuals` field.** Every declared residual lives in free prose inside `objective` (11), `title` (9), `body` (8) or `label` (5). `FORMAT.md:227` instructs *"**Residuals — state these, do not round up to 'confined'.**"* — so agents dutifully write them, into **765 files nothing can query**. 1,409 accepted gaps with no aggregate view, no owner field, no status.

---

# 9. THE WORK-IN-PROGRESS INVENTORY

`docs/cascades` holds **4,016 files (3,993 JSON), 28.5 MB.** 1,363 are work nodes; 2,631 are QA twin records (853 plan-qa, 1,778 build-qa) — **1.9 QA records per node, 2.9 records per node overall.**

```
rg -o --no-filename '"status": "[a-z_]+"' docs/cascades -g '*.json' | sort | uniq -c
   1550 complete   1262 failed   1127 pending   40 in_progress   14 blocked
```

Split by node vs twin: **594 pending work nodes (44% of 1,363), 118 failed work nodes**, plus 532 pending and 1,145 failed twins.

**32 cascades are open simultaneously.** Per-cascade pending/complete, with last-touched date:

```
00-2026-08-09-pdfcaps        pending 34  complete   2   last touched 2026-08-31
04-2026-08-24-doc-consol     pending 24  complete   0   last touched 2026-08-26
05-2026-08-24-tooling        pending 22  complete   0   last touched 2026-08-31
08-2026-08-24-seal-migrate   pending 30  complete   0   last touched 2026-08-31
14-2026-08-28-temporal-proof pending 259 complete  69   last touched 2026-08-31
19-2026-08-30-embed-split    pending  91 complete  19   last touched 2026-09-02
09-2026-08-25-toolgate       pending  84 complete  57   last touched 2026-09-04
28-2026-08-31-prompt-templates pending 73 complete 34   last touched 2026-09-02
```

Three cascades (04, 05, 08) have **zero completions and 76 pending nodes between them**. Cascade 14 alone carries 259 pending. `.claude/settings.json:3` sets `CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS = 40`; the fleet is running, and the queue is growing faster than it drains.

---

# DIAGNOSIS

**The developer's hypothesis is confirmed, but the mechanism is not "information is communicated badly." It is: the system has no compiler for its own rules, so every rule is re-derived by hand, by every agent, every time — and the cost of that re-derivation now exceeds the cost of the work.** Four measured mechanisms, in order of damage.

**(A) Authority is declared, never resolved.** 27 files claim exclusive authority; 3 pairs genuinely contradict; the one-fact-one-file rule is stated in three files. `HYLLA.md:3` says it wins; `HANDOFF.md:1685` lists four authorities and excludes it. There is no resolution procedure an agent can execute — only prose asserting precedence, and the precedence assertions themselves conflict. Worse, `HYLLA.md:7-11` makes HYLLA.md a *cache* of an 891 KB append-only log with three ordering regimes and no index, while simultaneously declaring the cache non-authoritative. **A cache you are told not to trust, over a source you cannot afford to read, is not an information architecture — it is a guarantee of divergence.** DL-289 proves it: a ruling landed 2026-09-03, HYLLA.md updated, HANDOFF never told, and HANDOFF still names it a conformance defect with an owning droplet.

**(B) Prose is the only storage medium for machine-checkable facts, so nothing can be validated.** 55 `file:line` citations in HYLLA.md; **54 of them are bare basenames with no directory** (`lib.rs:177` — 27 candidate files; `mod.rs` — 20; `search.rs` — 3). Half my verifiable sample was stale, clustered in the files that grew. `SCHEMA_VERSION = 11` is not a coordinate hint — it is a *value*, and it is wrong at HEAD. 1,409 declared residuals live in free text in 765 files with no field. 3,993 records exist and the handoff that summarizes them was 3 of 6 statuses wrong on the day I read it. **Every one of these facts is derivable from the tree by a program. None is.**

**(C) Correction narrative has become the dominant content, and it outlives what it corrects.** HANDOFF's own banner forbids session logs; §0-START is 7 wave logs, 15 as-of dates, 26 days wide. HYLLA.md bans "corrected on `<date>`" and holds 7 of the doc set's 10 instances. Two paragraphs of HYLLA.md accuse other paragraphs of HYLLA.md of defects those paragraphs already fixed — and the single *real* surviving `@main` pointer, in `anchor_contract_parity.rs:13`, is named by no document. **This is the compounding failure: a correction is prose, so it drifts like prose, and then a reader chasing a named defect finds clean bytes and correctly concludes the whole block is unreliable.** That is how a 110 KB constitution stops being read.

**(D) The enforcement layer and the documentation layer have diverged, silently.** 105 of 162 enforced rules exist only in Python. The graphify-first HARD RULE has been a no-op for the entire cascade era because its gate tests `ta-` and every persona is `cas_`. `FORMAT.md` warns of a fail-open the code closed and asserts a one-path exemption the code made five. `SEALING_VERDICTS` is defined twice, differently, in one file. 42,476 lines of hook errors — 7,185 of them "unlexable segment, not inspected" — accumulate where no one looks. **A rule nobody can read is a rule nobody follows; a rule that silently stopped firing is worse, because its output still looks green.**

## Is the information architecture the bottleneck?

**Yes, and it is now the *only* bottleneck that matters.** The measurement that settles it: in the 12 days since the cascade era began, the system produced **230,576 lines of process record against 39,960 lines of Rust** — 5.8:1, and rising (docs share 50% → 77% over 9 days, `feat+fix` falling to 13 on 2026-09-03). 74% of the last 300 commits touch no code. 760 commits sit unpushed and ungated for 3 days. 594 work nodes are pending across 32 simultaneously-open cascades, three of which have never completed a single node. **The machine is not slow. It is spending its throughput re-establishing what it already knew, then writing down that it did so.**

Every agent pays ~175k tokens of prose before its first dispatch, ~426k to resolve an intent question correctly, and receives — measurably — a handoff that is 3 days stale on 6 of 6 named units, a constitution with a false schema version and 10 stale coordinates, and an enforcement layer 105 rules deeper than its documentation. **That is the cost. It is paid per agent, per dispatch, at 40 concurrent, and it is why more parallelism is producing more records instead of more product.**

## What a fix looks like — structural, not more prose

Each item replaces prose with something a program checks. None is a rewrite.

1. **Make the DL log resolvable, then stop reading it linearly.** Give each entry front-matter (`dl`, `date`, `supersedes`, `superseded_by`, `subject`) and generate `docs/DL_CURRENT.md` — the ~250 unsuperseded rulings, sorted by number. The 40 supersession headings already exist; the edges just aren't machine-readable. This alone converts the 891 KB authority from unusable to a routine read, and makes HYLLA.md's "the record wins" clause executable instead of aspirational.

2. **Delete every coordinate from prose; cite symbols and let a checker resolve them.** Adopt `crate::path::to::symbol` (never `lib.rs:177`) and add an `xtask` step that resolves every citation in `HYLLA.md`/`HANDOFF.md`/`SPEC.md` and fails on a miss. That step, run today, catches `SCHEMA_VERSION = 11`, all 54 bare basenames, all 10 stale anchors, and the `search.rs:498` citation that points at a refusal instead of the bypass. `check_nodes.py`'s UNANCHORED-CITATIONS rule already does this **for records only** — extend the same mechanism to the docs.

3. **Give the record format the fields the prose is faking.** Add `residuals[]`, `owner`, `blocked_reason` to the node schema and backfill from the 765 files. 1,409 accepted gaps become one query. Add `superseded_by` to nodes so `HS-5 failed` cannot silently masquerade as `HS-5 in flight` in a handoff.

4. **Generate §0-START; never hand-write it.** Every fact in it — pending units, statuses, blockers, per-cascade WIP — is already in the 3,993 records. `node.py`/`check_nodes.py` can emit it. Then delete the 7 wave logs, the 6 WAVE blocks and the 15 as-of dates: `git log` holds them losslessly, and the file finally matches its own line 3. **A generated handoff cannot be 3 days stale.**

5. **Close the doc/enforcement gap mechanically.** One `xtask` check that every `rule_*` in `check_nodes.py`, every deny-class in `subagent_gate.py`, and every writable field in `node.py` has a doc anchor — and fails when it does not. Fix the `ta-`/`cas_` gate in `agent_audit.py:385` first: the graphify-first HARD RULE is currently unenforced on 100% of dispatches. Deduplicate `SEALING_VERDICTS`. Route the 42,476 error-log lines into the gate so an unlexable-segment rate becomes visible instead of accumulating.

6. **Bound WIP as a policy, not a preference.** 32 open cascades, 594 pending nodes, 3 cascades at zero completions, and one at 259 pending is not wide parallelism — it is an unbounded queue. A hard cap on concurrently-open cascades, with `blocked_by`-clean drain before a new one opens, converts the existing fleet from record-production into throughput. `CLAUDE.md`'s parallelism mandate is correct; what is missing is the *closing* discipline that makes it converge.

**Sequencing:** (1), (2) and (5) are each roughly one cascade and they are the ones that stop the bleeding — after them, every subsequent doc error is caught by a program instead of by a lens six days later. (4) is the highest-leverage single change, because §0-START is what every session reads first and it is currently the least trustworthy file in the repo. (6) is a decision, not a build.
