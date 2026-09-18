# Triage of open cascades 31-62 (2026-09-18)

Research subagent report (cas_research, read-only), landed from its hand-back. open/fail/done = plan+build nodes
only. "Code landed" from complete-build outcome SHAs or title match (INF). Verdicts are RECOMMENDATIONS pending the
developer's ruling. Ingest facts re-verified: no LSP use and no calls edges in crates/hylla-ingest.

| # | objective | open/fail/done | code landed | verdict |
|---|---|---|---|---|
| 31 ECR | artifact-pane e2e on a mutated corpus | 4/29/54 | yes (54 builds) | CLOSE — goal met |
| 32 RM | state out of prose, reach dogfooding | 81/2/0 | none | CLOSE — moved to 35 / done by HANDOFF rewrite |
| 33 WS | discharge a split verdict | 0/3/0 | no | CLOSE — withdrawn |
| 34 CORS | stop pages reaching mutating routes | 3/2/0 | 2f5f6313 | RE-CUT — read-route privacy only |
| 35 DC | attended desktop ingest + GDD control | 59/8/0 | none | CLOSE — premise corrected |
| 36 SB | bind a terax space to a corpus scope | 23/20/0 | none | CLOSE (INF) |
| 37 PG | prompt groups; full enrichment default | 151/16/14 | yes (INF) | RE-CUT — DL-337 item 4 obligations + seeding |
| 38 DG | production CLI + full ingest | 27/10/8 | yes | KEEP after foundation |
| 39 HD | harness surface declared | 28/10/7 | yes | RE-CUT / fold into 44 |
| 40 AP | adopt astra; cascade-state holes | 13/34/0 | no | CLOSE — superseded by DL-329-333 |
| 41 GI | refuse destructive ingest; paired-copy GDD | 7/29/0 | tangential | RE-CUT — DL-234 ingest refusal only |
| 42 CP | cascade tooling one entry point | 9/1/0 | no | CLOSE — stop-gap tooling |
| 43 FR | desktop app reaches the product | 24/15/0 | none | RE-CUT (INF) — dev/stable split only |
| 44 HC | hardcodes-nothing violations | 29/6/2 | yes | KEEP (hold) |
| 45 WA | workflow starts, iterates, escalates | 52/10/0 | none | KEEP (hold) |
| 46 HG | generation through the harness | 31/25/4 | yes | KEEP |
| 47 SF | summary describes what code does | 10/2/0 | none | KEEP after 46 |
| 48 CK | byte-preserving reads, typed key | 8/2/0 | upstream | KEEP (hold behind 44) |
| 49 PF | pins current | 104/42/1 | yes then removed | CLOSE — replaced by 51 |
| 50 CE | chunk nodes, summary vectors, honest modes | 205/11/0 | none | RE-CUT hard — unit eligibility, containers summary-only, labelled structural mode |
| 51 PB | pins current (72h) | 25/4/0 | yes (INF) | KEEP — parallel |
| 52 LI | LSP-assisted ingest | 35/1/0 | 0 | RE-CUT top priority — contract contradicts DL-345 |
| 53 NI | two ids; uuid on every row | 27/4/0 | 0 | RE-CUT — artifact-relative ids first |
| 54 CD | topological community detection | 33/17/1 | doc only | KEEP after foundation |
| 55 CR | exact-sense concept refine | 7/1/0 | 0 | KEEP (hold) |
| 56 SD | live search defects | 18/1/0 | none | KEEP + exact-search default |
| 57 RP | refutation bubbles on real edges | 6/1/0 | 0 | KEEP (hold; needs 52) |
| 58 KL | kanban <-> agents over MCP | 5/1/0 | 0 | KEEP (hold) |
| 59 ST | set-based traversal | 14/2/1 | f2d9b17b | KEEP (hold) |
| 60 FR3 | finalize-then-die recovery | 8/1/0 | 0 | KEEP |
| 61 DD | rulings gating dogfood | 1/0/0 | n/a | CLOSE — ruled |
| 62 CC | index + width as declarations | 11/0/0 | 0 | KEEP after exact default |

Unowned rulings (need a node): DL-346 item 1 branch-true ingest; item 2 exact-search default; item 4 pairing
checks by enclosing function; item 5 content stored once with ordered edges reproducing raw bytes; item 6
benchmark harness incl. graphify; drift audit C1/C2 calls/references in the enrich frontier and dependency
summaries in the agent context.

MVP order recommended: (1) 52 re-cut + a new ingest-foundation root (LSP-first, loud failure, calls/refs feeding
the frontier, tiers above the file, branch-true, content once); (2) 53 re-cut, artifact-relative ids; (3) 46;
(4) 50 re-cut; (5) 38; (6) 56 + exact default; (7) 41 re-cut; (8) benchmarks, then 54, then 62. Parallel: 51, 60.
Hold: 37, 39->44, 44, 45, 47, 48, 55, 57, 58, 59, 43. Close: 31, 32, 33, 35, 36, 40, 42, 49, 61.
