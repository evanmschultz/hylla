# R3 — HYLLA.md (769 lines)

> Researched by `cas_research`, transcribed by the orchestrator: that persona holds no `Write`/`Edit`
> tool, so it could not create this file. Misrouted dispatch, orchestrator's error. The research is
> the agent's; only the transcription is mine.

## Counts — 45 rows

| verdict | n | disposition | n |
|---|---|---|---|
| VERIFIED true-as-written | 18 | KEEP | 19 |
| CONTRADICTED | 9 | FIX | 18 |
| STALE | 10 | CONSOLIDATE -> docs/HANDOFF.md | 5 |
| DUPLICATE | 6 | ASK | 3 |
| ORPHANED | 1 | DELETE | 0 |
| UNVERIFIED | 1 | | |

**Zero `DELETE`.** Every §1 normative MUST is `KEEP` — the file declares itself normative
architecture, and deleting an invariant because today's code satisfies it destroys the invariant.

## §8 self-violations: 33, not the 11 claimed at `:579`

Stale-low by roughly 3x. Lines matched on dated correction / "the former" / "was X now Y" /
"SUPERSEDES" / "retired" / "obsolete" / dated measurement / "round N", excluding `:566` and `:574`
which are the rule text legitimately quoting the banned phrases:

`14, 23, 251, 261, 405, 408, 425, 430, 434, 437, 452, 453, 530, 560, 579, 625, 626, 629, 631, 632,
635, 639, 641, 644, 650, 668, 678, 681, 684, 709, 712, 721, 742`

Concentration: §10 crate table 10 of 33 · §11 six · §5 five. Four (`452-453`, `668`, `721`, `579`)
plausibly qualify for §8's own "single line naming a past error, load-bearing" carve-out, giving
**~29 clear violations**. Borderline and probably KEEP under the carve-out: `:17` (AGENTS.md
deleted), `:22` (§0-STOP/§0-NOW gone), `:604` (DL-103 migration stop).

## The five that matter

| # | finding | disposition |
|---|---|---|
| 1 | **Every SPEC `§n.n` citation is DANGLING.** DL-220 rebuilt `SPEC.md` around stable `INV-nnn` ids; `SPEC.md:5` says verbatim "Ids are stable and never renumber — cite `INV-nnn`/`DES-nnn`, never a section number." `grep -c '1\.1\.[0-9]' SPEC.md` = **0**; `grep -c '^\*\*INV-'` = **155**. HYLLA.md cites ~18 dead section numbers, including `:133` "(SPEC §2197)" against a 770-line file. | FIX ×18 |
| 2 | **DL-234 names `HYLLA.md:134` a defect BY LINE and it is still unfixed.** The ruling reads "Five active documents MANDATE the repealed behaviour and are now defects to reconcile: `SPEC.md:211-212` (INV-077), `HYLLA.md:134`, …". `:133-134` still says "Ingest = reconcile path (stranded working rows -> fail-loud report + auto-clean)". DL-234 REPEALED auto-clean; ingest now REFUSES. | FIX |
| 3 | **DL-209 through DL-238 — thirty ratified rulings — are absent from HYLLA.md entirely.** Highest DL cited is DL-208. By the file's own header ("a clause present in a record and absent here is a DEFECT HERE"), §1 is missing DL-217/218/219/221/222/223/224/227/231/233 and §5/§6 the DL-210/211/212/213/215/216/230/235/236/237/238 process stack. §5's builder row still cites the DL-143 budget that **DL-213 supersedes and DL-215 re-partitions**. | FIX, large |
| 4 | **Three cross-references have rotted into FALSE statements about HYLLA.md's own other sections.** `:252` says §7's bage pointer "carries the same stale `@main`" — §7 `:534-536` already says tag `v0.8.4`. `:644` says "§1's secrets bullet says 'DROPPED at SCHEMA_VERSION = 10'" — §1 `:168-175` says no such thing. `:650` says "§2 advertises the floor as '(hard)'" — §2 `:260-263` already carries the correction. **Self-referential correction narrative is self-invalidating**, and this is the structural argument for deleting all of it rather than maintaining it. | DELETE the narrative |
| 5 | **§11's dated disk figures are all rotted and its "exactly TWO gate dirs" is false.** Measured: `/private/tmp/hylla-gate` 9.8G, `-tauri` 0B, and a **THIRD** dir `/private/tmp/hylla-gate-embrow` exists — against `:678` "~58 GB across the TWO standing dirs". `:712` says 266 GB; `du -sh target` = **21G**. The guidance stays; the numbers go. | FIX |

## Verified correct — keep as written

`Cargo.toml:43` bage `tag = "v0.8.4"` · `graphify 0.9.32` with a live `skill is from graphify 0.9.11`
skew warning · `@cosmos.gl/graph 3.3.0` at `app/package.json:33` · terax `0.8.5` at `:4` ·
`[profile.test] opt-level = 1` at `Cargo.toml:108-109` · `[profile.dev.package."*"] debug = false` at
`:100-101` · `crates[27]` really is 27 rows = 25 crate dirs + `xtask` + `app/`.

Twelve of fourteen sampled `file:line` citations hit their claimed symbol exactly. **Two drifted:**
`apply_token_budget` is `rank.rs:265` not `:267` (orphan status re-confirmed — only a `lib.rs:42`
re-export plus tests), and fe-api plain `search` is `api.rs:339` not `:343` (`:343` is `node_detail`).

## Unsettled — developer rulings owed

1. **Where the operational mass goes.** §2.1's gate recipe, §3's G12 acceptance paragraph, §11's
   gotchas and ~90% of §10's crate table are OPERATIONAL, not constitutional. DL-203 sends state to
   `docs/HANDOFF.md`, but HANDOFF is already 1331 lines and always loaded. A third home
   (`docs/OPERATIONS.md`) may be right. **ASK.**
2. **DL-238 vs `HYLLA.md:735-737`.** §11 says `sed`/`awk`/`python3 -c` "are blocked by the command
   classifier"; DL-238 inverts the gate design for QA personas toward an OS sandbox. Whether §11 is
   now wrong or merely narrower depends on post-DL-238 `subagent_gate.py` state, which R3 did not
   read. **UNVERIFIED.**
3. **§5's two "WHY load-bearing" paragraphs** (`:452-456` the Opus blind spot, `:481-486` the seven
   byte-verified errors) are history by the §8 falsifier, but they are the ENTIRE justification for
   the two-lens policy. Carve-out, or rewrite as an invariant? **ASK.**
4. `crates[27]` counts 25 crates + xtask + app/. Relabel or split — cosmetic, but the header
   misreports its own domain.

## SEARCHES RUN

`grep -n '^#\{1,3\} ' HYLLA.md` · `grep -nE 'corrected|former|was [A-Z0-9]|SUPERSEDED|Measured 202|round [0-9]' HYLLA.md` ·
`ls -d crates/*/ | wc -l` · `grep -n 'bage' Cargo.toml` · `grep -c '1\.1\.[0-9]' SPEC.md` (=0) ·
`grep -c '^\*\*INV-' SPEC.md` (=155) · per-citation `head -n N file | tail -1` across 17 targets ·
`grep -rn 'apply_token_budget' crates/` · `graphify --version` · `du -sh /private/tmp/hylla-gate*` ·
`ls -d /private/tmp/hylla-*` · `du -sh target` · `grep -cE '^## DL-[0-9]+' docs/MVP_DECISIONS_LOG.md`
(=241 headings, max DL-238) · `grep -n 'HYLLA\.md:[0-9]' docs/MVP_DECISIONS_LOG.md` · existence checks
on 12 referenced paths. Located via graphify/rg; every hit confirmed by reading real bytes.
