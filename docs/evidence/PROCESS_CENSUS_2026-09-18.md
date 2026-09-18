# Cascade process census, cascades 31-64 (2026-09-18)

Research subagent report (cas_research, read-only), landed from its hand-back. Scripts (session scratchpad):
census.py, gitweek.py, extra.py, attrib.py. Path-prefix matching makes "code landed" counts an UPPER BOUND;
items marked ESTIMATE are estimates.

**Verdict:** 5,429 records for cascades 31-64; 95 completed builds (1.7% of records). Since 2026-08-01 product
code is 16% of changed lines (about 53% excluding raw evidence dumps).

## Records per cascade (totals)
5,429 records: 396 plan, 1,102 build, 3,679 QA twins (530 are -rN rounds). Status: 3,209 pending, 871 complete,
1,279 failed (refuted lenses and superseded nodes), 266 superseded. Plan-QA families reaching round 2: 481, of
which 267 hit the DL-237 cap; 11 went past it. Other kinds: seal 54, probe 76, audit 46 (1 complete), research
39, human-verify 37. QA outcomes: 1,999 pending, 735 supported, 778 refuted, 149 failed with no verdict.
Whole tree 00-64: 9,462 records.

## Build droplets and whether code landed
| c | builds | complete | commit touching its paths |
|---|---|---|---|
| 31 | 86 | 54 | 46 |
| 37 | 160 | 14 | 10 |
| 38 | 37 | 8 | 6 |
| 39 | 35 | 7 | 5 |
| 44 | 34 | 2 | 2 |
| 46 | 53 | 4 | 4 |
| 49 | 98 | 1 | 1 |
| 54 | 47 | 1 | 1 |
| 59 | 14 | 1 | 1 |
| 63 | 3 | 3 | 3 |
| all other cascades | 535 | 0 | 0 |
| TOT | 1102 | 95 (8.6%) | 79 (7.2%) |

122 of 163 failed builds are superseded, not refuted. 16 complete builds have no matching commit. Of 355 product
commits since 2026-09-02, only 87 (25%) fall inside a complete build's window; about 60% of product commits
were made without the records (ESTIMATE).

## Git since 2026-08-01 (added+deleted lines, no merges)
| week | commits | product lines | process lines | product share |
|---|---|---|---|---|
| W32 | 197 | 20,355 | 18,830 | 52% |
| W33 | 86 | 369 | 16,695 | 2% |
| W35 | 491 | 15,029 | 27,049 | 36% |
| W36 | 1313 | 48,714 | 80,963 | 38% |
| W37 | 400 | 18,486 | 71,266 | 21% |
| W38 | 110 | 9,945 | 359,558 | 3% |
| TOT | 2597 | 112,898 | 574,361 | 16% |

docs/evidence is 474,549 of the process lines (raw dumps); without it product is ~53% of authored lines. Top
process sources: .claude/skills/cascade 35,040; HANDOFF.md 16,870; MVP_DECISIONS_LOG.md 10,091. Commit subjects:
1,589 docs, 262 feat, 406 fix, 235 test.

## Time to first build
24 of 34 cascades never completed a build: 32-36, 40-43, 45, 47, 48, 50-53, 55-58, 60-62, 64. Cascade 50: 762
records, 0 builds complete. 52 (LSP ingest) 0/21 and 53 (node ids) 0/20 — both foundation work.

## Open backlog (pending, in_progress, blocked) — 3,279 open in 31-64
QA twins: 1,468 build-QA twins waiting on pending builds; 207 plan-QA twins on pending plans; 227 twins whose
target is superseded/failed (can never run); 26 build-QA twins on complete targets, unrun. Builds: 832 waiting on
an open/failed blocker; 12 ready but never dispatched. Plans: 173 with children still open; 71 never decomposed.

## The five most damning numbers
1. 8.6% — 95 of 1,102 build droplets reached complete.
2. 68% of records are QA twins; 1,999 still pending (21x the completed builds).
3. 24 of 34 cascades have 0 completed builds, including the DL-345 foundations (52, 53).
4. Plan-QA hit the cap in 267 of 481 round-2 families (55%).
5. Product is 16% of changed lines since 2026-08-01; 3% in W38.
