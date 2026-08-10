Run `/cascade`. **Read `docs/HANDOFF.md` §0-STOP first.** It is the current-state authority and it
is accurate as of 2026-08-09; treat every `file:line` in it as a hint to RE-DERIVE, not as fact.

## NO DEV RULING IS OWED. Start working immediately.

The two forks that blocked the last session are RULED and APPLIED:
- **DL-212 — THE SEAL.** No builder dispatches anywhere in a cascade until EVERY planner node has
  passed BOTH plan-QA twins. §5.5's whole-tree sweep IS the seal and is now unconditional at any
  depth. §5.3's descent gate survives for planning DEPTH only — **it no longer releases a build.**
- **DL-213 — TWINS ON EVERY DISPATCH.** §5.4's RISKY-only tier is REPEALED. Supersedes **DL-143's
  QA-placement half ONLY**; DL-143's measured SIZING is untouched and still governs §3. RISKY now
  buys an executed probe + a cross-family Sol lens ON TOP of the twins, not the twins themselves.

## FIRST TASK — the T0 revision pass

**T0 is PLANNED, VALIDATED (`check_nodes.py` GREEN, 22 nodes) and NOT SEALED.** Both plan-QA lenses
failed it: proof `not supported`, Sol `refuted (9)`. Under DL-212 **no builder may dispatch anywhere
in T0** until a revision clears the six items and BOTH lenses re-run green.

The six are in `docs/cascades/t0-eviction/cascade.json` `unknowns[]`, each byte-verified, summarized
in HANDOFF §0-STOP. Shape of the work: dispatch `cas_rs_plan` to revise the affected node records in
place (it may write only under `docs/cascades/` — hook-enforced), then re-author nothing (QA nodes
already exist), then re-run both lenses.

**Item 1 is BLOCKING and constitutional:** `T0-R2` offers a **kind-allowlist** arm; HYLLA.md §1
forbids compiled taxonomy. `T0-FORK`'s acceptance has ALREADY been hardened to require the eventual
ruling to show the arm is declaration-driven or supersede DL-196/197 by name — do not weaken it.

**Do NOT re-litigate the OR-EXTEND constraint.** Both lenses independently proved it SATISFIABLE:
`crates/hylla-test-support/src/contract.rs:5179-5216` enforces behavioural superset semantics, not
literal SQL, so a path-attributed additive selector keeps the locator-less `ext` row alive. **The
feared design deadlock is not real.**

**`T0-FORK` still gates descent to `T0-D1`/`T0-D2` and needs a DATED DEV RULING on FK-1/FK-2 — but
NOT YET.** `T0-R1`/`T0-R2` run first and produce the recommendation it rests on. Do not ask for that
ruling before the research nodes report.

## WHAT IS ALREADY TRUE — verify, do not redo

`git log --oneline 43c19931..HEAD` = 8 commits, tree clean, both cascades GREEN.

- **Cascade infrastructure: ALL FIVE items CLOSED.** Persona sync (9 of 13 files) · `SKILL.md`
  de-duplicated · DL-211's write gate BUILT and PROVEN LIVE · `seams[]` defined and enforced ·
  records persist per-transition (§12), closes are validation CHECKPOINTS.
- **The write gate is real, not a rule.** `.claude/hooks/subagent_gate.py` confines the six
  planner/QA `agent_type`s to `docs/cascades/`. Tests: `.claude/hooks/subagent_gate_test.py`,
  **40/40**. **ONE interpreter exemption:** `python3 -B .claude/skills/cascade/check_nodes.py <dir>`
  — `-c`, any other `.py`, a second `.py`, a NESTED COPY of the validator, and look-alike paths all
  DENY. Re-canaried live against the fixed code: GATE-LIVE (DL-216).
  **Residuals — do not round up to "confined":** fail-open BY OMISSION (a new persona is unconfined
  until added to `WRITE_CONFINED_AGENTS`) · shell-text parsing, NOT OS-enforced.
  **RE-CANARY AFTER ANY CHANGE TO THE GATE.** The first canary certified code that no longer exists,
  and the suite was **32/32 GREEN while two bypasses were live** — see below.
- **`check_nodes.py` now makes `complete` unclaimable without build-QA** (DL-213), negative-tested.
- **DL-214 AMENDS DL-208: the locator-less set is EIGHT, not seven** — `deps.Package.<ecosystem>`
  (`crates/hylla-deps/src/nav.rs:128`) was omitted. Consequence: `T0-P0`'s fixture has NO LOCKFILE,
  so that kind's control never goes red. **A lockfile arm is OWED.**

## THE LESSON THAT COST THE MOST, AND MUST NOT BE RE-LEARNED

**T0-F3 was FABRICATED DRIFT — a "correction" of something already correct.** It claimed
`HYLLA.md:556`'s citation `cmd/ingest.rs:176 next_committed_snapshot()` was stale with the "real
site" at `:337`. `:176` is the **CALL SITE**; `:337` is merely the definition; §10 documents that the
unix-timestamp default is gone, so the call site is the RIGHT anchor. **The proof lens asserted the
finding was real. Sol refuted it with bytes.** Had it executed, it would have written a fabricated
drift into the constitution.

Two operational rules follow, both already in the methodology (§11.3 / DL-200):
1. **A CORRECTION IS A NEW CLAIM.** Before "fixing" any citation, verify the ORIGINAL is actually
   wrong. A call site and a definition site are BOTH valid anchors — which one is right depends on
   what the sentence is documenting.
2. **Same-family review is not an independent lens.** An Opus second pass would most likely have
   re-confirmed the error. Sol owns falsification (DL-140) for exactly this reason.

**AND THE SECOND ONE, WHICH COST MORE: A GREEN SUITE CAN BE MEASURING NOTHING (DL-216).**
`subagent_gate_test.py` was **32/32 GREEN while two bypasses of the write boundary were live.**
Every escape case in it used a SPACED redirect (`> path`), and `shlex.split` does not separate
`>path`, so the attached form was never exercised — `cat x >crates/hylla-model/src/lib.rs` wrote
production Rust straight past the gate. The other bypass: the validator exemption matched by SUFFIX,
so a planner could write its own `check_nodes.py` under `docs/cascades/` (legal!) and execute it as
arbitrary code. **Both were found by adversarial QA of the orchestrator's own output, not by the
suite.**
**Operational rule:** a test suite that only exercises the shape the implementation already handles
measures the implementation against itself. When you add a guard, enumerate the INPUT FORMS the
guard must cover — not the ones your code happens to parse.

**THE THIRD: A SUPERSESSION'S SCOPE MUST BE CHECKED, NOT ASSERTED (DL-215).** DL-213 claimed to
supersede "DL-143's two findings"; DL-143 has THREE clauses, and DL-213 also attributed DL-152(d)'s
sizing band to DL-143. Both corrected in DL-215. **Naming what you supersede is required precisely
because it is checkable — so check it against the bytes of the entry you are superseding.** Cite the
budget as **"DL-143 as amended by DL-152(d)"**.

## RULES THAT ARE NOT NEGOTIABLE

- **Sol recipe, executed and verified at `codex-cli 0.147.0`** — full form in
  `.claude/skills/cascade/SKILL.md` §5. Two fatal interactions, both measured: **do NOT pass
  `-c mcp_servers.hylla_researcher.enabled=false`** with `--ignore-user-config --strict-config` (it
  mints a transport-less MCP table and codex hard-fails), and **`--skip-git-repo-check` is REQUIRED**
  (the ignored config holds `[projects]` trust). **A Sol run exiting 0 with an EMPTY jsonl is a
  FAILED run, never a PASS** — check `wc -l` and stderr. Never `--ignore-rules`.
- **Pin `CARGO_TARGET_DIR=/private/tmp/hylla-gate` in EVERY dispatch including Sol's.** Never
  `mktemp -d` (DL-167). Exactly TWO standing gate dirs.
- **NEVER `git add -A` while any agent is in flight.** A commit is an ACCEPTANCE.
- **Audit each delegate's tool-call stream as it returns**, from the `agent_audit` hook — never from
  the agent's own "Tools Used" prose. Byte-verify external findings BEFORE acting on them; two of
  today's high-value findings were correct and one was refuted by the opposing lens.
- `sed`/`awk`/`python3 -c` are blocked by the command classifier — use `python3 -B <file>`, Read, or
  `rg`. Single-line Bash only.
- Commits: conventional, subject line only, ≤72 chars. Never `--amend`, never `--no-verify`.
- **No Rust changed this session**, so no full gate and no hosted-CI cycle is owed — documentation
  reconciliation rides with the next code wave (§5).

## THE ORDERED CODE PLAN — after T0

Full text in HANDOFF §0-STOP. Data corruption outranks absent capability; both outrank ergonomics.
T0 (items 0+1) · 2 D2.5 re-scoped (DL-204) · 3 vector read leg (**LARGE — do NOT scope the COUNT,
DL-201 refuted that by execution**) · 4 DL-195 · 5 DL-193 · 6 DL-189 · 7 compiled policy →
definitions (the 14 rows in §4b) · 8 duplicates, D1 first · 9 EMB2 re-cut + SF1b.

**DL-206 blocker, unchanged:** it names `hylla-harness/src/seed.rs` as the credential home, but
`xtask env-guard` bans `env::var` outside `hylla-config` and `hylla-harness` has no such dep.
`hylla_config::resolve_secret_from_env` exists (`providers.rs:287`) but `EnvVarName` has no public
validated constructor. **Re-home before building.**

## STANDING RULINGS — do not re-litigate

- `ta` / `Tillsyn` are **INSPIRATION ONLY, never authority** (DL-209).
- **Hylla does not prevent bad user configuration.** It enforces declarations, fails loud, and makes
  what happened discoverable.
- Workflow definitions need `content_hash` + `origin` + `version` and TOFU trust reusing the
  EXISTING `trusted_paths` machinery — **no second trust system**.
- `docs/PLATFORM_VISION.md:200-204` is PROTECTED. `docs/archive/` is HISTORICAL, never current state.
- `docs/MVP_DECISIONS_LOG.md` is **APPEND-ONLY and deliberately retains superseded false claims**
  (see `:6675-6690`). Never edit a historical DL entry to make a grep return zero.

## OPEN / UNVERIFIED — do not assert

Whether the libsql adapter honours `SearchQuery.after` past hit 20 · whether `deps.Package` ids share
the primary `NodeIdBuilder` family (`dep_package_id`, `nav.rs:124`, unread) · whether
`code.ImportTarget` ids sit under a file-path prefix · the two unreconciled prompt-axis measurements
in HANDOFF · `docs/DEPENDENCIES.md`'s 16-dep gap section is an INVENTORY, not a verification — no
crate in it has been live-fetched; `focaccia` (trust-boundary case-fold) is the one to close first.
