# HANDOFF — current state only (rewritten 2026-08-08 from a byte-verified claim sweep)

> **This file states CURRENT TRUTH ONLY.** No session logs, no correction narratives, no
> superseded-banner archaeology — history lives in `git log` and `docs/MVP_DECISIONS_LOG.md`. If a
> block stops being actionable, DELETE it. Every claim below was verified against real bytes,
> `git`, or `gh` on 2026-08-08; anything that could not be verified is marked **[UNVERIFIED]** and
> must be re-derived before it is acted on. **Line numbers from any source are hints to RE-DERIVE.**

## 0-START. READ FIRST — THIS IS THE ONLY HANDOFF FILE

**FOUR AUTHORITIES (DL-203). Nothing else is authoritative:** `SPEC.md` = NORMATIVE ·
`docs/MVP_DECISIONS_LOG.md` = RATIFIED INTENT (append-only, resolve by DL NUMBER) ·
`docs/HANDOFF.md` = CURRENT STATE (delete freely when stale) ·
`docs/CASCADE_METHODOLOGY.md` = PROCESS. `HYLLA.md` is the harness-loaded entry point and **does not
summarize rulings** — §1 is normative architecture and explicitly is NOT a status report.

**THE ONE RULE: a fact lives in exactly ONE file; every other mention is a LINK.** Grep-checkable.
There is NO separate resume, prompt, or brief file. If you are tempted to create one, this section is
the place the content belongs.

**RATIFIED INTENT LIVES IN `docs/MVP_DECISIONS_LOG.md` AND IT IS APPEND-ONLY.** It is the only
authority in this repo that has never rotted, because nothing edits it in place. **When SPEC and a DL
disagree, the DL WINS and SPEC is the defect.** Read `DL-217` … `DL-226` before acting:

- **DL-217** — TWO ids on every node AND edge: a deterministic path id (navigable, shared across
  versions) plus a per-version UUID. Built NOWHERE today. Carries the `a.b`/`y.z` worked example
  verbatim — that example IS the justification; never compress it away.
- **DL-218** — user-configurable token limit + deterministic chunking, FE-reachable.
- **DL-219** — `version_start`/`version_end` hold `Snapshot` values; renamed `snapshot_*`. NOT DONE.
- **DL-220** — SPEC is REBUILT, not repaired, and is SELF-LIQUIDATING.
- **DL-221** — MVP GDD is git-tracked only; the non-git snapshot boundary is roadmap RM25.
- **DL-222** — enrichment metadata is FLAT INDEXED COLUMNS; the JSON blob is the defect.
- **DL-223** — over-cap CODE content SPLITS; vector-invisibility-by-spec is repealed.
- **DL-224** — AMENDS DL-222: the blob test is WHETHER HYLLA QUERIES the field, not who owns it.
  Queried ⇒ indexed column. Never queried ⇒ a blob is fine, whoever owns it.
- **DL-225** — a `DES-` block carries at most ONE status line: `*S:*`-prefixed, LAST line, stating
  only what exists and what does not, NEVER how the current code works. An `INV-` carries none.
- **DL-226** — AMENDS DL-220: an UNBUILT gate is a NAME plus the PROPERTY it must catch, one line,
  nothing more. No fixtures, no assertion mechanics. The assertion is designed when the gate is BUILT,
  against real code. Measured cause: four revisions drew six QA verdicts and nearly every blocking
  finding was a GATE — specifications for tests that have never executed cannot be verified, only
  argued with.

### WHY THE DOCS FAILED

`SPEC.md` is the designated home of normative detail and still describes the deleted Go/Wails system:
`internal/ports/*.go`, `DROP_N`, mage, `FakeStorage`, Wails-as-primary-UI. An agent that correctly
follows the documented authority hierarchy lands in a description of software that does not exist.
**That is not a discipline failure by the agents — the map is wrong.** All 3,220 lines are classified
(589 claims classified at the time: 158 keep-invariant, 102 keep-unbuilt, 81 delete-built,
114 delete-dead, 56 contradictions, 78 history-strips). **The `scratchpad/` tables are GONE and the
rebuild is DONE — this paragraph is history, kept only to explain WHY SPEC was rebuilt.**

**THE RULE THAT DECIDES EVERY SPEC LINE (DL-220):** if a reader could learn it by reading the code, it
does NOT belong in SPEC. Only three kinds survive — cross-crate invariants (each with a falsifier AND a
named enforcing gate), design for what is not yet built (deleted when it ships), and research-backed
decisions where the code would mislead. Stable `INV-NNN` ids, never §-numbers, because §-numbering is
itself a rot source.

### VERIFY BEFORE YOU DELETE

`ENRICHMENT_PARALLELISM.md` was deleted after ONE of its sections was verified as duplicated in SPEC.
It also held §4 prompt rules that production code cites as a dev ruling (`hylla-llm/src/fence.rs:1`,
`prompts/mod.rs:2,:17`), and had to be restored. **Check every section AND every inbound reference
INCLUDING FROM CODE before deleting any file.**

### AUDIT EVERY DELEGATE BEFORE ACCEPTING IT

```bash
python3 -B .claude/hooks/agent_audit.py --agent <agentId>
```

Renders the full chronological call stream as bounded TOON. **Exit 1 = no transcript = FAILS CLOSED** —
re-dispatch, never accept. Reading raw JSONL directly overflows context; that is what the reducer
prevents.

### PENDING WORK, in order

1. **DONE — the rebuilt `SPEC.md` is INSTALLED**, replacing 3,220 lines of Go/Wails-era text.
   Installed at `58d612b4`, then extended by two folds (`7fd04384`, `1c1e7611`). **Current, re-derived
   2026-08-11: 770 lines, 155 `INV-` blocks, 39 `DES-` blocks, 82 `GATE-OWED`.** Re-derive rather
   than trust these — `grep -c '^\*\*INV-' SPEC.md`, `grep -c '^### DES-' SPEC.md`. Drafts R1-R5 and
   the Sol falsification verdicts are in `docs/evidence/` (drafts R1-R5 present; they are the
   `SPEC*_SOL_FALSIFICATION.jsonl` files — count them rather than trusting a number here).
   **Do not run another review round.** DL-226 records why: four revisions drew
   six verdicts, nearly every blocking finding was a GATE that cannot be executed, and R4's worst
   finding had survived unchanged since R1. Review SAMPLES a document this size; it does not cover
   it. The residue is enumerated, not unknown.

   **OWED, and not optional: the dangling-citation sweep, in TWO populations. RE-DERIVE BOTH — any
   number written here rots within a commit.** The rebuilt SPEC carries stable `INV-nnn`/`DES-nnn` ids
   and NO section numbers, so every section-number citation in the tree resolves to nothing. They
   already pointed into Go-era text — installing did not break them, it made the breakage visible.
   Each site either repoints to the governing `INV-`/`DES-` id or is DELETED as provenance narrative,
   which `HYLLA.md` §8 bans from comments outright.

   **(a) SPEC-PREFIXED** — `grep -rn --include='*.rs' --include='*.ts' -e 'SPEC §' -e 'SPEC.md:' crates app xtask`
   **(b) BARE `§N.N` WITH NO `SPEC` PREFIX — the larger population, and (a) CANNOT SEE IT:**
   `grep -rn --include='*.rs' --include='*.ts' '§[0-9]' crates app/src xtask | grep -v SPEC | grep -vi hylla.md | grep -vi node_contract`
   Measured 2026-08-11: (a) = 647 lines / 194 files, (b) = 412. **A sweep that runs only (a) and
   declares victory leaves the majority live** — e.g. `crates/hylla-doc/src/split.rs` carries
   `§1.1.22 NO SILENT CAPS` with no `SPEC` prefix. `SPEC §` also LINE-WRAPS across two comment lines,
   so even (a) under-reports. **Legitimate `§` that must SURVIVE:** `HYLLA.md §N`, and bage
   `HYLLA_NODE_CONTRACT.md` `§8c`/`§8d`.

   **THIS FILE IS IN THAT SET, and so is `docs/cascades/`.** Every `SPEC.md:<line>` still written
   below dangles — SPEC is 770 lines, and `docs/cascades/cg-rename.md` and `d2-5.md` carry 8 more,
   all citing lines above 1200. Treat any such citation as UNVERIFIED until repointed to an `INV-`/`DES-` id.
   `docs/MVP_DECISIONS_LOG.md` is EXEMPT: it is append-only, and its citations are a record of what
   was true when each ruling was made.

2. **Fold, then delete the two remaining plan docs.** Each holds content that exists nowhere else,
   so the fold PRECEDES the delete. **The former `scratchpad/` analysis files are GONE — that
   directory does not exist. Everything needed is inlined below; re-derive rather than hunt for them.**
   - `ENRICHMENT_PARALLELISM.md` — **DONE.** Clause-by-clause verification found SEVEN orphaned
     clauses, folded to `INV-089` (new), `INV-090`, `INV-124`, `INV-126` at `7fd04384`; the three
     production doc-comments repointed at `a364ee82`; file deleted at `05a00271`.
   - `MVP_EXECUTION_PLAN.md` — **NOT SAFE TO DELETE. Seven fold items, all single-sourced** (verified
     by ripgrep across every surviving authority). **Item (1) is DONE:** the 19 open rows of the
     `active_units` table are now VERBATIM in §3 of this file, and that section no longer points at
     the plan doc for its own definition. **Six remain:** (2) the `lanes[7]` block `:178-186`; (3) the
     S1-S4 / Sk1 / Em1-Em5 / Hs1-Hs2 / V1-V7 / Q1-Q6 / GV1-GV3 track unit specs `:196-297`; (4) the
     Track S status paragraph with its landing SHAs `:203-215`; (5) checkpoint publication notes
     `:59-139`; (6) the parallel-lane graph and integration fences `:94-98,:129-130`; (7) the E2E
     strategy and Not-in-MVP sections `:320-345,:347-354`. It has ZERO code citations, so deletion
     orphans no source — but `HYLLA.md:23,:86,:590,:694`, this file at `:108,:1038,:1211`,
     `PLATFORM_VISION.md:1,:257` and `MVP_BUILD_PLAN.md:4,:15` all point at it and must repoint in
     the SAME change. CS1/E7b/E7c/E8 sequencing confirmed present at `:31-34,:52`.
     **Both disputed rows VERIFIED WRONG and must not carry forward:** `ICKPT` claims
     `UNCOMMITTED_UNREVIEWED` but landed at `a3bb4f7a` (Aug 3, `feat(storage): implement
     two-transaction ingest checkpoints`; the four files are tracked in HEAD, and
     `ingest_checkpoint.rs` landed at 3592 lines, not the row's 2713). `E4C-1B0F` is marked PENDING
     but the behaviour ships — `app/src-tauri/src/hylla.rs:264,:281,:285` resolves width BEFORE
     `ensure_schema`, and the devserver does the same; no commit greps that unit id, so the SHA is
     UNKNOWN while the behaviour is not.
     **RESOLVED — the open count is 19, and the old "18" was simply wrong.** Direct count of the
     36 rows: 15 carry a `LANDED*` status, 21 do not, and 2 of those 21 (`ICKPT`, `E4C-1B0F`) are
     byte-verified landed despite their labels — leaving 19. The nine units the old
     feature-complete list omitted were `MCPID`, `ICKPT-M`, `SVCHK`, `E4C-1`, `Em5C`, `Em5K`,
     `FE3d`, `EM2B`, `Q4`; all nine are now carried in §3. Only those 2 rows are status-verified
     against real code — **the other 19 carry whatever status their author last wrote.**
   - `MVP_BUILD_PLAN.md` — **10 of its 16 citations are STRIPPED and committed. SIX REMAIN across
     FOUR production files, and they are the only thing blocking the delete** (re-derive:
     `grep -rn 'MVP_BUILD_PLAN' crates app xtask --include='*.rs' --include='*.ts'`). Do these first, in ONE
     change, then `git rm` the file:
     `crates/hylla-fe-api/src/bin/devserver.rs` (three sites — `:5` and `:8` STRIP; the bind-address
     one REPOINTS to `SPEC.md` `DES-154`, do not delete it), `crates/hylla-fe-api/src/dto.rs`,
     `crates/hylla-fe-api/src/api.rs` (strip both), and `app/src/lib/hylla/transport.ts`
     (REPOINT to `DES-154`; zero runtime bytes change, so Playwright is not applicable).
     **GREP TRAP, measured:** `SPEC §` citations line-wrap across two comment lines and a
     `rg 'SPEC §'` acceptance check PASSES with them still present. Sweep with a bare `rg '§'`.
     Bare `§14.4`-style refs with no `SPEC` prefix hide the same way — three survive in
     `crates/hylla-search/src/rank.rs` for exactly that reason. Legitimate `§` that must SURVIVE:
     `HYLLA.md §N`, and bage `HYLLA_NODE_CONTRACT.md` `§8c`/`§8d`.

   - `MVP_BUILD_PLAN.md` background — **SAFE TO DELETE once the four above land.** Self-declared
     superseded at `:3`, and by that self-declaration 12 of its 14 headings are dead. (The former
     "24 of 29 sections" is REFUTED — the file has 14 headings, 3 `#` + 11 `##`, and 29 is not
     reproducible by any counting rule found.) Cited at 16 sites across 14 files — 12 production
     Rust, 1 production TS `app/src/lib/hylla/transport.ts:69`, 1 test — at the time. Ten have since
     been stripped. Of the six that remain, four are the provenance-narrative class `HYLLA.md` §8 bans
     outright: strip. **The other two carry ONE live fact, now folded to `SPEC.md` `DES-154`:** the FE devserver bind `127.0.0.1:4952`,
     which is a genuine cross-language contract — `crates/hylla-fe-api/src/bin/devserver.rs` and
     `app/src/lib/hylla/transport.ts:69` hold independently compiled constants that nothing else
     makes agree. It appeared in ZERO surviving authorities before the fold.
3. **Strip this file.** Measured 89% not-durable. Current state ONLY.
4. **Then code:** `#46` embeddings batching · `#51` chunking · `#50` identity · `#47` id drift ·
   `#27` vector read leg.

### MEASURED CODE DEFECTS — all byte-verified 2026-08-10, none fixed

- **The FE "Max input tokens" control is INERT.** It validates and persists to settings.db; the only
  bridge into the config cascade is `AlgoModelSetting::to_layer_pairs`, which has ZERO PRODUCTION
  CALLERS. A user sets it, gets no error, nothing changes.
- **`fallback_policy = "split"` FAILS THE INGEST** (`hylla-ingest/src/embedding.rs:847`
  `SplitDeferred`). Only `reject` is reachable, and reject leaves the node with no vector.
- **`split_prose` (`hylla-doc/src/split.rs:86`) has ZERO callers**; its own docstring falsely claims
  ingest consumes it today.
- **Every MCP ingest publishes vector-less** — `mcp/tools/ingest.rs:457` never calls
  `with_content_embedding`. The CLI is the only production caller, and it bypasses the DL-161 resolver
  via a duplicate local copy (`cmd/common.rs:277`) that returns `Ok(None)`.
- **`review_due` has ZERO production writers** — nothing ever marks a summary stale, so the
  accumulating-summary model of DL-217 has no implementation on any path. GDD edit carries the
  pre-edit summary forward (`reingest.rs` `existing.clone()`); full ingest wipes every summary to NULL.
- **Edges never close on an endpoint version change** — `close_incident_edges` is gated on file
  eviction only.
- **Id drift is ONE shared mechanism**, the slot registry — not scattered bugs. Two kinds can carry an
  id/name contradiction (`code.<kind>`, `doc.Section`); `doc.rs` is the weaker consumer with no
  content-match pass. `ChangeSet::validate` never cross-references edge endpoints against nodes, so
  dangling edge targets are permitted BY CONSTRUCTION.
- **Only `cl100k_base` is wired** — `o200k_base` (every current GPT-4o/5/o-series model) returns
  `UnknownTokenizer`. Fail-loud, but a hard capability ceiling.

**STILL DEFERRED, not ruled:** relocating `PLATFORM_VISION.md`'s rulings.

**All three deletions are dev-approved (2026-08-10) and blocked on the fold — see PENDING WORK item 2,
which is the single home for that list.**

**STANDING RULE — clean statements only, ALL docs.** Strip correction narrative ("corrected
2026-08-09", "the former wording said…") unless genuinely needed to stop an agent re-introducing the
error. Keep the FACT, drop the NARRATIVE.

### THE ORDER OF WORK — ruled DL-207, two lanes IN PARALLEL

**LANE 1 — Tier-0 code starts FIRST and needs no cascade artifact.** Code-plan items 0 and 1
(DL-199 eviction, DL-198 deletion detection) are live silent corruption with a green CLI. Plan:
`docs/cascades/t0-eviction/` (node RECORDS; the old `.md` is now only a pointer). **Four revision rounds ran and all three probes are COMPLETE — both defects confirmed where the docs said** — but the cascade is still NOT SEALED. See "T0 IS PLANNED … NOT SEALED" below. Next is R1/R2 research, then the FK ruling to the dev.
**Scope per DL-208, which SUPERSEDES DL-199's scope correction:** eviction is inert for EVERY
locator-less kind across BOTH the code and doc pipelines — `code.File`, `registry.SlotAnchor`,
`code.ImportTarget`, `doc.File`, `doc.Doc`, `doc.Page`, `doc.Chunk`, `deps.Package.<ecosystem>` (DL-214). **Never write "100% of doc
nodes" (too broad) or "PDF-only" (too narrow); `doc.Section` mints a locator and evicts correctly.**
Any fix may only OR-EXTEND the predicate — `contract.rs:5179-5216` asserts a locator-less node
SURVIVES eviction.

**LANE 2 — the plan re-cuts, concurrent with lane 1.** `d2-5.md` and `emb2.md` are NOT DISPATCHABLE
until re-cut: 19 dangling `blocked_by` ids, 4 RISKY-evidence cycles (two length-2 self-deadlocks),
and 17 cross-file id collisions (`S1`–`S7` used in two namespaces). **d2-5 HAS been re-cut** — 43
nodes, 65 edges, 0 dangling, Kahn-verified acyclic, ids prefixed `D25-`; it is owed a write into the
new node format. `emb2` is still owed.

**RULINGS MADE 2026-08-09 — do NOT re-ask for these:**
- **FORK-3 is CLOSED by DL-206.** Spawn credentials resolve the declared key NAME against the
  orchestrator's LIVE PROCESS ENVIRONMENT at spawn time; a literal value is refused at the type
  level; `direnv`/`.env` is the documented population route; `key_command`/`apiKeyHelper` is
  DEFERRED as an RCE surface. **⚠ BLOCKER ON DL-206 PART 1, found after the ruling:** it names
  `crates/hylla-harness/src/seed.rs` as the home, but `xtask/src/env_guard.rs` bans `env::var`
  outside `hylla-config` and `hylla-harness` has NO `hylla-config` dep
  (`crates/hylla-harness/Cargo.toml:3` — "Reads NO std::env"). Also
  `hylla_config::resolve_secret_from_env` ALREADY EXISTS (`providers.rs:287`), so no new env reader
  is needed — but `EnvVarName` (`providers.rs:81`) has a private field and no public validated
  constructor. **Re-home part 1 before building; the dep edge is orchestrator-only.**
- **The PROTECTED range is RULED and applied** — `docs/PLATFORM_VISION.md:200-204` (widened from
  `:200-202`; the fusion ruling is at `:202-204`, `:200-201` is the omp ruling).
- **DL-209 hardened the Sol invocation** and ruled `ta`/`Tillsyn` INSPIRATION-ONLY, never authority.

### ✅ BOTH CASCADE FORKS RULED 2026-08-09 — DL-212 (Fork A) and DL-213 (Fork B)

Surfaced by Sol falsification over the rewritten methodology; neither was an orchestrator call.
Both are now dev-ruled and the consequential edits are APPLIED — `docs/CASCADE_METHODOLOGY.md` §1,
§2, §5, §5.3, §5.4, §5.5, §5.6 and `.claude/skills/cascade/SKILL.md` §3-4.

**FORK A → SEAL (DL-212).** No builder dispatches anywhere in a cascade until EVERY planner node has
passed both plan-QA twins. §5.5's whole-tree sweep IS the seal and is now **unconditional at any
depth** — the former depth-≥3 condition is deleted, and it was a live hole (`pdfcaps` is depth 2 and
got no shared-file, orphan, or leaf-composition check at all). §5.3's descent gate survives for
planning DEPTH only; it no longer releases a build. Planning and building each stay fully parallel
internally — the barrier is BETWEEN the phases, not inside either.

**FORK B → twins on EVERY dispatch (DL-213).** §5.4's RISKY-only tier is REPEALED. DL-213 supersedes
**DL-143's QA-placement half ONLY** — DL-143's measured SIZING (≥3 symbols / >100 prod LOC hard /
61-100 by written justification / >3 prod files) is untouched and still governs §3. Rationale for
the reversal: the deterministic oracle catches compile and test failure and nothing else, so
"near-zero signal" was measured against defects the oracle already covered. RISKY still additionally
buys an executed probe and a cross-family Sol lens. **The cost is accepted; `HYLLA.md` §5 is correct
as written and must not be narrowed.**

**STILL OWED, not ruled:** `DEPENDENCIES.md`'s 16-dep gap section is an INVENTORY, not a
verification — no crate in it has been live-fetched. `focaccia`, the trust-boundary case-fold crate,
is the one to close first.

### CASCADE INFRASTRUCTURE — mechanical work owed, no ruling needed

Found by the two QA lanes over the rewritten methodology; none is a design question.
1. ~~**Persona sync.**~~ **DONE 2026-08-09.** Fixed across 11 of 13 personas, each finding
   byte-verified before edit: both builders authored their own sizing (DL-152 violation) and now
   report it ONLY inside a `BLOCKED — OVERSIZE` refusal · `cas_rs_build` ordered
   `cargo build`/`clippy`/`fmt` and `cas_rs_qa_proof` ordered workspace clippy + coverage, both now
   scoped to their §5.1 row · both planners emitted the superseded markdown node TABLE and now emit
   JSON records per `FORMAT.md` · both planners gated the QA twins on RISKY (now DL-213) ·
   `BLOCKED-by-sibling-WIP` added to the four QA personas and `cas_rs_build` (it had reached only
   `cas_fe_build`) · `cas_retro` read the `.md` node table · `cas_probe`/`cas_closeout` advised a
   fresh `CARGO_TARGET_DIR`, cutting against DL-167's two standing dirs · `cas_closeout` ran the
   gate without §5.1's "no builder in flight" precondition.
   **Clean, no changes needed:** `cas_audit`, `cas_research`, and the seal/depth rules — zero
   persona mentioned builder release, per-subtree build, or a depth-≥3 condition.
2. ~~**De-duplicate `SKILL.md`.**~~ **DONE 2026-08-09.** ~20 duplicated blocks replaced with
   pointers (§4.1-4.4 vocabulary, §1 decomposition, §7 ordering, §3 sizing, §4.5/FORMAT fields,
   §5.1 role table, §8/§9 failure handling). **The duplication had already produced three live
   defects, which is the argument for the rule:** it stated the Cargo-lock duration as fact where
   §5.1 marks it UNVERIFIED; it still taught the prose marker `new — not in tree` after that was
   replaced by structured `anchor_state`; and it still minted UNPHASED QA ids
   (`<target>-qa-proof`), the exact plan/build collision `FORMAT.md` had already been corrected
   for. The frontmatter `description` also still advertised "per-branch parallelism" after DL-212.
3. ~~**DL-211's real fix.**~~ **DONE 2026-08-09 and PROVEN LIVE.** `subagent_gate.py` now confines
   the six planner/QA `agent_type`s to writes under `docs/cascades/` — path-checked redirections and
   mutating commands, interpreters refused EXCEPT the ONE pinned validator path (DL-216), unparseable
   segments and target-less redirects fail CLOSED. Not a verb denylist, per HYLLA.md §1. Evidence: `.claude/hooks/subagent_gate_test.py`
   (40 asserted cases, all green) PLUS a live `cas_rs_plan` canary — write outside DENIED, read
   ALLOWED, `python3` DENIED, `VERDICT: GATE-LIVE`, corroborated by the `agent_audit` stream.
   The synthetic suite alone proved nothing: it assumed `agent_type` arrives as `"cas_rs_plan"`, and
   the canary is what confirmed it does.
   **Residuals, do not round up:** fail-open BY OMISSION (a new persona is unconfined until added to
   `WRITE_CONFINED_AGENTS`) · shell-text parsing, not OS-enforced — real confinement needs the
   settings sandbox `denyWrite` · builders intentionally unconfined.
4. ~~**`seams[]` is undefined.**~~ **DONE 2026-08-09.** Defined in §5.5 and `FORMAT.md` as
   `{producer_ref, consumer_ref, wire_ref, note?}`, all three refs mandatory and `path:line`;
   empty array legal, absent key an error. `wire_ref` is the anchor the seam-deferral hunt reads
   around. Checker enforces it — negative-tested 4/4 (empty legal, complete legal, missing
   consumer+wire RED, missing `wire_ref` alone RED).
5. ~~**Records persist only at plan-close/cascade-close.**~~ **DONE 2026-08-09.** §12 and
   `SKILL.md` §7 now require a write-through on every status/comment/outcome transition, with the
   two closes as validation CHECKPOINTS. The reason is recorded with the rule: close-only
   persistence makes `in_progress → failed → in_progress → complete` read as a clean first-try
   `complete`, so the retro compares the audit against a silently rewritten history.

**ALL FIVE INFRASTRUCTURE ITEMS ARE NOW CLOSED.** `t0-eviction` is converted; `d2-5` and `emb2`
remain in the legacy `.md` form (convert-on-touch, never in a sweep).

### T0 IS PLANNED, VALIDATED, AND **NOT SEALED** — no builder may dispatch (2026-08-09)

`docs/cascades/t0-eviction/` — 22 node records, `check_nodes.py` GREEN. **Both plan-QA lenses
FAILED it**, so under DL-212 the seal does not lift and NO builder dispatches anywhere in the
cascade. Proof lane: `not supported`. Sol HIGH (cross-family, `codex-cli 0.147.0`):
`refuted (9: 8 VERIFIED, 1 SUSPECTED)`. Raw JSONL retained at
`docs/evidence/T0_PLAN_SOL_FALSIFICATION.jsonl` (84 lines — a 0-exit EMPTY file would have been a
failed run, not a pass).

**THE LENSES DISAGREED, AND THE CROSS-FAMILY ONE WAS RIGHT.** T0-F3 claimed `HYLLA.md:556`'s
citation `cmd/ingest.rs:176 next_committed_snapshot()` was stale with the "real site" at `:337`.
Orchestrator byte-verified: `:176` is the CALL SITE (`let snapshot = next_committed_snapshot(...)`),
`:337` is merely the definition, and §10 is documenting that the unix-timestamp default is gone —
so the call site is the CORRECT anchor. **T0-F3 was FABRICATED DRIFT: a "correction" of something
already right.** The proof lane asserted the finding was real; Sol refuted it with bytes. Claim
WITHDRAWN in the record. This is the DL-200 / §11.3 class and is the concrete case for why
same-family review is not an independent lens.

**FOUR revision rounds ran 2026-08-09; all findings cleared. Both plan-QA records are `failed`
(a refuting verdict may not be `complete` — now checker-enforced), so the seal still does not lift.**
The recurring defect across all four rounds was ONE class: a fix applied at one site with its twin
left standing elsewhere. Round 4's remedy was mechanical — an `rg` over all 22 records per changed
token — and that procedure is required for any future revision here.

**ALL THREE PROBES ARE COMPLETE. Both hypotheses confirmed; the cascade is NOT vacuous.**
Evidence: `docs/evidence/T0_EVICTION_BASELINE.txt`, `T0_PARTIAL_INGEST_BASELINE.txt`,
`T0_P1_RANGE_PREDICATE.txt`, `FULL_{nodes,edges}_final.tsv`, four Sol JSONL rounds.

- **T0-P0** — legs A–D all CONTROL=RED. Leg B stranded **171 nodes + 87 edges, byte-exact to
  DL-199**. Leg A stronger than documented: rows WITH `file_path` set also survive a delete, so
  item 1 is independent of item 0. E1–E3 GREEN; E4 split (no-clobber holds, but "the guard fires" is
  unreachable via ingest — `reconcile.rs:214` deletes working rows before `apply`).
- **T0-P1** — the range predicate selects exactly the six in-mechanism kinds, nothing foreign, and is
  branch-scoped by construction. **But it plans as `SCAN nodes` as a single-statement `OR`.** A
  **UNION-of-arms** form returns the identical rows with four indexed SEARCHes. **ORCHESTRATOR
  RULED: UNION satisfies OR-EXTEND** — the constraint is semantic (never replace the `file_path`
  key), not syntactic. **Both prefix arms are required**; primary-only selects 5 of 6.
- **T0-P2** — **FK-1(d) whole-artifact restatement is INADMISSIBLE.** 17 nodes + 6 edges + 7
  embedding rows of a non-walked subdir survive. Removes the confound in P0's E3 control.

**SIX, NOT EIGHT.** EIGHT is the locator-less inventory; **SIX is the in-mechanism target set**
(`code.File`, `registry.SlotAnchor`, `doc.File`, `doc.Doc`, `doc.Page`, `doc.Chunk`).
`deps.Package.<eco>` and `code.ImportTarget` are VERIFIED unreachable by any path-keyed mechanism and
are out of scope — owed their own orphan unit, unconditionally.

**Remaining in T0:** `T0-R1`/`T0-R2` research → **FK-1/FK-2 ruling to the DEV** → re-plan `D1`/`D2`
FROM that ruling (both carry mandatory re-plan triggers; they were pre-scoped to one arm) → build.

**Treat every `file:line` below as a hint to re-derive.** Four rounds have now shown that
re-verification finds real defects every time, including in text written to prevent them.

### THE ORDERED CODE PLAN — recorded so it is not re-derived, REORDERED by DL-199

Data corruption outranks absent capability; both outrank ergonomics.

| # | unit | why here |
|---|---|---|
| **0** | **Eviction identity (DL-199, scope SUPERSEDED by DL-208)** | Worst of the set. `locator: None` + `file_path = ?4` ⇒ eviction matches zero rows for **every locator-less kind, in BOTH the code and doc pipelines** — `code.File`, `registry.SlotAnchor`, `code.ImportTarget`, `doc.File`, `doc.Doc`, `doc.Page`, `doc.Chunk`, `deps.Package.<ecosystem>` (EIGHT per DL-208 as AMENDED by DL-214). **Not doc-only and not PDF-only; `doc.Section` DOES evict.** Every ordinary PDF edit strands the old graph. Blocks demo B. Fix the eviction KEY, not the locator — `locator: None` is correct per SPEC §6.6 — and only ever OR-EXTEND the predicate: `contract.rs:5179-5216` asserts a locator-less node SURVIVES eviction. |
| **1** | **Code deletion detection (DL-198)** | `pipeline.rs:1027` push inside the `Built` arm. Same family as #0 and probably the same patch; both are silent corruption with a green CLI. |
| **2** | **D2.5, RE-SCOPED (DL-204): link the four crates + build an entrypoint + admission + route resolution** | It was framed as "fill the empty `admission`/`run` modules". That is not sufficient — `hylla-cli` links NONE of `hylla-runtime`/`hylla-workflow`/`hylla-harness`/`hylla-audit`, so ~26,888 LOC ships in no binary. **They ARE built and tested (`xtask ci` is `--workspace`) — unreachable, not unproven**, so the code is likely sound and the missing piece is assembly. The `Cargo.toml` edges are trivial; the entrypoint is the work. ONE lever that unblocks the workflow engine, audit WRITES, and the three dead `hylla_audit_*` MCP tools together. **Blocked on the FORK-3 ruling and the plan re-cut.** |
| **3** | Vector read leg (DL-194) — **a LARGE unit** | The differentiator, and currently write-only. **Do NOT scope the `COUNT`**: DL-201 refuted that by execution — `vector_top_k` ranks globally and filters afterwards, so a scoped `fetch_k` returned 0 hits where the true scoped top-2 is 2. That is a silent undercount, worse than the O(N) scan. Real mechanism = per-scope PARTIAL ANN indexes (executed, works), plus a `kind` column or JOIN, plus a temporal parameter `top_k` does not have. Size it fresh. |
| **4** | DL-195 raw→semantic kind normalization | Prompt axis matches 3 of 92 kinds. Must ship as a user-editable DEFINITION, fail-loud on undeclared kinds — never a compiled map. |
| **5** | DL-193 generation path through the harness | The OAuth leg is orphaned; `hylla-runtime` has zero reverse deps. Follows #2. |
| **6** | DL-189 fallible Tauri startup | |
| **7** | Compiled-policy → definitions | `DEFAULT_DENY_TOOLS`, `HookLimits`, `ChunkParams`, **`resolve_pdf_gate_caps` (zero prod callers — declared caps silently ignored)**, `Judge`/`Fusion`/`HookKind`/`FailureMode`. All are §1 hardcodes-nothing violations. |
| **8** | EMB2 re-cut against `SF1`; `SF1b`; the 13 duplicates | `SF1b` is owed and was summarized nowhere until now. |

**WHY THE BAR IS THIS HIGH — the orchestrator shipped three defects INTO docs that four agent lanes
were told to copy verbatim:** a `u32::MAX` that does not typecheck (`traits.rs:2344` is
`NonZeroU32`), an `S8` id collision minted twenty minutes after writing a warning about that exact
class, and a claim that a `k=1` smoke query was a count oracle — pointing builders at the footgun
the same sentence banned. All three were caught by lenses, not by the author. **A doc that has been
"corrected" is not therefore correct.**

### THE FIVE THAT REORDER EVERYTHING — evidence inline, all orchestrator-verified

| # | finding | evidence | ruling |
|---|---|---|---|
| **1** | **DELETION DETECTION IS BROKEN.** A vanished file's nodes+edges stay `version_end IS NULL` at HEAD **forever**; the CLI reports success. | `pipeline.rs:1021-1032` — `evict_file_paths.push(path)` sits INSIDE the `FileWork::Built` arm, so an unwalked file is never listed; `apply.rs:1608` iterates only that list; **no reconciliation pass exists**. Executed: `rm b.rs` + re-ingest → all 4 nodes still open. 2nd defect: `apply.rs:1613-1616` matches `file_path`, but `code.File`/`registry.SlotAnchor` have it NULL. | **DL-198** |
| **2** | **EMBEDDINGS ARE WRITE-ONLY.** The differentiator is unshipped. | `vector_search` (`hylla-search/src/vector.rs:27`) — zero PRODUCTION callers; the only callers are its own `#[cfg(test)]` mod. **35** live MCP tools (corrected 2026-08-09 — the former "36" counted one explicitly non-callable planned ghost, `registry.rs:119-125`), zero vector/semantic. `LibsqlStorage::search()` is FTS5 only. **Completing EMB2 perfectly still ships zero semantic search.** | **DL-194** |
| **3** | **NO SUMMARY GENERATOR; the OAuth leg is ORPHANED.** | `cargo tree -p hylla-enrich` → no `hylla-llm`, no `hylla-harness`. MCP sampling absent repo-wide. `cargo tree -i hylla-runtime` → **zero reverse deps**; `admission`/`run` are empty braces. | **DL-193** |
| **4** | **THE PROMPT AXIS MATCHES 3 OF 92 KINDS, coincidentally.** | bage emits RAW tree-sitter kinds (`inspect.rs:141-188`); `builder/code.rs:695` stores them verbatim. Measured: `DISTINCT recognized=3 unknown=89`, `INSTANCES 573 / 1054144`. 9 of 10 `CodeBlockKind` variants unreachable. `from_bage_kind` has **zero production callers**. | **DL-195** |
| **5** | **THE CANONICAL EMBEDDING RESOLVER HAS ZERO PRODUCTION CALLERS; the DRIFTED copy is wired.** So the DL-161 fix is dead code and the bug is the product. | canonical `content_runtime.rs:239` (it DOES have test callers — `content_runtime.rs:353-452`, `content_runtime_reexport.rs:28`; the former unqualified "ZERO CALLERS" was false, DL-200 ruling 1); the wired one is `hylla-cli/src/cmd/common.rs:277` via `ingest.rs:190`, and it returns `Ok(None)` → vector-less SUCCESS, plus it builds a SECOND cascade (`common.rs:284`) — the exact width-mismatch the canonical exists to kill. **Related, found 2026-08-09:** `EMBED_CONTENT_ALGO` is declared **4** times (`content_runtime.rs:31` canonical + `hylla.rs:243` + `common.rs:178` + `devserver.rs:112`), so `emb2.md:313`'s "pre-drop baseline: THREE / never 3→2+1" is stale and the 3→2+1 near-miss it warns about **has already happened**. | DL-191 lane D |

### ALSO BLOCKING, same sweep
- **The constitution's security posture was FALSE.** §1 said "tight ALLOWLIST (never a denylist)"; both adapters ship `DEFAULT_DENY_TOOLS` (`claude.rs:38,88` unconditional; `omp.rs:60`). **Dev ruled the DENYLIST IS CORRECT AND WANTED for context minimality (DL-197)** — but it must ship as a user-editable DEFINITION, not a compiled constant, and the measured-bypass finding about AUTHORITY still stands.
- **§10 contradicted §1** on compiled kinds: the row claimed judge/fusion/MAST are "shipped DEFINITIONS"; `def.rs:114/122` `Judge{`/`Fusion{` are compiled variants and **zero definition assets exist** (DL-196).
- **The "hard" 70% coverage floor silently degrades** — `xtask/src/main.rs:138-145` warns and returns `Ok(())` when `cargo-llvm-cov` is absent (DL-196).
- **`app/src-tauri` is compiled by NO automated gate** — `xtask` is `--workspace`, `app/` is excluded, and the only CI reference is `release.yml`.
- **Identity is SLOT-INDEXED**: delete `alpha`, add `gamma` → `node_id=…/alpha`, `name=gamma`, plus a `renamed-to` edge whose target node **does not exist** (DL-198).
- **Enrichment context is HALF-DELIVERED**: R5 makes the frontier WAIT on `imports` deps (`handlers/ready.rs:125`), then `EnrichmentContext` (`context.rs:332-344`) hands the agent **containment children only**. Pure cost, no benefit (DL-198).
- **13 duplicate abstractions**, incl. `"concept.Concept"` hand-typed at 7 sites — one of which is a lagom `check_write` **security gate** with zero compile signal.

### WHAT IS SOUND — verified, do NOT re-litigate
**⚠ A "do NOT re-litigate" list carries the SAME evidence bar as a blocking claim, because it
removes things from scrutiny. This one carried a false entry (DL-200 ruling 2). Re-verified
2026-08-09; the corrected list is below.**

Three temporal tiers real + distinct, `snapshot_versions` mapping, injective git-hash index ·
**supersede-by-window-close WORKS** (`apply.rs:3186-3199`, executed 3-window proof) ·
**enrichment parallelism works and the docs describe it correctly** — `ready.rs:83-97` gates
per-unit on `deps_satisfied`, `level` is carried and never read, so depth-15 and depth-5 dispatch
together with no barrier; `SPEC.md:1800,:2417` already state
this (an earlier claim that the code was "BETTER than the docs say" was wrong — they agree) ·
ineligible-node deadlock guard works · `PLATFORM_VISION.md:200-204` PROTECTED · ConceptGroup rename
holds at all four wire sites · `cg-rename.md`'s full inventory arithmetic and all 8 must-not
baselines re-derived independently and HOLD · `d2-5.md`'s `AgentRoute` 11-field enumeration is
line-exact · `LlmError::Timeout` EXISTS (`hylla-llm/src/traits.rs:36`) and `BoundedEmbedder` IS
shipped (`embedding.rs:559-560`).

**CORRECTED OUT of this list:**
- ~~"fixture server 3 copies → 1"~~ — **FALSE.** Git: `3035eb02^` had TWO identically-named
  `spawn_fixture_server` (`guard.rs:286`, `openai_compat.rs:291`). Today one lives at
  `hylla-test-support/src/fixture_server.rs:28`, and a third, differently-named
  `spawn_repeating_fixture_server` **SURVIVES at `guard.rs:292`**. **`SF1b` is OWED** (DL-190) and
  is summarized nowhere — `rg SF1b docs/HANDOFF.md` returned zero. Gate re-run 53/53 is accurate.
- ~~"SPEC's DL-186 amendment is internally consistent"~~ — **UNDERSTATED, per Sol.** It tracks
  DL-186's clauses but OMITTED the ruling's explicit "NOT YET IMPLEMENTED" clause
  (`MVP_DECISIONS_LOG.md:5463-5464`), while `--capability` remains optional and unread
  (`cmd/workflow.rs:44-51,65-82`). Per HYLLA.md's header a summary narrower than its record is the
  defect. SPEC §T1-strict carries the clause and names the lagom seal, excluding `DEFAULT_DENY_TOOLS`
  — a denylist, not a boundary.
  *(A "fixed" marker retires an item, so it is worse than an open TODO when false. **Never write
  "fixed" from intent; grep for the edit.**)*

### STILL OWED — the plan artifacts, NOT yet fixed
`docs/cascades/*` received amendment blocks (4 of the then-5 `.md` files — `self-loop-guard.md` did not) but were NOT repaired this round. **⚠ COUNT IS STALE as of 2026-08-09: `docs/cascades/` now holds 6 `.md` files plus 2 node-record DIRECTORIES (`pdfcaps/`, `t0-eviction/`), and `t0-eviction.md` is a pointer stub, not a node table. Re-derive with `ls docs/cascades/` before acting.** **⚠ The amendment blocks were inserted at the TOP of each file, which SHIFTED every line number cited inside them; re-derive any `:N` in a cascade amendment before acting on it.** **BLOCKING for the next planning
session:** `d2-5.md` has **4** RISKY-evidence cycles (two are length-2 self-deadlocks: `R1`↔`PR-R`,
`R3d`↔`PR-R`) · `d2-5.md:239` closed the `credentials` defect in the **WRONG DIRECTION** (it cites
DL-171; **DL-188 is later** and rules the key NAME is persisted) · **api-key routes are structurally
unspawnable post-D2-α** (`harness.rs:364 env: BTreeMap::new()` → `adapters/mod.rs` `MissingApiKeyEnv`)
and `d2-5.md` names no D2-γ edge · `emb2.md` has **19 dangling `blocked_by` ids**, including a
retired `A-fn` still referenced by 5 edges · `emb2.md:41-46` names an already-closed blocker
(`LlmError::Timeout` exists) and `:29-38` re-plans already-shipped `BoundedEmbedder` work ·
`d2-5.md:302` CO-DOC orders a `HYLLA.md` row that already exists · **17 cross-file id collisions**,
worst being `S1`–`S7` used simultaneously as emb2 shared-abstraction ids AND d2-alpha Sol-finding
ids · all five files now carry a `## Status` line (added this round); `self-loop-guard.md` is the one that did NOT receive a round-2 amendment block · `d2-alpha.md` opens on a FALSE present-tense
security claim (the leak is fixed). Full evidence: this session's lane reports.

### PROBED 2026-08-09 — the last unknown is now ANSWERED, and it is worse than inferred
**Doc/paper/book temporal parity: DEFECT CONFIRMED BY EXECUTION, see DL-199 — SCOPE SUPERSEDED BY
DL-208.** Deletion behaves like the code path (58 nodes / 57 edges stay open). **The re-chunk case is
worse and was not predicted:** paged doc nodes are minted `locator: None` by design (SPEC §6.6) and
`apply.rs:1615` evicts on `file_path = ?4`, so **eviction matches zero rows even when the file IS
walked** — 171 nodes + 87 edges stranded on an ordinary content edit. Deletion needs a file to
vanish; **re-chunk strands on every edit.** Blocks demo B; outranks the vector read leg.
**SCOPE, per DL-208 — do NOT use the figure "100% of doc nodes", it is wrong in both directions:**
the inert set is every LOCATOR-LESS kind and it spans the CODE pipeline too (`code.File`,
`registry.SlotAnchor`, `code.ImportTarget`, `doc.File`, `doc.Doc`, `doc.Page`, `doc.Chunk`, `deps.Package.<ecosystem>` — EIGHT per DL-214), while
`doc.Section` mints a locator (`builder/doc.rs:357`) and evicts correctly.

## 0-DEMOS. THE THREE MVP DEMOS — BLOCKER STATE, rows re-verified 2026-08-09

**Do not plan demo work without reading this.** The demos are not merely unstarted: **ALL THREE are
blocked**, and an earlier version of this section wrongly said two of three. Re-derive every cited
`file:line` before acting — they drift.

| demo | state | verified blocker |
|---|---|---|
| **A — CODE vuln** | **BLOCKED — and harder than B** | **The old "NOT blocked structurally" was WRONG and is REFUTED (DL-174).** SIX absent preconditions, byte-verified: no Python dep ecosystem (`hylla-ingest/src/surfaces/lockfile.rs:36-40` = Cargo/Npm/Pnpm only, no Python `ManifestParser`) · no out-of-corpus fetch (`hylla-cli/src/cmd/ingest.rs:68` = local path; RM9 deferred) · dep graph is WITHIN-CORPUS with ZERO recursion (`hylla-deps/src/nav.rs:1-12`) · SARIF ingest has ZERO production callers (`hylla-checks/src/sarif_ingest.rs:82`) and no advisory source, so the real JOIN (`hylla-deps/src/join.rs:246`) currently joins dep-DRIFT, not CVEs · zero code prompts reach production and Python's raw bage kinds fail `from_bage_kind` (`prompts/mod.rs:96`) · **needs D2.5 exactly as B does.** RUNTIME confirmation is RULED to happen OUTSIDE Hylla (DL-174) — RM19 stays deferred. |
| **B — PAPERS/fusion** | **BLOCKED — but CLOSEST, and its remainder is fully ruled** | `rg 'fusion::fuse' crates/*/src` → **ZERO call sites**; the engine never calls fusion. **SHIPPED 2026-08-09:** `hylla workflow run` (`hylla-cli/src/cmd/workflow.rs`), the `hylla-runtime` crate, `routes::to_harness_profile` (**D2-β's un-spawnable-rows blocker is CLOSED** — the old "hard-blocked on D2-β" text is obsolete), `audit.db` v3 + `AdmissionRecord`, `SpawnLineage`. **⚠ `hylla workflow run` is a DEFINITION LOOKUP, NOT EXECUTION** — the handler ends at `db.workflow_get(&id)`, and `crates/hylla-runtime/src/lib.rs` still has EMPTY `pub mod admission {}` / `pub mod run {}`. "The command exists" is true; "workflow run is shipped" is overstated. **REMAINING = FOUR named units, FULLY RULED (DL-186/187/188) and now SIZED in `docs/cascades/d2-5.md` (**32 nodes** — 23 build/probe + 9 QA/closeout; the "22" was wrong under any reading — across 4 lanes) —** `S5a` verify-capability · `S5b` fail-closed `admit()` · `S5c` route resolution across the 11 `AgentRoute` fields · `S8` engine composition. **PLAN DEFECTS OWED BEFORE DISPATCH — re-audited 2026-08-09, both are WORSE than this row said:** (1) `credentials` still has no declared source, and `d2-5.md:239` "resolved" it in the WRONG DIRECTION by citing DL-171 when **DL-188 is the later ruling** and persists the key NAME; additionally `SpawnCredentials::Subscription{auth_source}` needs an absolute path present in NEITHER `agent_routes` NOR `HarnessProfile`, and **api-key routes are structurally unspawnable post-D2-α** (`hylla-settings/src/harness.rs:364 env: BTreeMap::new()` ⇒ every settings-sourced profile has empty env ⇒ `MissingApiKeyEnv`), with no D2-γ edge anywhere in the plan. (2) The RISKY-evidence graph is cyclic in **FOUR** places, two of them length-2 self-deadlocks (`R1`↔`PR-R`, `R3d`↔`PR-R`). **⚠ DL-193 WIDENS THIS ROW: "then fusion wiring + papers corpus" UNDERSTATES IT — there is NO SUMMARY GENERATOR (`hylla-enrich` has no `hylla-llm`/`hylla-harness` dep), MCP sampling is absent repo-wide, and the OAuth leg is orphaned (`hylla-runtime` has zero reverse deps). Summaries + concept generation now route through spawned harness agents, so D2.5 gates them too.** Admission ruled **T1-strict** (DL-186). |
| **C — GRAPHIFY PARITY AND BETTER** | **BLOCKED — but only on BUILD now** | **Rename SHIPPED** (`ConceptGroup`, DL-173, `46c695f8`); the old row's "un-renamed" and "R2/R3/R4 UNRULED" are BOTH obsolete. **ALL FOUR rulings are CLOSED** (DL-173: R2 = Infomap/map-equation, R3 = significance not load-bearing for MVP, R4 = γ declared fail-loud; R1 = imports-weighted, DL-149). Remaining blocker is real build effort: **ZERO topological detection exists** — verified no Louvain/Leiden/modularity/Infomap/SBM anywhere; the only graph algorithm in-tree is Tarjan SCC condensation in `hylla-enrich`. **KNOWN COST: Infomap's Rust availability is bad (404 repo / alpha-only) ⇒ likely FFI or from-scratch.** |

**Consequence for sequencing: ALL THREE are blocked, and demo A is NOT the startable one** — the
earlier claim to that effect is deleted, not softened.

**THE CRITICAL PATH IS SHARED, and this is the single most useful fact in this file:**
**EMB2 + D2.5 + PR1a sit under EVERY demo, C included.** A second earlier claim — that "C is the only
one whose remaining work is purely additive and needs no other unit" — was **REFUTED by this file's
own §2/§3/§4**: §2 states EMB2 BLOCKS THE DEMOS; §3 states the demos run through REAL Hylla workflows
(⇒ D2.5); §4 states PR1a is BLOCKING and **re-ingest IS required** (so "the corpus already exists" is
also false). **Finish the shared path before choosing a demo — the choice matters less than it
appears.** D2.5 additionally gates A and B specifically. See §0-NOW.

## 0. WHAT HYLLA IS FOR — read this before scoping anything

**Hylla finds GROUNDING MOMENTS: verifiable connections between previously disparate bodies of
information.** A cancer paper ↔ coral reef growth ↔ a result in topology. Everything else is how we
get people to look. Full thesis, including the concept-prompt requirement that makes it possible at
all: **`/Users/evanschultz/Developer/hylla/hylla/GROUNDING_MOMENTS.md`** (bare dir, deliberately not
in git). **Every agent running an e2e demo MUST be given that file's content in its dispatch.**

- **Concepts are DELIBERATELY vague** — LLM-driven, esoteric, cross-domain-capable. That looseness is
  what makes a panda-behaviour ↔ coral-growth parallel expressible. Vague in MEANING, exact in
  IDENTITY. A concept extractor emitting crisp domain-local nouns produces a taxonomy, and taxonomies
  never surprise anyone.
- **Communities are the genuine graph-theoretic layer**, and they GROW AND CHANGE AS CONCEPTS DO.
  Neither half alone yields a grounding moment.
- **Sold on** GDD (an IDE for LLMs), the harness-of-harnesses context reduction, workflow
  flexibility, graphify parity. **Actually is** the grounding-moment engine.

**Apply `HYLLA.md` §1's first rule — it is stated there and nowhere else.** What belongs HERE is the
consequence: **the CODE does not conform yet, and that gap IS the work.** If a unit you are about to
build would compile in a workflow, fusion, taxonomy, hook, tool, or isolation policy: STOP, it is
wrong. Current violations are inventoried in §4b.

## 0-NOW. PROPOSED sequencing — **SUSPENDED BY §0-STOP; DO NOT DISPATCH FROM THIS SECTION**

> **⚠ MANDATE CONFLICT, RESOLVED 2026-08-09.** §0-STOP forbids planning until the claim sweep is
> signed off; this section said "DO THIS NEXT" and ordered dispatches. A session reading top-down
> hits STOP first, but **HYLLA.md:19's read-first pointer named §0-NOW**, so a session obeying the
> constitution landed here and never saw the mandate. HYLLA.md:19 now names §0-STOP first, and this
> banner closes the other half. **Everything below is PROPOSED, not ACTIVE.** It also predates
> DL-199 (doc eviction), which changes the ordering it recommends — re-derive before acting.

### (superseded framing retained for its reasoning) depth-first on ONE demo

**READ THIS BEFORE PLANNING ANYTHING.** The 2026-08-09 session shipped ~36 commits — renames, schema
v11, secret elimination, wire reprojections, disk tripwire — and moved **ZERO demos to green**.
All of it was necessary; none of it converged. **Breadth-first enforcement generates more
enforcement.** The failure mode to avoid is another wave of correct hygiene that leaves the demos
exactly one wave away.

**RECOMMENDED: drive DEMO B depth-first.** An orchestrator first recommended C and QA **REFUTED the
reasoning**; the corrected case is recorded here because the refuted version was arithmetic-shaped and
persuasive.

- **B's remainder is FOUR NAMED units — `S5a` (verify capability), `S5b` (fail-closed `admit()`),
  `S5c` (route resolution), `S8` (engine composition) — and as of 2026-08-09 they ARE ruled AND
  sized.** The earlier "exists only in a planner report / nothing for D2.5 in `docs/cascades`" text is
  **OBSOLETE: `docs/cascades/d2-5.md` now exists** as the plan of record — 22 nodes across four lanes,
  every node carrying `prod_lines`, `fixture_sites`, and a `[F]`/`[C]`-justified `blocked_by`. The
  three developer questions are **CLOSED** (DL-186/187/188). **Two defects in that plan are OWED and
  must be fixed before lane R or lane A dispatches** (doc-QA, BLOCKING/MAJOR): `R2a`'s 8 columns
  supply no source for `AgentRoute.credentials` while `R3d` asserts all 11 fields are non-defaulted;
  and the RISKY-**evidence** graph is cyclic (`A4b` needs `PR-A`; `PR-A` is blocked_by `S8d` ← `S8c` ←
  `A4b`) even though the `blocked_by` DAG itself is acyclic.
  **⚠ AND DL-193 WIDENED B: there is no summary generator at all** (see the DL-193 bullet in §2), so
  D2.5 now gates summaries and concept generation as well as fusion.
  C's blocker still sits behind an UNSIZED RESEARCH FORK (FFI-to-C++ vs from-scratch map equation,
  dragging in HYLLA.md §2 dependency policy). **B remains recommended — now more strongly, because
  D2.5 amortizes across summaries, concepts, fusion, and demo A simultaneously.**
- **B amortizes; C does not.** §0-DEMOS: D2.5 is a shared prerequisite for **A and B**. C's work
  amortizes across zero other demos.
- **Parity is the FLOOR, not the differentiator** (HYLLA.md §1). §0 below: Hylla *actually is* the
  grounding-moment engine. Going depth-first on the floor while the differentiator stays unbuilt is
  arguably the same failure mode this section exists to escape.
- **C needs MORE than the algorithm anyway:** §2's Community block requires an **edge-ablation
  comparison** before the cross-file figure can be claimed in any paper.

**✅ ALL THREE D2.5 DEVELOPER RULINGS ARE CLOSED (dev, 2026-08-09) — DL-186 / DL-187 / DL-188.**
S5a/S5b/route resolution are now dispatchable. What was ruled:
1. **DL-186 — admission is T1-STRICT and `SPEC.md:3043-3048` is SUPERSEDED** (the SPEC paragraph is
   amended in place and cites the ruling). Capability ALWAYS; **no top-level branch**, because probe
   D2.5-P2 measured that no unforgeable child-side signal exists — the branch was forgeable by
   construction. **⚠ T1's unforgeability rests on the TOOL ALLOWLIST, not on the `settings.db` row —
   every implementing surface must say so in rustdoc or the design only LOOKS like security.**
   **NOT YET IMPLEMENTED:** `crates/hylla-cli/src/cmd/workflow.rs:51` still declares
   `pub capability: Option<String>`; making it required is in scope.
2. **DL-187 — `S5a`'s read surface is a NARROW TYPED LOOKUP in `hylla-audit`** (capability hash →
   lineage, **already-typed scalars, never a serde round trip of a stored blob**). `audit.db` stays
   the single source of admission truth. Shaped around DL-169: every error path names COLUMNS, never
   values, locked by a test that `format!("{err:?}")` on a malformed row carries no row content.
   **OWED:** `crates/hylla-audit/src/lib.rs:784`'s *"Write-only by design"* docstring must be
   corrected by the droplet that adds the read, not left contradicting the code.
3. **DL-188 — `AgentRoute` binds from a PERSISTED `agent_routes` declaration in `settings.db`**,
   keyed by `agent_type`, type-checked on load, **fail-loud on any missing field**. The rejected
   alternative (derive each field from an existing surface) would have made every binding a
   compiled-in convention, which HYLLA.md §1 forbids. `AgentRoute`'s own docstring
   (`hylla-harness/src/workflow.rs:81-86`) already stated this intent; only the persistence was
   missing (`rg … crates/hylla-settings/src` → **0**). DL-172 and DL-176 stand. `credentials` is
   NON-serialized with a redacted `Debug` — the declaration stores the key NAME, never the value.
   **This adds a `settings.db` migration at SCHEMA_VERSION 11+, which DL-179 makes its own hazard
   class** (survivor probe, `TransactionBehavior::Immediate`, crash-replay test).

**THE "C has exactly ONE dependency" CLAIM WAS FALSE and this file refuted it.** §2 states
"EMB2 … BLOCKS THE DEMOS"; §3 states the demos run through REAL Hylla workflows (⇒ D2.5); §4 states
PR1a is BLOCKING and **re-ingest IS required** (so "the corpus exists" was also wrong). **Whichever
demo is chosen, EMB2 + D2.5 + PR1a are on the path.** That is the actual critical path — it is
SHARED, not demo-specific, which is the strongest argument for finishing D2.5 next regardless.

If C is chosen anyway, its first node is RESEARCH, not build: DL-173 ruled R2 = Infomap / map
equation and **`SPEC.md:1497-1498`** records its Rust availability as bad (404 repo / alpha-only).
Size it before committing — "plausibly modest" is exactly the class of estimate this session got
wrong repeatedly.

**PROCESS FIXES OWED — encode in `docs/CASCADE_METHODOLOGY.md`, they are not optional hygiene.**
The 2026-08-09 orchestrator defects clustered into THREE shapes, each with a concrete rule:
1. **Inferred over a correct document.** (harness split; "shape already matches"; a false docstring
   shipped; a developer ruling requested on a false premise.) **RULE: every brief premise carries a
   `file:line` OR is labelled `UNVERIFIED — verify first`. No premise stated bare.**
2. **Costed prose and fixtures at ZERO.** (Repeatedly; every over-budget droplet cited this cause.)
   **RULE — and note Sol rejected the first rewrite for summing incompatible units (production LOC
   plus a COUNT of tests), so this states TWO separate numbers rather than one sum:**
   a planner declares **(a) `prod_lines = code + rustdoc`**, which is the figure DL-143's hard 100
   governs, and **(b) `fixture_sites` = the number of EXISTING test locations the change invalidates,
   produced by a stated `rg` whose exact invocation appears in the droplet.** They are reported
   separately and never added. **DL-143 is unchanged** — it still caps PRODUCTION LOC and excludes
   tests. `fixture_sites` exists so a planner stops pricing a 12-fixture migration at zero, not to
   move the cap. A droplet whose `fixture_sites` dwarfs its `prod_lines` is a re-cut candidate; that
   is a judgement, not a threshold.
3. **Reasoned about concepts, not callers.** (TWO backwards cascade edges: `C/D/F4 blocked_by B`, and
   `F2/F3 blocked_by F4`.) **RULE, CORRECTED after Sol showed the first draft conflicted with the
   methodology: an edge must be justified by EITHER an enumerated call-site table OR a shared-file
   collision — and the droplet must SAY WHICH.** The naive form ("edges follow callers") contradicts
   `docs/CASCADE_METHODOLOGY.md:334` — *"Planners MUST set static `blocked_by` whenever sibling
   droplets share a file or a crate"* — and would have deleted legitimate edges like
   `EMB2-A-const blocked_by J4`, which exists precisely because both edit `embedding.rs`.
   **The defect was never "edges from files"; it was edges from NEITHER, asserted from conceptual
   dependency.**

**FE EVIDENCE — TWO lenses, TWO corrections, and the SECOND reversed the FIRST. Read all of it before
"fixing" anything.** §9 requires Playwright vs a real backend, and the 2026-08-09 session reported
`NOT EXECUTED` for the harness settings surface.

**Round 1 — an orchestrator diagnosed** "Tauri APIs called UNGUARDED AT MOUNT throw and tear down the
React root", naming `useWindowFocus.ts:12`, `useWindowTitle.ts:45`, `settings/store.ts:19`, `ai/lib/*`.
**Round 2 — an Opus lens ran the spec, saw the root RENDER, and declared the mechanism refuted.**
**Round 3 — Sol showed round 2 OVERSHOT (BLOCKING).** The spec **installs a Tauri mock BEFORE
mounting** and says so itself (`settings-harness.spec.ts:22-29`: *"ThemeProvider / preferences store
call `window.__TAURI_INTERNALS__` unconditionally on mount, so a bare Chromium tab would throw"*).
Sol re-ran WITHOUT the mock and captured real throws:
`TypeError: Cannot read properties of undefined (reading 'metadata')` at
**`getCurrentWebviewWindow`, `app/src/settings/SettingsApp.tsx:149`**; an unhandled rejection from
`LazyStore.entries` at **`app/src/modules/settings/store.ts:361`**; and `getCurrentWindow` at
**`app/src/settings/main.tsx:22`**.

**THE SETTLED TRUTH, all three rounds reconciled:**
- **The MECHANISM is REAL** — unguarded Tauri access at mount does throw on the settings tree.
- **The FILE LIST was WRONG in both round 1 and round 2.** The actual sites are
  `SettingsApp.tsx:149`, `settings/main.tsx:22`, `settings/store.ts:361` — **none of which either
  earlier round named.**
- **Round 2's sub-claims stand where they were narrow:** `LazyStore` is async-only and yields
  rejections, not sync throws; `useWindowFocus`/`useWindowTitle`/`useAppCloseGuard` are on the
  `index.html` tree, not settings; `store.ts:19` is an import, not a call site. **What did not stand
  was the CONCLUSION drawn from them** — "zero named mechanisms are on the path" was true, and
  "therefore the diagnosis is refuted" did not follow.
- **The spec passes because it MOCKS.** That is legitimate for the spec, but **"the settings surface
  renders in a browser without Tauri" is FALSE.** Do not cite the green spec as evidence for it.

**THE ACTUAL ROOT CAUSE — two things, both real, neither architectural:**
1. **The orchestrator never supplied a live devserver.** §9 requires orch to pass the live-backend URL
   into FE spawns; it did not, so `route.fetch()` to `127.0.0.1:4952` failed. **This is a dispatch
   defect, not a product defect.**
2. **`app/tests/e2e/settings-harness.spec.ts` IS STALE W.R.T. D2-β.** It fills
   `harness-field-prefix` and `harness-field-headless_cmd`; the shipped UI renders
   **`harness-field-argv`** (`app/src/settings/sections/HarnessSection.tsx`). **The prescribed
   "guard the call sites" fix would NOT have made this spec pass.** ← fix this first.

**GUARDING IS NEEDED — but only at sites proven by an executed failure, never by inference.**
`rg -n 'getCurrentWindow\(\)|getCurrentWebview\(\)|new LazyStore' app/src --glob '!**/*.test.*'`
returns **22 sites in 16 files** (an earlier count said 13 files — the site count was right, the file
count was not). `isTauriRuntime()` (`app/src/lib/hylla/transport.ts:105`) and `client.ts:564` are
confirmed real and are the right probe.
**START WITH THE THREE SOL PROVED**, since those are the ones with a captured stack:
`SettingsApp.tsx:149`, `settings/main.tsx:22`, `settings/store.ts:361`. **Then decide deliberately
whether browser-mode rendering is even a GOAL** — if the settings surface is Tauri-only by design,
the honest answer is that its Playwright evidence comes from a mocked shell and the doc should say so,
not that 22 call sites need guarding. **That is a product question, not a QA finding.**

**MAKE THE EVIDENCE MANDATORY:** FE acceptance requires three RETAINED
`.playwright-mcp/<droplet>-<viewport>.png` artifacts + a console-error assertion, and **orch MUST
supply the live-backend URL** (its failure to do so is root cause 1 above).

**✅ A REAL PRECEDENT NOW EXISTS — use it as the template.** Droplet `D2β-5` (`ad5fd203`) repaired the
stale spec and ran it GREEN **9/9 across all three configured projects** against a self-built
devserver on `127.0.0.1:4952`, with **artifacts verified on disk by `ls -l`**:
`app/.playwright-mcp/d2b-5-{1280x800,768x1024,375x667}.png` (42K / 50K / 36K). The builder OPENED one
and confirmed it renders the real harness section with seeded rows, **not an empty state** — an empty
render is the false-PASS this rule exists to catch. It also asserted `collectConsoleErrors`
(`console.error` + `pageerror`) `toHaveLength(0)` per project, and locked the embedded-space argv
round trip (3 elements, never 4) at BOTH the backend (`GET /harness`) and the UI, after a reload.
**Earlier claims of "12/12 with retained screenshots" (CG-8) left ZERO artifacts** — HYLLA.md §9:
*a claimed measurement with no retained artifact is not evidence.*
**Known pre-existing, out of scope, visible in all three shots:** a `role=alert` reading *"Theme
authority unavailable: Malformed theme authority snapshot"* (`app/src/modules/theme/ThemeProvider.tsx:322`),
caused by the suite's stub Tauri store answering `plugin:store|get` with `[null,false]`. It is a MOCK
artifact in the settings shell, not the harness surface — which is why FE assertions must be SCOPED to
the component under test (`getByTestId("harness-section")`), never to an unscoped page-wide alert count.

## 1. LIVE STATE

- **CI: re-derive it, never quote it from here.** `git rev-parse --short HEAD` AND
  `gh run list --limit 5 --json conclusion,headSha,name`. As of 2026-08-09 both `88e3a07f` and
  `7bd7e374` concluded **ci = success**. **`ci` and `coverage` are DIFFERENT WORKFLOWS and conflating
  them has already caused a false claim here:** `coverage` is **nightly SCHEDULED**, not
  push-triggered — check it separately with `gh run list --workflow coverage`, and do not read a green
  `ci` as covering it. **Never read any bullet here as "HEAD is green", and never treat a shell exit
  code as the verdict** (ARTICLES.md B5 #1).
- **SIBLING REPO `lagom` HAS UNCOMMITTED WORK — `/Users/evanschultz/Developer/hylla/lagom/main` @
  `5c7ac1a`.** Two modified files (`crates/lagom-core/src/policy.rs`,
  `crates/lagom-proxy/src/lib.rs`), `just ci` GREEN (90 core / 33 config / 28 proxy / 21 cli / 18
  roundtrip, 0 failed; plus `tests/e2e_real_upstream.rs` reporting 1 IGNORED — a named skip, not a pass). **LAGOM'S GOVERNANCE APPLIES THERE, NOT HYLLA'S:** its own `CLAUDE.md`,
  `CASCADE_METHODOLOGY.md`, `SPEC.md`; gate is `just ci`; droplet budget ≥3 symbols / >80 LOC / >3
  files; **NOBODY BUT THE DEVELOPER RUNS GIT THERE.** See §9.
- **Unpushed:** re-derive with `git rev-list --count origin/main..HEAD`. Never quote a number here.
- **Graphify metrics are VOLATILE — re-derive from `graphify-out/graph.json` immediately before use;
  never quote a figure from this file.** A snapshot taken 2026-08-08: 16,218 nodes, 42,880 links, 716
  communities, 360 of them spanning multiple files. **The edge key is `links`, NOT `edges` — reading
  `edges` yields nothing, which is NOT the same as no edges.** Rebuilds on commit; refresh BEFORE
  dispatching any drop (`docs/CASCADE_METHODOLOGY.md` §11.1).
- **Memory layer:** 6 live entries (corrected 2026-08-09; three behavioural entries were added
  2026-08-09 — `compression-introduces-errors`, `audit-streams-not-self-reports`,
  `verify-dont-infer-over-correct-docs` — plus `grounding-moments-thesis`, `embeddings-always-required`,
  `sqlite-count-star-vector-hazard`) at
  `~/.claude/projects/-Users-evanschultz-Developer-hylla-hylla/memory/`.
- 13 `cas_*` agents; `/cascade` skill at `main/.claude/skills/cascade/SKILL.md`.

## 2. THE BUILD ORDER

### D2 — the MVP blocker, SPLIT into four drops (DL-160)

**"ZERO production callers" IS CORRECTED FOR `hylla-harness` ONLY (DL-171, probe D2.5-P1). The ENGINE has zero PRODUCTION callers (its own tests and `hylla-harness/tests/workflow_spawn_live.rs:267`, `workflow_spawner_live_binary.rs:217` do drive it) — `HYLLA.md`'s hylla-workflow row remains true about `hylla-workflow` itself.**
`hylla-harness/src/workflow.rs:224` `WorkflowAgentSpawner` (`impl AgentSpawner` at `:257`) is a
**COMPLETE production spawner** — RunDir isolation, lagom mint + re-verify, promote-to-`audit.db`,
cancel bridging. It has zero PRODUCTION callers — the two live-spawn tests above are its only drivers — which is different. **`Engine` + that spawner composed END TO
END with ZERO production LOC changed**, verified by a real promoted `audit.db` row. **The gap is
route resolution + admission, NOT engine or transport work — anyone planning D2.5 as an engine
change is planning the wrong unit.** Constraint found by the same probe: the wiring SHOULD be a NEW CRATE — `hylla-harness` has no
`hylla-settings` dep, `hylla-workflow` does not re-export `SettingsDb`, and NOTHING in the workspace
depends on `hylla-harness`. **This is a LAYERING RULING, not a compile constraint** —
`hylla-harness/Cargo.toml:3-4` states the no-dep rule as policy ("typed serde boundary instead"), and
`hylla-settings` does not depend on `hylla-harness`, so adding the edge WOULD compile.
`docs/DEFERRED.md:181` names that alternative.

- **D2-α — schema v10 + SECRET ELIMINATION. ✅ DONE 2026-08-08, CI-green, both QA lenses satisfied.**
  Shipped: `aa601c19` preflight on BOTH write paths · `fcd32ffb` read projection · `d6066eea` name
  harvest · `2f1d2edc` guarded DROP · `6191e7fb` checkpoint · `d7ccf25a` atomic v10 unit ·
  `b07e6fa6` the permanent byte-grep CI lock · `4b4713c9` marker-decode leak fix · `43e43358` secure_delete verified on every connection (LOAD-BEARING — HYLLA.md names secure_delete=ON, not the checkpoint, as what actually erases).
  **Both lenses FAILED the first attempt and found DIFFERENT defects (DL-170):** Sol found DL-169
  RECREATED 19 lines below its own fix (`migrate.rs:422` decoded the prior marker as
  `Vec<String>` with `?`, leaking the value into a `SettingsError` AND aborting migration, leaving
  the secret on disk); the Opus proof twin found the chain had never built its central deliverable —
  all v10 tests ran `:memory:`, so nothing greped the real DB files. **Residuals, do NOT read this
  as blanket secret elimination:** freelist pages from pre-v10 `UPDATE`s are untouched (no `VACUUM`);
  the `migration.v10.env_dropped` marker row is user-writable and a pre-existing STRING is
  indistinguishable from a harvested name; parse boundaries outside `hylla-settings` are UNAUDITED
  (DL-169). Named follow-up: have `setting_set` REJECT writes to reserved `migration.*` keys.
- **D2-β — `argv` + `name` PK. ✅ DONE 2026-08-09, schema v11, all four transports green.**
  `hylla-settings` 115/115 · `hylla-fe-api --features devserver` **43/43** (28 without the feature —
  the count depends on the feature set, so always state which) · Tauri 360/360 (2 leaky) ·
  TS 654 passed / **3 SKIPPED** / 657. **"Green" here means vitest + cargo ONLY — the browser e2e for
  the harness surface is STALE AND FAILING** (`settings-harness.spec.ts` fills
  `harness-field-prefix`/`-headless_cmd`; the shipped UI renders `harness-field-argv`). See §0-NOW.
  Every leg locks `argv`
  against shell-splitting with an embedded-space element (`["claude","-p","two words"]` stays 3).
  DL-179's data-loss bug is now a PERMANENT crash-replay test that goes RED with
  `F3: harness_profiles PERMANENTLY LOST`. DL-178's divergent-`headless_cmd` refusal is executable.
  **⚠ THE TYPE COLLAPSE DID NOT HAPPEN, and the earlier "canonical type lives in `hylla-settings`"
  placement is SUPERSEDED by DL-183.** `hylla-harness/src/profile.rs:120-157` **STILL declares the
  4-way split** — `prefix: Vec<String>`, `cmd`, `headless_cmd`, `args`. Only `hylla-settings` was
  converted. **`HYLLA.md` §1's `split prefix/cmd/headless_cmd/args (profile.rs)` pending-defect
  bullet REMAINS OPEN and is CORRECT** — an orchestrator inferred otherwise and shipped a false
  docstring for it (since corrected). **DL-183 ruled LAYER-ABOVE:** the conversion lives in
  `hylla_runtime::routes::to_harness_profile`, NOT a new leaf crate. Argv-izing `hylla-harness`
  (≫100 prod LOC across 8 files + 3 insta snapshots) remains independently valuable and unclaimed.
- **D2-γ — placeholder substitution AND ENFORCEMENT** (`${RUN_DIR}` form, `$${` escape), plus the
  adapter argv rewrite. Hylla must verify every REQUIRED placeholder was declared and hard-fail —
  substitution alone is the half §1 forbids.
- **D2-δ — wire surfaces:** devserver, Tauri, FE/TS.

**ONE production entry point for `hylla-workflow`:** a shared wiring crate, with `hylla workflow run`
as the FIRST caller; MCP second. G12 does NOT require MCP triggering. Spawn containment is spec'd at
`SPEC.md` §14.2.1 — enforced at workflow ADMISSION, not only at `AgentSpawner`, because a fresh CLI
process otherwise resets lineage to depth 0.

**D2.5 — WHAT LANDED 2026-08-09 (crate `hylla-runtime`), and what is left.**
DONE: `audit.db` schema **v3** + `workflow_admissions` · `AdmissionRecord` + `record_admission`
(duplicate `workflow_run_id` → typed error, NEVER overwrites — mutation-tested) ·
`SpawnLineage` + `EngineError::MissingSpawnLineage` (`hylla-workflow`) · the `hylla-runtime` crate ·
`routes::to_harness_profile` (settings row → spawnable harness profile, argv round-trip locked
through the REAL `SpawnRequest::from_profile`, all five field forks tested) · `hylla workflow run`
wired into the CLI command tree + `--json` report.
**LEFT: admission itself (`S5a` verify capability, `S5b` fail-closed `admit()`), route resolution
across all 11 `AgentRoute` fields, and engine composition (`S8`).**
**ADMISSION IS RULED T1-STRICT (dev, 2026-08-09):** `hylla workflow run` REQUIRES a capability;
there is **no top-level branch to fall into**. Probe D2.5-P2 measured that NO unforgeable child-side
signal exists — `env_clear()` is total, cwd/env/ppid are all child-settable, the RunDir is not
confinement (child read AND wrote outside it via `../../..`), and T1's unforgeability rests on the
TOOL ALLOWLIST, not on the `settings.db` row. **Document that dependency or it "looks like security".**
`pin_tools` is ruled built IN-PROCESS in `hylla-runtime` (DL-176) with WF5C later becoming the single
source and that constructor DELETED — that deletion is owed.

### GENERATION ARCHITECTURE — how Hylla is SUPPOSED to produce summaries and concepts, and what is actually missing (DL-193, 2026-08-09)

**READ THIS BEFORE SCOPING ANY INGESTION, ENRICHMENT, OR CONCEPT WORK.** Every fact below was
byte-verified or `cargo tree`-verified on 2026-08-09. This section exists because the orchestrator's
own status tables covered embeddings and silently omitted everything else that needs a model — the
developer caught it.

**The ruling is DL-193 and is stated in `HYLLA.md` §1 — not restated here.** It adds no design; it
makes the code match the ratified one. **CURRENT VIOLATION, re-derived 2026-08-09: production
concept analogy still generates through `ChatModel`.** `crates/hylla-mcp/src/tools/concepts.rs:766-768`
builds `OpenAiCompat` + `ChatAnalogyJudge` (the `#[cfg(test)]` boundary in that file is at `:952`, so
this is production), and `crates/hylla-concept/src/analogy/verdict.rs:206` calls
`self.chat.generate(&prompt)`. Any doc sentence saying generation *runs* through harness agents is
FALSE today; DL-193 is a target.

#### AUTH — **FOUR** disjoint systems, and only one can do OAuth

**⚠ CORRECTED 2026-08-09. This table said THREE and listed three. DL-193 was itself corrected from
THREE to FOUR (`MVP_DECISIONS_LOG.md`: "the orchestrator missed … `hylla-settings::ApiAuthMode`,
and the omission hid a real defect") — and this summary reproduced the error the ruling was
corrected to remove, which dropped the defect below.**

| crate | type | modes | OAuth? |
|---|---|---|---|
| `hylla-llm` | bare field `api_key: Option<String>` (`openai_compat.rs:32-36`) | token, or nothing | **NOT REPRESENTABLE** |
| `hylla-config` | `ProviderAuthMode` (`providers.rs:69-77`) | `None \| ApiKey` | no |
| `hylla-harness` | `AuthMode` (`profile.rs:49-65`) | `Subscription \| ApiKey \| None` | **the ONLY one** |
| **`hylla-settings`** | **`ApiAuthMode`** (`harness.rs`, `parse` ~`:76-84`) | **`subscription \| api_key` — NO `none` arm** | persistence side |

**THE DEFECT THE OMISSION HID: `AuthMode::None` IS UNREPRESENTABLE IN `settings.db`.**
`hylla-harness::AuthMode` has three variants; `hylla-settings::ApiAuthMode::parse` has arms for only
`subscription` and `api_key`, so `"none"` round-trips to `SettingsError::CorruptRow`. **A declared
authless harness — local Ollama, LM Studio, any no-auth endpoint — cannot be persisted.** That is a
HYLLA.md §1 enforce-the-declaration violation: the user declares something valid and Hylla cannot
store it. Re-derive the exact line numbers before acting; this is a named, unowned code fix.

**AND THE OAUTH LEG IS ORPHANED:** `cargo tree --workspace -i hylla-harness` → only `hylla-runtime`;
`cargo tree --workspace -i hylla-runtime` → **ZERO reverse deps**. `hylla-cli`/`hylla-mcp`/
`hylla-fe-api` do not depend on `hylla-harness` at all. `hylla-runtime`'s `admission`/`run` are empty
braces. **Nothing in Hylla can spawn an agent.** `default_claude()` — the subscription-authed profile
— has zero production callers.

**⚠ THE `--bare` TRADE, ruled 2026-08-07, is load-bearing and easy to re-break.** `claude --help`:
under `--bare`, *"Anthropic auth is strictly `ANTHROPIC_API_KEY` or `apiKeyHelper` via `--settings`
(OAuth and keychain are never read)"*. So `--bare` **disables OAuth**. It was REMOVED from
`default_claude` so subscription auth works at all — at the documented cost
(`defaults.rs:67-69`) of losing `~/.claude` / `CLAUDE.md` / `.mcp.json` / hooks / skills / plugin
auto-discovery suppression. **A subscription-authed agent spawned today INHERITS the user's
`~/.claude` context.** `defaults.rs:71` states it plainly: *"What remains today is config ROUTING,
NOT zero-inheritance."* A guard test (`no_subscription_default_combines_bare_with_subscription_auth`)
prevents a future default from silently reintroducing the contradiction. **Replacing that suppression
by non-auth-breaking means is a NAMED FOLLOW-UP that is not done.**

**⚠ DL-189 — A BLOCKING DESKTOP DEFECT THIS FILE PREVIOUSLY OMITTED ENTIRELY.** `grep -i 'panic\|init_state\|DL-189' docs/HANDOFF.md`
returned NOTHING before 2026-08-09, while §4's "VERIFIED LIVE DEFECTS" listed 17 items and skipped
it. `app/src-tauri/src/hylla.rs:329-332` — `init_state()` does
`block_on(build_state_with(None)).expect(...)`, registered at `lib.rs:198` via `.manage(...)`.
**Once EMB2-F3-r makes an absent `[models.embed_content]` a typed reject, EVERY desktop install
without that declaration panics at setup**, and in a bundled `.app` stderr is invisible — the user
gets a window that never appears and zero diagnostic. Dev-ruled **BLOCKING, explicitly NOT deferred
behind EMB2**, and it OWES A NAMED DROPLET (fallible Tauri setup + a user-facing error surface).
**A session reading §0-NOW and dispatching F3-r without this ships a silent non-launch.**

#### WHAT DOES NOT EXIST AT ALL
- **NO SUMMARY GENERATOR.** `cargo tree -p hylla-enrich --edges normal --depth 1` shows **no
  `hylla-llm` and no `hylla-harness`**. The crate is gate + queue + CAS-write only. Hylla ACCEPTS
  summaries via `hylla_submit_summary`; the text must come from an agent the user drives themselves.
  `rg 'AgentSpawner|SpawnRequest|HarnessProfile'` in `hylla-enrich` → **zero**.
- **MCP SAMPLING IS ABSENT.** `rg 'sampling|create_message|CreateMessageRequest' --type rust` →
  **zero, repo-wide.** HYLLA.md's "MCP sampling = optional fast path" describes nothing that exists.
- **`packaging/lagom/enrichment.toml` declares the sealed 5-tool allowlist for an enrichment fleet
  and has NO SPAWNER TO CONSUME IT.**

#### PROMPTS — two systems, and the wrong one is wired

| | system A | system B |
|---|---|---|
| where | `hylla-llm/src/prompts/mod.rs`, 343 LOC | `settings.db` `prompt_templates` (`hylla-settings/src/migrate.rs:76-82`) |
| key | `PromptKind` — node-type × action ✅ | `PRIMARY KEY (node_type, action)` ✅ |
| bodies | **hardcoded `&'static str`**, one version tag `V = "v0.1.0"` | user rows |
| editable | ❌ | FE ✅ (`devserver.rs:527,947,994`; `settings_cmds.rs:264-353`) / **orch MCP ❌** (0 prompt hits across all 35 live tools) |
| **readers on a model path** | **1 of 19** | **ZERO** |

**HYLLA.md's prompt claims are HALF TRUE.** Key shape ✅ and no-generic-fallback ✅
(`PromptError::UnknownNodeType`, test passes). **"Persisted in settings.db" and "editable" are FALSE
in effect** — the table exists, the FE can edit it, and **nothing ever reads it.**
**The only production consumer of any template is `analogy/verdict.rs` using
`PromptKind::AnalogyJudge`** — and it is reachable only via the authless path below. HANDOFF's
long-standing *"zero code prompts reach production"* is CONFIRMED.

**MECHANISM OWED (DL-193 consequence 5):** give `prompt_templates` a reader on the model path, and
decide whether system A becomes the seed-on-first-run DEFAULTS for system B (the obvious shape:
compiled defaults seed the table, the table is what is read, FE + orch MCP edit the table).

#### THE AUTHLESS CONCEPT PATH — the one place Hylla drives a model today
`crates/hylla-mcp/src/tools/concepts.rs:766-767` builds `OpenAiCompat::new` **twice** — `api_key:
None` (`openai_compat.rs:53`) and **no timeouts** (`:49-50`, `TIMEOUT-GUARD-EXEMPT`; doc `:40` reads
*"E8-OWNED, UNBOUNDED — do not use on any new path"*). Note the asymmetry: `embed_algo_id` routes
through `resolve_algo_model` + `build_embed_guard`, while **`judge_model` / `judge_base_url` are RAW
CALLER STRINGS with no config resolution, no guard, no auth.** `hylla_link_corpus` is registered
(authority class `C`) and reachable over MCP, so it can only talk to a local/authless endpoint.
**DL-193 SUPERSEDES this path rather than patching it** — the judge moves onto a spawned agent, which
means `ChatAnalogyJudge<C: ChatModel>` (`analogy/verdict.rs:151`) + `handlers/link.rs` is an **owed
refactor**, not a config fix.

#### ALGO / MODEL TIERING — the mechanism is right, the coverage is one
`models.<algo_id>` — **`algo_id` is a free `&str`, not an enum** (correctly §1-compliant; nothing
hardcoded). Resolver `resolve_algo_model` (`hylla-config/src/models.rs:474`), probe inventory
`algo_probe_keys` (`:625`), seven leaf fields (`MODEL_ENTRY_LEAF_FIELDS`, `:607`): `model`,
`reasoning_effort` (low|medium|high|xhigh), `max_input_tokens`, `embedding_dim`, `tokenizer`,
`fallback_policy` (resummarize|split|reject), `margin`.
**`models.rs:5`'s own doc names `dm_llm`, `summarization`, `concept_extraction` as intended algos —
none is a defined constant, and `rg 'resolve_algo_model(' crates/ | grep -v tests` shows EVERY
production resolution is `embed_content`.** `summarize` / `concept_extract` / `analogy_verdict`:
no constant, no resolution site, no caller. The concept judge bypasses tiering entirely.
**⚠ NODE-TYPE AND ALGO COVERAGE IS BEING MEASURED — see the in-flight probe.** Known so far:
`PromptKind` covers `Code(10)` + `Paper(4)` + `Concept(3)` + `EmbedInput` + `AnalogyJudge` = 19, and
**`document` / `book` / `ebook` axes DO NOT EXIST** though G12's PR1a/b/c requires them. The
developer's standing question — *"even for code there should probably be more than 10 types"* — is
open pending that measurement; `"enum"` currently COLLAPSES into `StructOrClass`, which is at least
one known conflation.

#### WHAT MUST BE BUILT FOR INGESTION TO WORK AS INTENDED (the minimal set)
1. **`hylla-runtime::run`** — the assembly site joining `Engine` + `WorkflowAgentSpawner` + audit.
   Self-named "the D2.5 gap" at `hylla-runtime/src/lib.rs:35-36`. **Prerequisite for everything else
   here**, which is why D2.5 now gates summaries, concepts AND fusion simultaneously.
2. **An algo → harness-profile ROUTE** so an enrichment or concept run selects a declared profile.
   Same `agent_routes` surface DL-188 ruled — but it **must cover hylla-INTERNAL agents**, not only
   workflow agents. That widening is owed and is not in `docs/cascades/d2-5.md` today.
3. **Agent setup per spawn** — RunDir + generated `settings.json` + lagom-gated MCP config + seeded
   agent-protocol skill (SPEC §6.14). The seeding machinery exists in `hylla-harness`
   (`SeededRunDir`, `seed_extra`, `ExtraSeedFile`); **the system prompt / task text comes from
   `AgentRoute.task_text`, whose source is one of DL-188's unruled-then-ruled fields — it binds from
   the prompt registry by node-type × action, which is precisely why the registry must gain a reader.**
4. **`prompt_templates` reader** + the seed-defaults mechanism (above).
5. **`document`/`book`/`ebook` prompt axes** and whatever the node-type measurement says is missing
   for code.
6. **Move the analogy judge off `ChatModel`** onto a spawned agent.

**FALSIFIABLE (DL-193):** a summary or concept verdict produced in production by a `ChatModel` call
rather than a spawned harness agent; a generation path that cannot use a subscription; `hylla-llm`
growing an OAuth arm.

### EMB2 — embeddings on every surface (DL-161) — BLOCKS THE DEMOS

**The invariant is stated in `HYLLA.md` §1 (DL-161) — not restated here.** What follows is
conformance state only.

**PROGRESS 2026-08-09 — the A-chain is DONE; plan + rulings live in `docs/cascades/emb2.md`.**
SHIPPED: **J** (`BoundedEmbedder` newtype — an unbounded client has NO type-level path into
`ContentEmbeddingRuntime`; declared `timeout_ms`/`connect_timeout_ms`; probe EMB2-P proved both fire,
753 ms / 702 ms, with an `ECONNREFUSED` control proving the oracle non-degenerate) · **A-err-core**,
**A-err-payload**, **A-const**, **A-fn-a**, **A-fn-b** (the ONE shared
`resolve_content_embedding_runtime(&Cascade, &Resolved<NonZeroU32>)`) · **F1** (the `hylla_fe_api`
re-export — DL-163: Tauri reaches the seam through it, NEVER a new `app/src-tauri` dep, and
`rg 'hylla-ingest' app/src-tauri/Cargo.toml` must stay ZERO) · **F4-a1** (the three-state
`IngestSummary.embedded` receipt).
**REMAINING: B, C, D, F2, F3, F4, H, Z** — all planned, none dispatched. **⚠ The F4 SUB-node ids
(`F4-a1`/`F4-a2`/`F4-P`/`F4-b`) come from the F4 sub-planner's output, and only `F4-b` was written
back into `docs/cascades/emb2.md`. The other three are UNRESOLVABLE from the plan of record — a
reader cannot locate them.** Re-derive F4's decomposition before dispatching it, or write the
sub-plan into `emb2.md` first. Same applies to EMB2-C's ten children (`C1a`…`C7`, `C-audit`), which
live only in a planner report.

**⚠ THREE CASCADE EDGES IN `emb2.md` WERE BACKWARDS. The first two are corrected; THE THIRD
CORRECTION WAS ITSELF WRONG — read the whole bullet before acting.**
`C/D/F4 blocked_by B` (F-ORDER) and `F2/F3 blocked_by F4` (F-ORDER-2) were both written by reasoning
about conceptual dependency instead of enumerating callers. Corrected: `C→A-fn`, `D→A-fn,C`,
`F4→F1`, `{B-2,B-3}→{C,D,F4}`.
**❌ F-ORDER-2's REPLACEMENT `F1→{F2-r,F3-r}→F4-b→{F2-w,F3-w}` IS ALSO REFUTED (DL-191) — an earlier
version of THIS BULLET told readers "do not re-derive" it, which was actively wrong.** Both lenses
showed it unsatisfiable: `open_corpus_storage` returns only storage, so `F4-b`'s arity flip **cannot
compile** until `F2-w` has plumbed the runtime into `main`.
**AUTHORITATIVE EDGES: `F2-r → F2-w → F4-b` and `F3-r → F4-b`**, and `F4-b`'s `blocked_by` must GAIN
`{F2-w, F3-r}`. **`emb2.md` NOW CARRIES THE CORRECTED FORM — verified 2026-08-09: the table rows at
`emb2.md:144-146` (`:146` gives `F4-b` `blocked_by F1, F2-w, F3-r`) and the prose at `:373-378`
(`:376` states the authoritative edges verbatim).** *(This sentence has now pointed at the wrong
bytes TWICE: it first cited `emb2.md:99-100` — blank plus a section header — and was then
"corrected" to `:132-133` / `:351-358`, which are neither the rows nor the prose, AND it claimed the
refuted form still lived there when it had already been fixed. Wrong claim and wrong citation in a
sentence whose whole job is to redirect a reader to verification. Fourth of its class in one
artifact.)*
Found the same way each time: by enumerating call sites.

**⚠ ALL THREE EMB2 SUB-PLANS THAT REACHED QA WERE REFUTED (DL-191) — B, C, F4, F2/F3 must be RE-CUT,
not patched.** The shared cause was ONE missing shared abstraction: §2.2.1 listed S1-S7 and never
listed a TEST SUBSTRATE, so three planners each invented a private answer. **Closed by DL-190: `SF1`
= move `spawn_fixture_server` from `hylla-llm/src/openai_compat.rs:291` into `hylla-test-support`
(the dep already exists at `hylla-cli/Cargo.toml:44-47` for exactly this, and the server was never
written). ~~Build `SF1` FIRST; nothing else in EMB2 is safely plannable until it exists.~~
**SUPERSEDED 2026-08-09: `SF1a` SHIPPED at `3035eb02`** (`hylla-test-support/src/fixture_server.rs:28`,
gate 53/53). **`SF1b` REMAINS OWED** — `spawn_repeating_fixture_server` survives at
`guard.rs:292` and still emits `HTTP/1.1 400 OK` for a non-2xx status (DL-190).**
**Row-verification is settled (DL-192) — but THREE things this bullet previously said were WRONG and
are corrected here, all orchestrator errors:**
`Storage::vector().top_k(&vec![0.0; dim], NonZeroU32::MAX, scope)` → `hits.len()`.
1. **`NonZeroU32::MAX`, NOT `u32::MAX`.** `hylla-storage/src/traits.rs:2344` declares
   `k: NonZeroU32` — the earlier form **does not typecheck**, and it had been copied verbatim into
   `emb2.md` and DL-192 as a global oracle for four lanes.
2. **"already used at `embedding_pipeline.rs:182-197`" was FALSE.** That site calls
   `top_k(&[0.25, 0.75], NonZeroU32::new(1)…)` and asserts `hits.len() == 1` — a **smoke query with
   `k=1`**, i.e. the exact footgun the next sentence bans, not a count oracle. DL-192 said only that
   a *mechanism* exists there; compressing that into "already used" pointed builders at the trap.
3. **`k` must EXCEED the expected row count** (`k=1` returns 1 on a 2-row table — a SILENT CAP).
`count(*)`/`count(rowid)` stay banned: the external-`sqlite3` misplan is **ANALYZE-state-dependent**
(same corpus, `count(*)=0` before `ANALYZE`, `=2` after, identical `EXPLAIN QUERY PLAN`).
**⚠ `top_k` is only an exact count because `fetch_k = total`, and that global pool is REQUIRED for
correctness, not merely slow (DL-201, executed).** `vector_top_k` ranks globally and applies the
scope filter afterwards, so narrowing `fetch_k` to a scoped `COUNT` silently under-returns —
measured 0 hits where the true scoped top-2 is 2. **The oracle and the O(N) cost stand together
until per-scope partial ANN indexes land**; a perf fix that keeps a global `fetch_k` leaves the
oracle valid.

**⚠ DL-193 CHANGES WHAT DEMO B NEEDS — read it before scoping papers.** There is **NO SUMMARY
GENERATOR**: `cargo tree -p hylla-enrich` shows no `hylla-llm` and no `hylla-harness`; Hylla only
ACCEPTS summaries. MCP sampling is **absent repo-wide**. The OAuth/subscription leg exists ONLY in
`hylla-harness`, whose sole dependent `hylla-runtime` has **zero reverse dependencies** and still has
empty `admission`/`run` modules. **RULED: all summary + concept GENERATION runs as spawned harness
agents, never `ChatModel`** — which makes **D2.5 the critical path for summaries, concepts AND
fusion at once**, and makes `analogy/verdict.rs`'s move off `ChatModel` an owed refactor.
Also owed: `prompt_templates` has **zero readers** on any model path, and `document`/`book`/`ebook`
prompt axes **do not exist** though G12 requires them.

- **CLI with NO declaration still returns vector-less SUCCESS** — EMB2-C makes it a rejection.
  **DEV-RULED 2026-08-09: the reject is UNIVERSAL across `hylla-cli`, not ingest-only.** It lands in
  `resolve_embed_content_dim` (`common.rs:218`), which feeds `open_storage` and is reached by
  `serve.rs:132`, `skill.rs:196` AND `retraction.rs:298`. **COST accepted deliberately: a user with an
  existing VECTOR-LESS corpus can no longer run `hylla skill`, `hylla serve`, or retraction until they
  declare an embedding model.** Bonus: `build_server` then Errs before `serve_stdio` for free,
  pre-satisfying half of EMB2-D.
- **MCP ingest and Tauri/devserver still never attach a runtime.** MCP builds a bare pipeline
  (`hylla-mcp/src/tools/ingest.rs:457`); FE `code_only_pipeline` (`hylla-fe-api/src/api.rs:409`) fixes
  `content_embedding: None` — **now the ONE remaining production `content_embedding: None`, at
  `pipeline.rs:496`.** `code_only.rs:79`'s `None` is the **DOC LOADER**, NOT the runtime; an
  acceptance grep written against the false two-site pre-state reads as already-satisfied and catches
  nothing.
- **The concept path cannot authenticate:** `hylla-mcp/src/tools/concepts.rs:766-767` constructs an
  AUTHLESS `OpenAiCompat::new` for both embedder and chat.
- **openai-compat timeouts — CORRECTED 2026-08-08, the old "adapter has NO HTTP timeouts" is FALSE.**
  There are THREE public ctors: `new` (`:47`) and `with_api_key` (`:64`) call `Client::new()` at `:50`
  and `:71` and are marked **`E8-OWNED, UNBOUNDED — do not use on any new path`**; **`bounded` (`:88`)
  sets BOTH** via `Client::builder().timeout(..).connect_timeout(..)` (`:95-97`) and is the ONLY ctor
  that can mint a `BoundedEmbedder`. **The live defect is therefore narrow:** `concepts.rs:766-767`
  still calls the unbounded `new`. The adapter does not lack the capability. Values are DECLARED
  (`providers.<p>.timeout_ms`/`connect_timeout_ms`, fail-loud when absent) — a hardcoded default
  would itself be a silent cap.
- Dev/e2e embedding route: `providers.openrouter` + `models.embed_content =
  "openrouter/openai/text-embedding-3-small"`, 1536-dim. `split_provider_model` splits on the FIRST
  slash only. OpenAI-direct is an equivalent route.

### Community — TWO units, not a rename (DL-160)

- **(A) RENAME — ✅ DONE 2026-08-09, `ConceptGroup` ratified (DL-173).** Shipped as CG-1..CG-8 +
  CG-3b: `analytics/concept_group.rs`, `ConceptGroup`, `get_concept_group[_bounded]`, MCP wire
  `hylla_concept_group`, FE-API `concept_groups` / `include_concept_groups`, TS mirrored, lagom policy
  key converged. **Clean break, ZERO aliases.** Premise re-verified at baseline: no
  Louvain/Leiden/modularity/Infomap/SBM code exists anywhere
  (`docs/evidence/CGRENAME_BASELINE.txt`). Wire break confirmed END TO END against a live devserver on
  the canonical 65,275-node fixture, 12/12 across three breakpoints, response key order byte-matching
  the Rust lock. **Do NOT read this as parity achieved — see (B).**
- **(B) ADD genuine imports-weighted topological community detection.** Graphify produces several
  hundred communities, a large fraction spanning multiple files — **RE-DERIVE the numbers from
  `graphify-out/graph.json` immediately before use; they drift every rebuild** (a 2026-08-08 snapshot
  read 716/360, a 2026-08-09 one read 686). Hylla has ZERO. **Rename alone does not satisfy graphify
  parity.** **Do NOT over-read the cross-file figure:** it proves only
  that the clusters are not file-local — it does NOT prove containment edges failed to drive the
  clustering. An edge-ablation comparison is required before making that claim in any paper.
- **Name RATIFIED and SHIPPED** (`SPEC.md:1237`, `HYLLA.md:550`). All SEVEN identifiers moved
  together and are verified converged: the Rust type (`analytics/concept_group.rs:41`), both `get_*`
  fns (`:70`, `:97`), the module filename, the MCP wire name (`tools/analytics.rs:248`), and BOTH
  FE-API fields (`dto.rs:257` `concept_groups`, `:170` `include_concept_groups`).
- **ALL FOUR RULINGS ARE NOW CLOSED (DL-173, dev-ruled 2026-08-09). Unit B is blocked on BUILD
  EFFORT ONLY — no developer input is outstanding.** R1: imports-weighted, containment low/zero
  weight (DL-149). **R2: the FLOW objective — Infomap / map equation**, per `SPEC.md:1476` and because
  R1 made the edge set a genuine flow graph (`SPEC.md:1489-1491` directs re-weighing R2 against R1
  rather than inheriting the earlier CPM lean). **KNOWN COST: Infomap's Rust availability is bad
  (404 repo / alpha-only), so this likely means FFI or from-scratch — size the unit accordingly.**
  **R3: statistical significance is NOT load-bearing for MVP** — ship without it and state the
  limitation honestly in any paper; SBM to the roadmap. **R4: CPM's γ is a DECLARED setting,
  fail-loud when absent** (largely moot under Infomap, ratified so it cannot be assumed either way).
- **Executed inventory (supersedes the pre-work "≈141" estimate, which was inflated — it folded ~12
  DOC hits into the identifier count and undercounted FE/TS by 3):** **132 renameable lines across 21
  files + 1 file rename**. Full node table, substitution table, and fork rulings:
  `docs/cascades/cg-rename.md`. Baseline: `docs/evidence/CGRENAME_BASELINE.txt`.
- **STILL MUST NOT be renamed — verified untouched by sha256, not just by count:**
  `app/src/features/graph/spike/{generateGraph.ts,GraphSpike.tsx}` (synthetic clusters, correct
  network-science usage), `app/src/features/graph/sigmaSettings.ts`,
  `app/src/settings/sections/ModelsSection.tsx` (the `mlx-community/…` HF org name), `README.md`,
  `docs/PLATFORM_VISION.md` (PROTECTED), `docs/DEFERRED.md`, `docs/archive/BAKEOFF.md` (dated
  measurement —
  rewriting it would falsify its provenance). graphify's own `get_community` is a DIFFERENT PRODUCT,
  out of scope.
- **CG-12's "F5 residual" was WRONG and is WITHDRAWN — Sol refuted it (DL-181).** The claim was that
  nothing structurally forbids re-adding the old wire name. **False:** `crates/hylla-mcp/src/registry.rs:623-660`
  already holds an EXHAUSTIVE PINNED wire-name map, asserted with `assert_eq!(REGISTRY.len(),
  expected.len())` plus a per-entry `find(|(name, _)| *name == spec.wire_name)`. That structurally
  rejects an extra alias — a re-added old name fails on the length assert alone. Locked by
  `registry::tests::every_entry_has_the_expected_authority_class`, executed green.
  **Remaining item is ADVISORY only:** `crates/hylla-mcp/src/lib.rs:816-819` attributes old-name
  absence to router/registry parity alone; the comment should cite the pinned registry map and the
  doc-drift test instead, because parity by itself genuinely cannot exclude dual registration.

## 3. MVP ACCEPTANCE — three e2e demos (DL-159)

**MVP feature-complete = every unit below closed, AND G12 passed, AND the three DL-159 demos
completed.** G12's full definition is `HYLLA.md` §3 "G12 fresh-dogfood acceptance" — the rebuilt
`SPEC.md` does not mention G12 at all (`grep -n G12 SPEC.md` = zero), which is correct: G12 is an
acceptance process, not a product invariant, and it belongs in the execution authority. The demos run through REAL Hylla workflows on REAL data, graded by the
research bar. **Every pipeline is a WORKFLOW, never compiled in.** §2 above lists PRIORITY DELTAS and
is NOT the prerequisite set — this table is.

**19 OPEN UNITS**, verbatim. The source table carried 36 rows, 15 labelled landed; two more —
`ICKPT` and `E4C-1B0F` — are byte-verified landed despite their labels and are dropped here.
`ICKPT` shipped at `a3bb4f7a` with all four files tracked in HEAD; `E4C-1B0F`'s behaviour ships at
`app/src-tauri/src/hylla.rs:264,:281,:285`, which resolves model width before `ensure_schema`, and in
the devserver. **Only those two rows are status-verified against real code. The other 19 are NOT** —
each carries the status its author last wrote, and must be re-derived before it is acted on.

```toon
open_units[19]{unit,status,dependency_or_gate}:
  MCPID,PENDING,"DL-137: crates/hylla-mcp never overrides rmcp's default get_info/server_info (rmcp handler/server.rs:389-391 returns ServerInfo::default(), name/version from CARGO_CRATE_NAME/CARGO_PKG_VERSION), so Hylla's MCP server advertises itself to EVERY client as `rmcp` 2.1.0 instead of `hylla`. Byte-confirmed: no get_info/server_info/ServerInfo in hylla-mcp/src. Small bounded fix; affects client-visible identity and any harness/telemetry keyed on serverInfo. Not protocol-version related — 2025-11-25 is rmcp LATEST in both 2.1.0 and 2.2.0"
  ICKPT-M,PENDING,"migration backstop for the ICKPT-CHK class. ALTER TABLE ADD COLUMN (schema.rs:451-458) can never install a table-level CHECK and SQLite cannot add one to an existing table, so a database created with the permissive CHECK keeps it forever; ingest_checkpoint.rs:121 hydrates before replacement, so ONE malformed row is persistent artifact-level ingest denial. Currently VICTIMLESS: ingest_checkpoints is absent from HEAD and from every commit, so no released/committed corpus carries the old CHECK, and G12 starts from empty current-schema DBs. Required before this table ships in any form that must tolerate pre-fix databases; needs a table-rebuild migration = own RISKY unit with crash-safety analysis"
  SVCHK,PENDING,"schema.rs:127-136 snapshot_versions declares NULL-paired version/scheme in the module doc but carries NO CHECK enforcing it. NOT the 3VL class (no CHECK exists to evaluate NULL) — an absent constraint. Deliberately unfixed: ensure_snapshot_version_scheme_column intentionally leaves legacy rows version-with-NULL-scheme so mapping hydration fails loud (F8). Adding a naive CHECK is a POLICY change and needs a developer ruling, not builder discretion"
  E4C-1,IN_PROGRESS,"d9a007c+dd15911 land typed provider authority + one-pass full model/provider resolution with provenance and no secret read; E4C-1B0 is published and exact-SHA CI-green at 5c0bef94/run 30312882669: one CLI cascade resolves data dirs plus models.embed_content width before shared schema creation/reopen, with wrong-width and missing-dimension probes; E4C-1B1E fixes explicit embedding/enrichment eligibility without excluding contentless doc roots; E4C-1B1R lands reject-capable production embed/events; split integration remains E4C-1B2 after EM2B"
  Em5C,PENDING,"general settings-aware consumer cascade: define and wire the ruled defaults<TOML<settings.db<env precedence for model consumers without letting E4C-1B0 invent a private settings overlay; preserve provenance and fail-loud shadowing; separately capped because the settings consumer substrate is not landed"
  Em5K,PENDING,"hylla-config prefix/key-enumeration or equivalent typed presence API so an empty or unknown-only models.embed_content table cannot be mistaken for true absence; fail loud on unknown model leaves; required before full model-config acceptance, separately capped from the two-file E4C-1B0 bootstrap"
  E7b,IN_PROGRESS,"E7b-1 de8b732 lands exact ConceptMutation CAS substrate; d6d178e routes production expresses through fresh-anchor CAS and proves real two-handle submit-vs-prune exclusion; DL-120 approves a typed atomic multi-scope concept transaction; E7b-2B1 storage primitive then E7b-2B2 handler/lowering remain"
  E7c,PENDING,"strictly after E7b; wm inventory lock + authority funnels"
  FE3d,PENDING,"strictly after FE3c; remove Sigma because Cosmos supersedes it, then measure the actual size delta + explicitly rebaseline the goal (test seam moved to FE3b-B so FE3b can be green)"
  EM2B,PENDING,"atomic branch-pinned split ChangeSet"
  Q4,PENDING,"CLI feature matrix + slim-sidecar rebaseline"
  PR1a,PENDING,"DL-114: M0 effective-prompt authority/provenance + non-concept code/document/paper production wiring; RISKY, <=4 files"
  PR1b,PENDING,"strictly after PR1a: persisted paper/book/ebook kind + real PDF/EPUB routing and prompt selection; current EPUB incorrectly routes to the PDF-only loader and two ordinary PDF tests return early as PASS when Pdfium is absent; RISKY slices, <=4 files each"
  PR1c,PENDING,"strictly after PR1a; CS1 prerequisite satisfied: sense-safe concept taxonomy/wiring/provenance; RISKY, <=4 files"
  WF5C,PENDING,"generated native Codex profile/tool-inventory pin + forbidden built-in shell/file/git absence proof + deterministic canary/evidence composition; NCA exclusively owns durable server-side MCP run/call lifecycle; headless codex is forbidden; RISKY slices, <=4 files; before G12"
  E8,PENDING,"after pending E7c; E6/CS1/R7 workflow hosting/provider authority landed; serialize behind E4C-1/Q4 on hylla-cli/src/cmd/ingest.rs; current link path remains caller-authored, slug-reconstructing, authless, without check_write, and has no standing trigger; E8 owns exact-ID/provider-authorized prefilter/verdict/link conversion plus write funnel"
  WFAUTH,IN_PROGRESS,"WFAUTH-1 465009b3 is pushed/CI-green: serve binds exact session/shadow identity and fails partial/hollow authority before startup; WFAUTH-2 upstream argv materialization → WFAUTH-3 pair-shaped pinning → G12b projection parity remain; 94063623/run 30240558977 green"
  NCA,IN_PROGRESS,"NCA-1 cc62e715 is pushed/CI-green: no-DDL durable Running/Pending lifecycle, BEGIN IMMEDIATE gapless sequence allocation, exact finalization, typed malformed-state rejection, orphan-promotion compatibility; NCA-2 interceptor → NCA-3 serve/stdio lifecycle → NCA-4 stale-session reporting remain; 94063623/run 30240558977 green"
  GPAR,IN_PROGRESS,"stats/shortest-path/god-nodes/community membership/FTS cursor are landed; GPAR-PRE owns real community summaries, raw graph-nav work bound, token-budget contract, post-E4 production hybrid query/blend, and later nav shape; G12-GPAR-PROOF runs inside the mandatory G12 stop on its fresh corpus, never as a prerequisite to creating that corpus"
```

- **CODE** — a real Python lib → recursive transitive dependency closure to LEVEL 0 → a REAL
  previously-unreported vulnerability, confirmed by STATIC + DYNAMIC + RUNTIME. Multi-agent consensus
  is a PREFILTER, never confirmation.
- **PAPERS** — 15-20 disparate papers (~50-60% math) → concept nodes → a fusion workflow finds a
  connection that is NOVEL (in no source paper's references), confirmed by MULTIPLE models.
- **GRAPHIFY PARITY AND BETTER** — same corpus. Requires Community unit (B), not just the rename.
  Graphify has no embedding/vector backend at all (probed at 0.9.32: token-seeded BFS/DFS query), so
  vector search is where we pass it.

**Research bar (so the loop can END):** strongest candidate → verify HARD → complete reproducibility
package → confidence label (**proven / strong / unconfirmed**). **A rigorous negative is a valid
outcome and a paper.** Track every call: model · thinking level · prompt source+hash+version ·
provider/model IDs · corpus hash · seed · date · exact command · provenance → `audit.db`.
**Reproducibility IS the deliverable.** All thinking runs through a harness on OAUTH, never an API
key; embeddings are the only paid call. **NO BUDGET CEILING.**

**Prompts FIRST**, per node-TYPE × action. Wipe and re-ingest freely — free pre-MVP (DL-158).

## 4. VERIFIED LIVE DEFECTS

1. **You cannot edit Hylla CODE through Hylla.** `SettingsDb::lsp_set` has ZERO production callers
   (every call site is a test); there is no `hylla lsp` subcommand. **(Inventory corrected
   2026-08-09 — `ls crates/hylla-cli/src/cmd/` = `common.rs config.rs data.rs ingest.rs mod.rs
   retraction.rs serve.rs skill.rs trust.rs workflow.rs` plus a `snapshots/` DIRECTORY of insta
   snapshots. The old list OMITTED `workflow.rs` and presented `snapshots` as a subcommand. The
   `hylla lsp` absence itself survives re-verification.)** So `lsp_gate` fail-closes and
   every `edit_region`/`create_file`/`move_file` on a code-language file is REFUSED. Non-code files
   ARE writable by design (`hylla-mcp/src/tools/gdd.rs:3507-3512`), so GDD works for docs today and is
   dead for code. **The product thesis is switched off with no switch.**
2. **Prompt templates are WRITE-ONLY w.r.t. generation.** The `hylla-llm` registry is consumed outside
   its crate by exactly ONE file (`hylla-concept/src/analogy/verdict.rs`), and
   `EnrichmentContextOutput` (`hylla-mcp/src/tools/enrich.rs:263-285`) has NO prompt field, so an
   agent-driven enrichment run has no channel to receive a template.
3. **The prompt registry is keyed on a vocabulary structural ingest ALMOST never emits.**
   `hylla-ingest/src/builder/code.rs:695` mints `format!("code.{}", block.kind)` — the RAW grammar kind
   (`code.function_item`, `code.struct_item`, `code.method_definition`).
   `CodeBlockKind::from_bage_kind` (`hylla-llm/src/prompts/mod.rs:83-99`) expects a NORMALIZED taxonomy
   and returns **`PromptError::UnknownNodeType`** (`:96`) otherwise — note the token
   `prompt-unregistered` **does not exist in the codebase**. **MEASURED on the 182,801-node corpus:
   952 nodes resolve — 949 `code.File` (a hardcoded literal, `code.rs:651`) plus 3 `code.class`
   (TypeScript anonymous class expressions). Every other declaration in every language fails.** Not a
   mapping patch: grammar kinds are per-language and unbounded. `code.rs:999` shows TIER-2 already uses
   canonical `code.{family}`; tier-1 never adopted it. **Re-ingest IS required, but NOT because decl
   ids carry kind — they do not.** `registry.SlotAnchor` ids embed it (`code.rs:527`:
   `format!("#{kind}-{ordinal}")`, 115,094 of 182,801 rows) and slug resolution groups on
   `(parent, kind)` (`code.rs:255`). **PR1a is BLOCKING.** Fix direction: a DECLARED kind→prompt-key
   mapping in settings.db, user-editable, fail-loud on unmapped — never a compiled-in canonical enum
   (§1), and never normalizing `NodeCore.kind` (breaks the XH2 import allowlist
   `IMPORTABLE_DECL_KINDS`, which is keyed on raw kinds).
4. **`hylla serve` with no authority tuple binds UNRESTRICTED** —
   `crates/hylla-cli/src/cmd/serve.rs:130` `ScopeBinding::unrestricted().with_authority(authority)`.
5. **SECURITY — the subagent git gate is trivially bypassable.** `.claude/hooks/subagent_gate.py:91-95`
   skips only `ENV_ASSIGN` tokens then takes `os.path.basename(tokens[i])`, and `:103` compares
   `cmd != "git"` — so `git commit` is denied but **`command git commit` passes**. Re-verified live
   2026-08-08 (positive control: a plain `git branch -a --contains` WAS denied, proving the gate is
   active). **Fix: resolve wrapper builtins (`command`, `builtin`, `env`, `nohup`, `xargs`, `sh -c`)
   before matching.** Orchestrator-only-git currently rests on persona prose plus the tool-call audit,
   not on the gate.
6. **Duplicated-vocabulary class — three confirmed instances**, the recurring defect shape:
   two `HarnessProfile` types · the prompt-key mismatch (#3) · two `FallbackPolicy` enums
   (`hylla-config/src/models.rs:154` vs `hylla-llm/src/fallback.rs:65`).
7. **Hand-written port forwarders.** `rg "impl Storage for" crates/` returns 14 hits, **4 of them
   rustdoc prose. There are 10 real impls:** one adapter (`hylla-storage-libsql/src/lib.rs:1036`), two
   PRODUCTION forwarding newtypes (`hylla-mcp/src/tools/ingest.rs:124` `StorageAdapter`,
   `hylla-mcp/src/tools/skill.rs:155` `CommittedOnlyReads`), and seven test-side. **Every `Storage`
   trait growth, CLASSIFY which impls promise transparent delegation — **do NOT mechanically update
   all ten.** `StorageAdapter` IS a transparent forwarder; `CommittedOnlyReads`
   (`hylla-mcp/src/tools/skill.rs:147-150`) DELIBERATELY lets non-read methods inherit fail-loud
   defaults, and `DefaultOnlyStore` deliberately tests those defaults. A missed *transparent* forwarder
   silently inherits a fail-loud default; a deliberate non-forwarder must not be "fixed".
   **FIX DIRECTION NEEDS A DEVELOPER RULING:** (i) a blanket
   `impl<T: Deref<Target = dyn Storage>> Storage for T` or a delegating macro; (ii) give the checkpoint
   methods NO default body so the compiler forces every impl to decide; (iii) extend
   `storage_contract_suite` to cover the checkpoint surface. **(ii) + (iii) together would have made
   ICKPT impossible.**
   **MANDATORY SWEEP, before the next implementation wave:** audit transparent port forwarders ·
   duplicated CAS/ABA/refusal semantics · duplicated vocabularies (three confirmed, item 6) ·
   fixtures modelling an assumed contract rather than the real producer's output. Report `file:line`
   findings; do not fix silently.
8. **PROVENANCE CORRUPTION — agent-produced `expresses` edges are stamped `human-curated`.**
   `hylla-concept/src/handlers/submit.rs:550-558` stamps them `human-curated` with confidence `1.0`,
   on an AGENT-facing MCP tool. `SPEC.md:663` defines `algo_provenance_allowlist=[human-curated]` as
   the filter for consumers that trust only human-curated edges — **that filter is DEFEATED and
   returns every LLM-extracted edge.** Correct the provenance before any consumer may trust it.
9. **Stale pre-DL-116 identity contracts in source docs.** `hylla-concept/src/slug.rs:1-21` still
   asserts one-global-physical-node-per-slug and "the exclusive cross-artifact join key", contradicting
   `sense.rs:1-5`'s exact sense identity; `hylla-mcp/src/tools/analytics.rs:389-404` still describes
   one-per-slug metadata. Reconcile both with exact sense identity.
10. **Concept residuals, compact:** `Concept.domain` is never persisted (cross-domain analogy depends
    on the caller re-supplying it) · `handlers/link.rs:242-246` `stream.next()` silently picks first ·
    `has_physical_history` does a full-corpus scan per call (`resolve.rs:387-401`) · `Registry::load`
    rematerializes the whole registry per resolve (`resolve.rs:172-225`) · duplicate submission
    `node_ids` can mint duplicate edge intents · blank legacy summaries silently degrade the ambiguity
    payload · `refine.rs` is inert weight (YAGNI).
11. **F1 concept-graph corruption — partially closed.** The self-loop arm is CLOSED (`8cb2a9a3` shipped
   `EdgeError::SelfLoop`, `hylla-model/src/edge.rs:182`, rejection at `:269-274`, allowing only
   `depends_on`/`calls`). **Still open, droplets B + C:** the slug collapse
   (`hylla-concept/src/handlers/link.rs:117` `by_slug` last-wins; `:213-225` `ordered_ids` rebuilding a
   legacy `__corpus__@concepts/<slug>` id via `ConceptSlug::from_raw`, making opaque `sense/<uuid>`
   senses structurally unreachable) and the missing write-side endpoint-existence check
   (`hylla-storage-libsql/src/apply.rs:1801`: endpoint existence stays "READ-SIDE-DEFENDED").
12. **`.codex/hylla-researcher.toml:4` sets a RELATIVE, cwd-resolved `data_dir`.** An absent corpus is
   SILENTLY AUTO-CREATED empty instead of failing loud. Both current launchers compensate by accident
   (`.mcp.json:17` via `HYLLA_DATA_DIR`; `.codex/config.toml` via cwd), so it is latent, not active.
   **Fix: absolute `data_dir`, plus a fail-loud distinction at serve startup between "corpus absent"
   and "corpus present but empty".**
13. **UNEXPLAINED — a recorded SHA-256 does not match.** `docs/MVP_DECISIONS_LOG.md:3374-3375` says the
    isolated researcher corpus "remains byte-identical at `5fdcd59e…`". Re-measured 2026-08-08: corpus
    `4364df1a…`, settings `7d37c79f…`. Neither matches. Stale record or a different file — not chased.
14. **ICKPT landed ahead of its ruling.** It adds `apply_ingest_candidate`
    (`hylla-storage/src/traits.rs:1462`) and `finalize_ingest_candidate` (`:1475`) as trait-level write
    entrypoints where HYLLA.md §1 enumerates `apply` + `apply_cas` + `promote_working` exhaustively,
    and REPLACES the ratified structural-ingest crash-recovery model — zero `journal` references remain
    in `pipeline.rs`. **No developer ruling; the code is committed and pushed.**
15. **`hylla-mcp` advertises itself as `rmcp` 2.1.0** — it never overrides `get_info` (zero hits).
16. **The `agent_record` sink stores tool payloads UNREDACTED** at the BARE-ROOT
    `.claude/agent-records/` (mode `0600`, ids path-sanitized). Add redaction + retention before
    relying on it; keep it out of any archive that leaves the machine. Append atomicity is
    best-effort — a malformed line is a RECORDING GAP and must fail closed.
17. **The audit hook has a two-mode failure the error log does not distinguish.** Counters are LIVE:
    at a 2026-08-08 snapshot, 189 `transcript_unresolved` lines in
    `.claude/hooks/agent_audit_errors.log` against 212 `.toon` audits in `.claude/agent-audits/`. The
    hook succeeds at `SubagentStop` and fails a benign `PostToolUse` race (background agents return
    before the transcript is written). **A real miss is currently indistinguishable from that race.**

## 4b. CONFORMANCE DEFECTS AGAINST `HYLLA.md` §1 — the hardcodes-nothing inventory

Moved here from `HYLLA.md` §1 by the DL-203 restructure. **§1 states what Hylla MUST be; this list
is what the implementation actually does.** Each entry is a compiled decision a user cannot override
by declaration, which is the first rule's exact prohibition. **Treat every `file:line` as a hint to
RE-DERIVE** — these were verified 2026-08-09 and code has moved since. Collectively they are code-plan
item 7 (`compiled policy → definitions`).

| # | compiled thing | where | why it violates §1 |
|---|---|---|---|
| 1 | closed `HarnessKind` | `hylla-harness/src/adapters/mod.rs` | a new harness needs a recompile |
| 2 | default-profile CONSTRUCTORS, set A | `hylla-harness/src/defaults.rs` | defaults must ship as editable definition files |
| 3 | default-profile CONSTRUCTORS, set B | `hylla-settings/src/harness.rs:382 default_profiles()`, seeded `:249` | a SECOND compiled set, distinct from #2 |
| 4 | `Judge` / `Fusion` as `Node` variants | `hylla-workflow/def.rs:114`, `:122`; matched `engine.rs:960`, `:964` | must be composed DEFINITIONS; **zero definition assets exist anywhere in `packaging/` or `hylla-settings`** |
| 5 | closed `HookKind` (3 variants) | `hylla-workflow/hooks.rs:71-77` | must be an OPEN registry supplied by the definition |
| 6 | 14-value MAST `FailureMode` | `hylla-workflow/audit_agent.rs:92` | MAST is our DEFAULT taxonomy, not the only one |
| 7 | `HookLimits` sandbox caps unreachable by declaration | `hylla-workflow/hooks.rs:124-131` (8 MiB / 256 KiB / 5M ops / 1 MiB / 1 s); no `Serialize`/`Deserialize`, `def.rs` never mentions it, `engine.rs:1084` hardcodes `HookLimits::default()` | the `hooks.rs:95-97` docstring "callers tune per workflow" is FALSE |
| 8 | paper-chunk bounds unreachable | `hylla-ingest/src/builder/chunk.rs:59-67` (500/1000 chars); hylla-config has ZERO `doc.chunk.*` keys; `DocLoadBuilder::with_params` (`docload.rs:113`) has zero PRODUCTION callers | a user cannot declare chunk size |
| 9 | PDF gate caps resolved then DISCARDED | `hylla-config::resolve_pdf_gate_caps` has zero PRODUCTION callers; sole real call site `hylla-doc/src/loader.rs:165` passes `PdfGateCaps::default()` | a declared cap is SILENTLY replaced by the compiled constant — worse than not offering the key (task #34) |
| 10 | `DEFAULT_DENY_TOOLS` as compiled constants | `adapters/claude.rs:38` `[&str; 5]` = `Bash, Read, Edit, Write, NotebookEdit`, stamped `:88`; `adapters/omp.rs:60` `[&str; 12]` = `bash, edit, write, ast_edit, memory_edit, eval, browser, task, generate_image, github, debug, checkpoint`. **`workflow` is in NEITHER list** — it was the developer's motivating EXAMPLE, never shipped state. | DL-197 ruled the denylist CORRECT and WANTED; it must still ship as a user-editable DEFINITION |
| 11 | `MAX_NESTING = 3` | `hylla-workflow/src/validate.rs:20` | REJECTS a user-declared workflow four levels deep. No config key, no serde field, no override — a compiled limit on what a user may DECLARE |
| 12 | audit retention `DEFAULT_RETENTION_DAYS = 30` | `hylla-audit` | caller-supplied with no hylla-config key, so §1's "settable retention window" is settable only by an API with no production caller |
| 13 | per-model thresholds have no file or env layer | reach `ThresholdTable::from_toml` ONLY as a raw `thresholds_toml` string over the MCP wire — `hylla-mcp/src/tools/concepts.rs:391`, `:769` | no provenance; hylla-config is not the sole config reader on that path |
| 14 | `DEFAULT_EVIDENCE_BYTES` | `hylla-workflow/fusion/mod.rs:49` | **serde-derivability is NOT reachability.** `FusionConfig` derives `Serialize`/`Deserialize` with `#[serde(default)]`, so the value is REPRESENTABLE — but no definition asset exists and `fusion::fuse` has zero PRODUCTION callers, so nothing ever loads a user-supplied `FusionConfig`. Truncation being LOGGED is the only thing keeping it out of the silent-coercion class. |

### Isolation — what is NOT yet true (do not cite §1's isolation bullet as evidence)

- **Zero parent inheritance is NOT established.** The adapter routes generated settings/MCP + a
  RunDir cwd, but `--settings` loads ADDITIONAL settings, so omitted keys still inherit. Unproven
  until the isolation canary is green.
- **A RunDir is NOT filesystem confinement.** `..` and absolute paths escape it, and the claude and
  codex adapters accept an arbitrary declared cwd through `resolve_cwd`. Real confinement needs the
  settings sandbox (`denyRead`/`denyWrite`, OS-enforced, currently unused).
- **Context minimality does NOT hold on omp** (`adapters/omp.rs:52-58`): omp's denied tools STAY
  ADVERTISED to the model and fail closed at the approval gate. On that adapter the denylist buys
  authority-gating-by-refusal and buys NOTHING for context. Only the claude adapter actually removes
  tools from the advertised set.
- **Lagom's cross-harness settings/instruction TRANSLATION half is NOT BUILT.** Only the authority
  gating half (narrow-only merge) ships. `HYLLA.md` §1 states the dual-purpose requirement as
  normative; nothing implements translation, and **no unit for it exists in
  `docs/MVP_EXECUTION_PLAN.md`** — the older claim that it "is a named unit" was false.
- **Every settings.db-sourced profile has an EMPTY env.** `PROFILE_COLUMNS` omits the column and
  `row_to_profile` synthesizes `env: BTreeMap::new()` (`hylla-settings/src/harness.rs:364`). That is
  intended for secret safety, but it also means api-key spawns cannot resolve their key
  (`MissingApiKeyEnv`). **This is FORK-3, open and owed a ruling.**

### Search, embeddings, enrichment — measured state

- **`search` has no caller `limit`; it DOES carry a cursor.** `SearchQuery`
  (`hylla-model/src/search_types.rs:44-74`) has no `limit` field, but `after: Option<Cursor>` sits
  at `:73`. It is capped at `DEFAULT_SEARCH_LIMIT = 20` (`hylla-storage-libsql/src/search.rs:110`),
  and truncation IS reported, so NO-SILENT-CAPS holds.
  **UNVERIFIED — route as an UNKNOWN, do not assert either way: whether the adapter actually honors
  `after` to page past hit 20.** The prior wording here claimed search had NO cursor, citing
  `:44-69` — a range that stops four lines short of the field refuting it. That error originated in
  `HYLLA.md` §1 and was carried in faithfully; DL-200's class (a move is a new claim) applies.
- **`Storage` ships 19 mutating methods.** Any claim of "three entrypoints, one write unit" is
  false; see `HYLLA.md` §1's two-band write contract for which are general and which are narrow.
- **Exactly ONE production `with_content_embedding` call exists**
  (`hylla-cli/src/cmd/ingest.rs:191`). CONFIGURED CLI ingest embeds — proven. **CLI ingest with NO
  embedding declaration still returns vector-less SUCCESS**, and MCP + `hylla-fe-api` / Tauri /
  devserver never attach a runtime at all and return success DTOs that OMIT the vector-less receipt.
  This contradicts DL-161 and is a named blocker.
- **Enrichment has no per-node durable completion store**, so the crash-recovery contract in §1
  cannot be satisfied: `rg -ni 'crash|restart|resume|recover' crates/hylla-enrich/` → ZERO hits,
  whole crate; `rg -n 'durable|persist' crates/hylla-enrich/src/*.rs` → ZERO. The sole test file is
  `tests/real_ingest_regression.rs`. The GDD-WAL and ingest-run-journal legs ARE real; only this one
  is owed.

### Versioning — the measured temporal carve-outs

**`HYLLA.md` §1's versioning bullet points HERE.** Two carve-outs make real time-travel the DESIGN,
not shipped behaviour:
1. **Vector search is HEAD-only.** `top_k` (`hylla-storage/src/traits.rs:2338`) takes no temporal
   predicate. Vector time-travel is ABSENT, so `top_k` cannot verify a historical window at all.
2. **Deletion and re-chunk eviction are inert for every locator-less kind (DL-198, DL-208).** Full
   scope and evidence in §0-STOP lane 1 above. **Any HEAD query over a corpus that has seen a
   delete or an edit is UNSOUND until both are fixed.**

### Generation path — DL-193 conformance

**`HYLLA.md` §1's summary-enforcement bullet points HERE.** DL-193 rules that ALL summary and
concept generation MUST run as spawned harness agents and that `ChatModel` MUST NOT be the
generation path. **That is the TARGET. Production violates it today:**
`crates/hylla-mcp/src/tools/concepts.rs:766-768` builds `OpenAiCompat` + `ChatAnalogyJudge` and
`crates/hylla-concept/src/analogy/verdict.rs:206` calls `self.chat.generate(&prompt)` — production
code, since that file's `#[cfg(test)]` boundary is at `:952`. Any sentence saying generation *runs*
through harness agents is FALSE today.

### Secrets — bounded residuals after D2-α

The fix is real and CI-locked (`crates/hylla-settings/tests/secret_on_disk.rs`, permanent, never
`#[ignore]`d). **The scope of the erase claim is narrower than "no secret ever touched this disk":**
`secure_delete=ON` zeroes pages freed AFTER the pragma is set, so pages already on the freelist from
pre-v10 `UPDATE`s are NOT reached by `DROP COLUMN`, and no `VACUUM` runs. Page-size variation, much
larger legacy DBs, and `secure_delete=FAST` are UNMEASURED. **Proven: the column is gone and the
probed value's pages were zeroed. NOT proven: that every byte any prior version wrote is
unrecoverable.**
**Method + control leg** (four scan points, the `secure_delete=OFF` control that stayed RED at all
four, the 100 KB overflow-page fixture, `journal_mode=delete`): `docs/cascades/d2-alpha.md:151-201`.
**Raw artifacts:** `docs/evidence/D2A_V10_DELETE_MODE.txt`, `docs/evidence/D2A_SECRET_BASELINE.txt`.
§3 comms rigor requires method + data for every published metric; these were orphaned until now.
**The marker row is user-writable.** `settings` permits any key/value, so `migration.v10.env_dropped`
may pre-exist with user-authored content, and a pre-existing STRING is byte-indistinguishable from a
harvested variable name, so the merge preserves it. Hylla does NOT guess whether a string "looks
like a secret" — that heuristic is exactly the compiled-in policy the first rule forbids.
**NAMED FOLLOW-UP, not done:** have `setting_set` REJECT writes to reserved `migration.*` keys.

## 5. ORDERED PATH TO A WORKING GDD LOOP

**Dogfooding does NOT require MVP feature-complete.** Re-verified NOT DONE 2026-08-08: 1, 2, 5, 6, 7.

1. **Expose LSP registration** (`hylla lsp set/list/remove`, or make the gate config opt-in). Nothing
   downstream is testable on real Rust until this lands.
2. **Add `hylla_gdd_read{node_id}`** returning region bytes + current `region_hash`, **PLUS an explicit
   whole-file read variant** — `code.File` nodes can lack a region locator, so a region-only tool is
   insufficient. Without this, "agents never use built-in file tools" is unimplementable and every edit
   is a blind rewrite. (Registry currently ships only `hylla_gdd_commit`, `hylla_gdd_abandon`,
   `hylla_gdd_resume`.)
3. **Add a parse floor** — reject an edit whose post-edit tree has ERROR nodes, so `ScopeLost` stops
   masking syntax errors. VERIFIED ABSENT — no ERROR-node parse floor exists.
4. **Mint new declarations in the fold**, or at minimum fail loud with the untracked count.
   VERIFIED ABSENT — the fold does not mint newly-introduced declarations.
5. **Non-destructive exit** for disk-landed/graph-rejected: a path-scoped `hylla_gdd_rederive`.
6. **Wire `rename_changeset` into `move_file`** — defined at `hylla-gdd/src/rename.rs:63`, exported at
   `lib.rs:29`, **zero callers outside its own crate**.
7. **`hylla_gdd_status`.**
8. **G12b** regenerates `packaging/lagom/gdd-editor.toml` from the live registry (the file exists; the
   regeneration unit does not). It is a DERIVED artifact that goes stale whenever units 2, 5, or 7
   register a tool — model it as a `confluence` blocked_by all three, plus a drift check.
9. Strengthen the concurrency lock (disk-hash-vs-graph `file_raw_hash` equality, not XOR).
   **[UNVERIFIED]** · 10. Reconcile GDD docs. **[UNVERIFIED]**

## 6. PRE-PUSH GATE RECIPE

Run only when all builders/reviewers are idle and no other Cargo process is active. Bounded units
accumulate into one coherent code wave; run this once on the final combined tree, then push and pin CI
to that exact SHA. **Documentation-only changes ride with the next code wave.**

**`GATE_TARGET` must be exported ONCE and carried by EVERY Cargo-invoking step, including `xtask`** —
`xtask/src/size.rs:91-98` falls back to `<workspace>/target` when `CARGO_TARGET_DIR` is unset, so an
unexported step silently measures the HK8-saturated default. Prefix `PATH` so
rustc/llvm-cov/llvm-profdata come from ONE rustup toolchain (§7).

**`GATE_TARGET` IS ONE STABLE PATH, REUSED FOREVER — NEVER `mktemp -d` (DL-167).** This line
previously read `export GATE_TARGET="$(mktemp -d)"`, which minted a fresh multi-GB target dir on
every gate run. **Measured 2026-08-08: 166 orphaned dirs, 91 GB**, on a volume that reached 291 MiB
free and began failing `git` mid-commit. Cargo NEVER garbage-collects a target directory
(rust-lang/cargo#13136, open, every cleanup box unticked), so nothing reclaims these but a human.
Reuse is SAFE for sequential runs: Cargo's `.cargo-lock` blocks a second process rather than
corrupting the dir (`src/compiler/layout.rs`, `Layout::new` — "will block if the directory is
already locked"). Mint a fresh dir ONLY to diagnose an HK8 recurrence, and DELETE it in the same
session. Reclaim the coverage dir explicitly — `cargo llvm-cov clean --workspace` — because
cargo-llvm-cov cleans only pre-run for correctness and never reclaims after itself.

**⚠ THE GATE MUST FAIL LOUD.** An earlier version ended `|| echo "PARTITION $N FAILED"`, which SWALLOWS
failures: when executed literally, partition 6 failed, `cargo xtask coverage` exited 100, and the block
still returned exit 0. **`GATE_RESULT: PASS` with exit 0 is the ONLY pass.**

**`cargo xtask --help` DOES NOT WORK** — `xtask/src/main.rs:32` is a hand-rolled
`std::env::args().nth(1)` match with no clap. Valid tasks: `ci`, `fmt`, `lint`, `test`, `coverage`,
`size`, `env-guard`, `reclaim`. (`main.rs:34` is the hand-rolled `args().nth(1)` match; `:32` is `COVERAGE_FLOOR`.)

```bash
set -o pipefail
export PATH="/Users/evanschultz/.cargo/bin:$PATH"
export GATE_TARGET=/private/tmp/hylla-gate   # STABLE + REUSED. Never mktemp -d — see DL-167.
# MEASURED 2026-08-09: `debug/incremental` was 19-21 GB of hylla-gate's 44 GB, and 3.0 GB of
# hylla-gate-tauri's 14 GB — ~22 GB of PURE CACHE. Incremental compilation is a win for an
# edit-compile loop and a LOSS for a gate dir, which runs full-workspace suites where almost nothing
# is reused. Turning it off is the single largest standing-disk lever available (58 GB -> ~36 GB).
# `debug/deps` (16 GB) is NOT comparable waste: 25 crates x test binaries each statically linking
# libsql-ffi, 20 tree-sitter grammars, pdfium, rustls, tauri. `debug = "line-tables-only"` already
# minimizes it; that figure is near the floor for this dependency set.
export CARGO_INCREMENTAL=0
# TEST_DEBUG only — and NOT `CARGO_PROFILE_DEV_DEBUG` (research-verified 2026-08-09). Cargo Book
# profiles.md:473-481 gives first-match-wins precedence: `[profile.dev.package."*"]` is rank 2, a
# `CARGO_PROFILE_DEV_*` env var is rank 4. Our `"*"` override already sets `debug = false`, so it
# WINS over the env var and DEV_DEBUG=0 would buy ~nothing. The gate's only dev-profile step is
# clippy (check semantics: .rmeta, no .o, no linked binaries).
# TEST_DEBUG=0 is the real lever: on macOS `split-debuginfo` is unpacked, so workspace DWARF lives in
# .o files — measured 3.55 GiB across 52,565 .o files in a 17.7 GiB debug/deps, ALL workspace crates.
# COST, accept it knowingly: `debug = "line-tables-only"` is documented as the minimum that keeps
# filename/line in backtraces; `0` is none. A failing gate gives a symbol-only backtrace — re-run
# without this var, or in the workspace target/, to debug. Acceptable ONLY because the gate dir is
# disposable and the workspace target/ keeps line-tables-only.
export CARGO_PROFILE_TEST_DEBUG=0
mkdir -p "$GATE_TARGET"; echo "GATE_TARGET=$GATE_TARGET CARGO_INCREMENTAL=$CARGO_INCREMENTAL CARGO_PROFILE_TEST_DEBUG=$CARGO_PROFILE_TEST_DEBUG"
GATE_FAILURES=""
step() { echo "=== $1 ==="; shift; "$@" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: $*"; }

step env-guard env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask env-guard
step fmt       cargo fmt --all -- --check
step clippy    env CARGO_TARGET_DIR="$GATE_TARGET" cargo clippy --all-targets --all-features --workspace -- -D warnings
step discovery env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run --workspace --all-features --no-run

for N in 1 2 3 4 5 6; do
  step "partition $N/6" env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run \
    --workspace --all-features --partition "count:$N/6" --test-threads=8 --no-fail-fast
done

step coverage env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask coverage
step size     env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask size

if [ -n "$GATE_FAILURES" ]; then
  printf 'GATE_RESULT: FAIL%b\n' "$GATE_FAILURES"; false
else
  echo "GATE_RESULT: PASS"
fi
```

**A reported SKIP is not a false pass — but it is not a pass either; name every skipped tier.** Then:
affected non-Rust gates; orchestrator commits and runs `graphify update .` after every commit;
refreshes this handoff; then pushes (explicit consent) and pins CI to the exact SHA. The ORCHESTRATOR
may `git add -N` untracked files before diff review — **subagents never stage** (HYLLA.md §6).

Sandbox note: loopback-bind tests fail under sandbox solely because local port binding is denied —
rerun that partition outside the sandbox for the authoritative result.

## 7. STANDING CONSTRAINTS

- **Every governance/doc edit gets a Sol falsification pass before it is done.** This has caught
  BLOCKING errors in orchestrator doc output four sessions running — including a ruling that would
  have PRESERVED the secret leak it was meant to remove, and an invariant that contradicted another
  invariant in the same file. Never a formality.
- **Capability-ABSENCE claims are BLOCKED** from any doc until an accept-vs-control probe plus a second
  independent lens have attempted refutation (`docs/CASCADE_METHODOLOGY.md` §11.2). **`--help` is NOT a
  sufficient oracle** — real flags are hidden from it.
- **Codex-failure fallback is the BUILT-IN Agent tool, never the API.** On `codex exec` failure (exit
  143 / `CODEX_EXHAUSTED`), re-dispatch the SAME role via the Agent tool — subscription billing.
  **NEVER `claude -p`, never `ANTHROPIC_API_KEY`.** This is a DIFFERENT case from HYLLA.md §12's
  carve-out, which permits headless `claude -p` for codex-ORCHESTRATED dev under stated controls.
- **The dogfood DB delete is PRE-AUTHORIZED** (dev, 2026-07-14) — do not re-ask. **This does NOT waive
  HYLLA.md §3's G12 deletion preflight** (exact canonical/`lstat` identity, device/inode, link count,
  byte size, SHA-256 against `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`). Pre-authorized means
  "do not ask permission", not "skip verification".
- **Refresh graphify BEFORE dispatching any drop**, not only after commits.
- Line numbers from ANY source are hints to RE-DERIVE.
- **Never push without explicit consent. Never bulk-delete without explicit consent.**

## 8. GOTCHAS — MOVED

Always-true operational hazards live in **`HYLLA.md` §11**, which every harness loads. They are not
current state, so they do not belong in this file (DL-203, one-fact-one-home). This section
previously duplicated four of them and stated the `count(*)` hazard in a form DL-192 had already
refuted by execution.

**Current-state hazard, still live and NOT a §11 gotcha:** an unauthorized throwaway crate remains
at `/tmp/hylla-content-error-bound-4824db2c` (verified present 2026-08-09). The earlier
`/private/tmp/hylla-falsification-nextest` is GONE. **Every Sol dispatch prompt must pin
`CARGO_TARGET_DIR` to a standing dir, or DL-167 recurs through the lens rather than through the
orchestrator** — the hardened recipe in `.claude/skills/cascade/SKILL.md` now does this.

## 9. SIBLING REPO `lagom` — ACTIVE CASCADE, UNCOMMITTED WORK, DIFFERENT RULES

**`/Users/evanschultz/Developer/hylla/lagom/main` @ `5c7ac1a`. The developer OWNS lagom and asked for
this fix. It is NOT a Hylla worktree and Hylla's rules do NOT apply there.**

**READ FIRST, every time:** lagom's own `CLAUDE.md`, `CASCADE_METHODOLOGY.md` (584 lines), `SPEC.md`
§3/§13, `SECURITY.md`. Differences that bite:
- **NOBODY BUT THE DEVELOPER RUNS GIT THERE** — no commit/push/add/tag/publish by orchestrator or any
  dispatched role. `cargo`/`just` ARE permitted (working-tree mutation is not a git mutation).
- **Gate is `just ci`**, not `cargo xtask ci`. It does NOT cover `lagom-py`, `lagom-wasm`/`go/`
  (workspace-excluded) — those need `just py*`, `just wasm`, `just go-test`.
- Droplet budget: **≥3 symbols / >80 LOC / >3 files** ⇒ sub-plan.
- **ABSOLUTE-CLAIM RULE (HARD) binds DISPATCH LANGUAGE**: a brief must say *"state exactly what is
  enforced and cite the lock"*, NEVER *"document X as fail-closed"*.
- **NO DRIFT**: a behavior change in `lagom-core` must propagate to CLI, Python, Node/TS, Go/wasm. A
  capability in one binding and missing in another is a BUG, not a backlog item.

### THE DEFECT (measured by probe d1 against `5c7ac1a`, executed)
`lagom_core::Policy`/`ToolPolicy`/`Constraint` derived `Deserialize` with **no `deny_unknown_fields`**,
so a misspelled key was SILENTLY DROPPED and `#[serde(default)]` substituted a WIDER policy:

| input | was | consequence |
|---|---|---|
| `default-presence = "drop"` | `Ok`, `default_presence = Keep` | sealed sandbox became **passthrough** |
| `{"tools":{"s":{"arg":{…pin…}}}}` | `Ok`, `args: {}` | **pin VANISHED; agent regained the argument** |
| `{"range":{"min":1,"maximum":5}}` | `Ok`, `Range{min:Some(1.0),max:None}` | **half the bound vanished, looked valid** |

**Worst part is not a typo scenario:** `default-presence` (kebab) is CANONICAL on the `lagom.toml`
face while core expects `default_presence` (snake), and each face rejects the other's spelling — a
copy-paste hazard between `lagom.toml` and mint JSON. Highest exposure was
`lagom-proxy/src/lib.rs:104` `parse_dynamic_overlay` (the `from_value` is `:108`), **SPEC §8.1's per-agent scoping mechanism**.

### DONE — uncommitted in the working tree, `just ci` GREEN
`crates/lagom-core/src/policy.rs` — `deny_unknown_fields` on `Constraint` (`:60`), `ToolPolicy`
(`:105`), `Policy` (`:134`), each with a doc comment citing its named lock inline per the
ABSOLUTE-CLAIM RULE. `crates/lagom-proxy/src/lib.rs:274` `mint_typoed_dynamic_overlay_key_is_rejected_not_silently_widened` — the overlay lock, **0 production LOC**.
Every guard proven red-able by toggling it off and reproducing d1's payload verbatim.
Developer rulings captured: route embedders through `lagom_config::load()` (NO `alias` on core;
Hylla already does this via `79db4810`) · accept the 0.x hard-error break on py/node/Go · accept the
regenerated committed `go/internal/wasmbin/lagom.wasm`.

### RESIDUAL — must reach the docs, do NOT let it be lost
`deny_unknown_fields` guards struct FIELDS. A typo'd **tool name** or **argument name** is a
`BTreeMap` KEY and is structurally uncatchable by it — `{"tools":{"serch":…}}` deserializes `Ok`.
That class is caught by `lagom-core/src/validate.rs:48-52,61-66` as `ProxyError::Drift` at
spawn/serve **against a live upstream**, NOT at mint time. So: a misspelled POLICY-SCHEMA key now
fails loud at mint; a misspelled TOOL/ARG name still passes mint.

### REMAINING NODES
`d7` parity fixtures (`expect: "err"` cases; verify py/node parity runners rebuild from source
first) · `d8` `just wasm` + `just go-test` + `just go-parity` (blocks d7 — go-parity embeds the
COMMITTED blob and would grade new err-cases against a stale engine) · `d9` Python · `d10` Node/TS ·
`d12` docs (CHANGELOG/README/FEATURES — owes the residual above, and `lagom-proxy/src/lib.rs:102-103`'s
"never swallow" claim which d1 FALSIFIED and the guards have since made true) · `d11` closeout.
`d6` (mint-record strictness, `mint.rs` — 4 types, over budget) is ADJACENT and prunable.
