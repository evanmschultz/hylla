# R7 — `docs/MVP_DECISIONS_LOG.md` consolidation analysis

Slice: `docs/MVP_DECISIONS_LOG.md`, 8340 lines, 241 `## DL-` headings (DL-1..DL-238 plus DL-36b,
DL-40b, DL-40c). No gaps, no duplicate numbers (`grep -o '^## DL-[0-9a-z]*' | sort -n | uniq -d` =
empty). **DL-238 (line 8277, dev-ruled 2026-08-26) IS the last entry**; the file ends at 8340 inside
DL-238's own falsifiable clause. Nothing was appended after it.

**CARVE-OUT RESPECTED.** `HYLLA.md` §8: the log *"is append-only BY DESIGN and deliberately retains
superseded claims — that IS its function."* **Zero `DELETE` dispositions are proposed in this file.**
A superseded entry is not a defect; it is the record doing its job. Every row below is `KEEP`,
`FIX`, or `ASK`.

## 1. Supersession table (primary deliverable)

Status vocabulary:
- `LIVE` — nothing in the log claims to amend or supersede it.
- `AMENDED` — a later dated ruling changes PART of it; the rest still binds. Resolve BOTH entries.
- `SUPERSEDED` — a later dated ruling replaces it in full, or replaces the only clause it carried.
- `DISPUTED` — a later ruling reverses it in substance but does NOT name it. Precedence rule
  (`HYLLA.md` header) says reversal *"requires a new dated ruling naming what it supersedes"*, so
  the earlier entry technically still binds. `ASK`.

Counts: **209 LIVE · 23 AMENDED · 9 SUPERSEDED** (of 241).

Only the 32 entries carrying a relation have a non-`LIVE` status; the relation was extracted
by grepping SUPERSEDES/SUPERSEDED/AMENDS/CORRECTS/REPEALS/REPLACES across all 8340 lines (86 hits)
and reading each hit's own DL. `line` = the `## DL-` heading line in the current file.

| DL | line | title | status | changed-by | what changed |
|---|---|---|---|---|---|
| DL-1 | 28 | Trust-boundary surface split codified (dev-ruled, orch-worded) | LIVE | — | — |
| DL-2 | 36 | pdfium plan amended: wasm-first OUT, subprocess+OS-sandbox PRIMARY (research-verified) | LIVE | — | — |
| DL-3 | 47 | V6 builder precedence decision RATIFIED | LIVE | — | — |
| DL-4 | 53 | V6 falsification REFUTE-1 accepted → fix round before commit | LIVE | — | — |
| DL-5 | 61 | V2 re-split V2a→V2b + three fork rulings (orch-ruled under mandate) | LIVE | — | — |
| DL-6 | 77 | SPEC.md graph re-extraction: thin sample rejected, deep re-extract forced | LIVE | — | — |
| DL-7 | 83 | Size/functionality posture (dev-ruled, orch-worded into docs) | LIVE | — | — |
| DL-8 | 91 | FE graph-rendering stack RATIFIED: sigma.js v3 + graphology (research wf_6a514011) | LIVE | — | — |
| DL-9 | 107 | V2b re-split accepted: batch working-advance primitive (V2a2) before leg rewiring | LIVE | — | — |
| DL-10 | 120 | Wave-2 planning ratifications (decks in docs/WAVE2_PLAN.md, workflow wf_b5a3599f) | LIVE | — | — |
| DL-11 | 154 | Mid-session deletions visible at HEAD; advance_working_set gains Close op; V2b tri-split | LIVE | — | — |
| DL-12 | 169 | T1 trust substrate: falsifier REFUTED round-1 — asymmetric case rule + root reject | LIVE | — | — |
| DL-13 | 181 | FE graph stack DE-RISKED — sigma.js confirmed at 50k, spike kept as GraphView seed | LIVE | — | — |
| DL-14 | 194 | Trust-match Unicode: NFC + simple-fold, then STOP; residuals documented not chased | LIVE | — | — |
| DL-15 | 209 | T1 CLOSED — trust gate committed (fec418c); focaccia Full-fold deviation ratified | LIVE | — | — |
| DL-16 | 220 | V2b landed in three parts; F1 window-overlap must-fix in progress; F2→V7 | LIVE | — | — |
| DL-17 | 238 | Track V L3: V3a promote_working landed; V3b MCP tool deferred; V4/V7 fix round | AMENDED | DL-60 | receive-hash clause SUPERSEDED (:1236); rest stands |
| DL-18 | 256 | Raw band-0 mints = systemic pre-existing gap; targeted data-loss closure + deferred sweep | LIVE | — | — |
| DL-19 | 276 | CORRECTION: my sub-SCALE belt-guard was WRONG — band-0 is legitimate GDD state | LIVE | — | — |
| DL-20 | 292 | V-band0 verified+committed (702b7fc); create/move-after-ingest HIGH must-fix uncovered | LIVE | — | — |
| DL-21 | 309 | Root cause: ALL V2b GDD legs wrote working via apply() pre-V7-guard; G-sweep closes class | LIVE | — | — |
| DL-22 | 322 | RULING (flag for dev): git-ordinal ingest records version=NULL, not a raw ordinal | AMENDED | DL-24 | version=NULL interim superseded once RM14 unit lands (:367) |
| DL-23 | 348 | Wave-2 dispatch rule: serialize Storage-PORT changes; a required trait method ripples to ALL implementors | LIVE | — | — |
| DL-24 | 362 | Dev rulings at handoff review (2026-07-13, pre-ultracode-resume) | LIVE | — | — |
| DL-25 | 376 | V-disc plan ratified (3 serial units) + BC1 inventory truth: 3 prod sites, not ~60 | LIVE | — | — |
| DL-26 | 410 | Group 1 FE plan ratified (19 units, wf_1a6cc46d) + 8 rulings | LIVE | — | — |
| DL-27 | 433 | Wave-B halt at FE1b = cross-unit defects in landed wave-A code (QA working as designed) | LIVE | — | — |
| DL-28 | 456 | CI restructure: lint ∥ test blocking, coverage advisory on hosted runner | SUPERSEDED | DL-31 | advisory-on-push stopgap (:527) |
| DL-29 | 471 | Wave B2 landed; FE1e exposed FE1c defects its own QA missed; fix wave dispatched | LIVE | — | — |
| DL-30 | 489 | FE1 GraphView + T4 COMPLETE; root-cause corrections; wave-C + workflow-engine dispatch | LIVE | — | — |
| DL-31 | 507 | CI root cause = cache-starvation loop (not a hang); composite best-practice fix (supersedes DL-28) | LIVE | — | — |
| DL-32 | 535 | FE wave C complete (FE2-FE4c); FE lane done except FE5 (blocked on engine) | LIVE | — | — |
| DL-33 | 549 | Weights lane deck ratified (Wt1→Wt2a→Wt3 serial, Wt2b∥, Wt4, Wt2c, Wt5-doc); 9 rulings | LIVE | — | — |
| DL-34 | 574 | W3 rquickjs hook sandbox SHIPPED (731a1c4); OOM classification host-owned; upstream GC hazard tracked | LIVE | — | — |
| DL-35 | 592 | MAST audit evidence-check reframed to bias-UNKNOWN (dissolves the shell-lexer whack-a-mole) | LIVE | — | — |
| DL-36 | 620 | MAST static classifier goes TWO-VALUED (never accuses); the audit AGENT renders the verdict | LIVE | — | — |
| DL-36b | 647 | W8 EVIDENCED also goes CONSERVATIVE (symmetric completion); exotic false-EVIDENCE = documented residual | LIVE | — | — |
| DL-37 | 665 | Coverage → own workflow; ci.yml comment corrections; nextest global-timeout; killpg postmortem caveats (external sol/xhigh review) | LIVE | — | — |
| DL-38 | 694 | W9/G14 interleave rulings; codex-sol dual-role pattern operational | LIVE | — | — |
| DL-39 | 726 | W9 + G14(A/B/D) GROUP COMPLETE — engine↔harness bridge live-proven; residual ledger to DEFERRED | LIVE | — | — |
| DL-40 | 750 | LSP ruling: BYO-binary ratified; NO GDD edits without the language's LSP; bage persistent-LSP = required cross-repo work; LSP edge-resolution gap surfaced | LIVE | — | — |
| DL-40b | 774 | Untrusted-repo LSP: static-only STAYS the default; sandboxed-LSP tier = ROADMAP RM23 | LIVE | — | — |
| DL-40c | 788 | Untrusted tree-sitter: maximize static cross-file edges NOW; trust dialog CONFIRMED shipped | LIVE | — | — |
| DL-41 | 811 | Embedding input-cap guard + model tiering/customization surfaces + harness usage skills; OUR dev/tests = OpenAI embeddings | AMENDED | DL-114 | Luna-specific quality recipe + dogfood.db naming superseded (:2708) |
| DL-42 | 852 | Groups A+B build rulings (orch, 2026-07-14, ultracode run; planner-surfaced forks ratified at dispatch) | AMENDED | DL-81 | haiku/sonnet dispatch rows superseded (:1870) |
| DL-43 | 875 | Wt2c2c veracity-intent CAS: groundwork COMMITTED, falsifier verdict = REWORK REQUIRED (2026-07-14 EOD) | LIVE | — | — |
| DL-53 | 899 | bage lane COMPLETE (bage 9ddbc22 = tag v0.8.0, 2026-07-17) — S1/XB1/XB2 shipped, hylla pin bumped | LIVE | — | — |
| DL-54 | 926 | Group C Track S/Xf wave verdicts + XH2 six-round history (orch, 2026-07-17/18) | LIVE | — | — |
| DL-55 | 958 | Size budget BUMPED (dev-ruled 2026-07-18): full CLI ≤30 → ≤36 MiB — WG9 closed | LIVE | — | — |
| DL-56 | 966 | XH3 wave-1 verdicts + S3b seam rulings (orch, 2026-07-18) | LIVE | — | — |
| DL-57 | 989 | BF1/S3b landed + bage v0.8.1 + XH3 gate-2 verdicts (orch, 2026-07-18) | LIVE | — | — |
| DL-58 | 1011 | XH3 CLOSED (14ca8f5) + S3b COMMITTED (1ea4417) + bage v0.8.2-v0.8.4 train (orch, 2026-07-18) | LIVE | — | — |
| DL-59 | 1032 | S4 dep-nav COMMITTED (35e0875) — surface subsystem wired into production ingest (orch, 2026-07-18) | LIVE | — | — |
| DL-44 | 1052 | Wt2c2c-r MAJOR-1 design fork ratified: second CAS anchor = CONTENT-HASH (orch, 2026-07-16 dispatch) | LIVE | — | — |
| DL-45 | 1063 | Group C planning ratified (orch, 2026-07-16; 2 fable planners, byte-verified decks — units Sk1a/Sk1b, X0/XB1/XB2/XH1/XH2/XH3/XD1, S1/S2a/S2b/S2c/S3a/S3b/S4) | LIVE | — | — |
| DL-46 | 1097 | Group B wave-1 QA rulings (orch, 2026-07-17; Wt2c2c-r falsification FAIL → fix round; Wt2c2b dual-PASS w/ minors) | LIVE | — | — |
| DL-47 | 1128 | Wt2c2c-r rounds 2-3 verdicts + round-4 ruling (orch, 2026-07-17) | LIVE | — | — |
| DL-48 | 1148 | Wt2c2c-r round-4 verdict + round-5 ruling (orch, 2026-07-17) | LIVE | — | — |
| DL-49 | 1163 | Wt2c2c-r COMMITTED (7932a63, 2026-07-17) — falsification PASS at round 5 + micro-hardening | LIVE | — | — |
| DL-50 | 1178 | Wt2c2a-wire QA verdicts + fix-round rulings (orch, 2026-07-17) | LIVE | — | — |
| DL-51 | 1198 | Wire fix-round-2 rulings (orch, 2026-07-17; L-round proof PASS, falsifier 2 in-surface MAJORs) | LIVE | — | — |
| DL-52 | 1214 | Wt2c2a-wire COMMITTED (0efd978, 2026-07-17) — GROUP B COMPLETE | LIVE | — | — |
| DL-60 | 1229 | Group D forks ratified — L0 dispatch (orch, 2026-07-18) | LIVE | — | — |
| DL-61 | 1255 | Group D L0 verdicts + fix-round rulings + D3 re-split (orch, 2026-07-18) | LIVE | — | — |
| DL-62 | 1302 | Wave-2 verdicts + round-3 rulings (orch, 2026-07-18) | LIVE | — | — |
| DL-63 | 1333 | Wave-3 verdicts + round-4 rulings (orch, 2026-07-18) | LIVE | — | — |
| DL-64 | 1378 | Wave-4 verdicts: F-D1-3 DUAL-PASS; F-B1-4 ruling (orch, 2026-07-18) | LIVE | — | — |
| DL-65 | 1406 | D1 COMMITTED (71e6c27); F-B1-4 premise ruling; wave-6 dispatch (orch, 2026-07-19) | LIVE | — | — |
| DL-66 | 1430 | B1 SHIPPED (bage PR #39); D3s re-split; D1b fix rulings (orch, 2026-07-19) | LIVE | — | — |
| DL-67 | 1465 | Wave-7 verdicts: D1c committed; M-D1b micro; D3s-1a/1b split (orch, 2026-07-19) | LIVE | — | — |
| DL-68 | 1498 | D1b COMMITTED (f556022); D3s-1a round-2 rulings (orch, 2026-07-19) | LIVE | — | — |
| DL-69 | 1532 | F-D3s-1a-2 verdicts + band-0 ruling + wave-10 dispatch (orch, 2026-07-19) | LIVE | — | — |
| DL-70 | 1564 | Wave-10 verdicts: promote re-stamp BLOCKER; seam-close rulings (orch, 2026-07-19) | LIVE | — | — |
| DL-71 | 1600 | Wave-11 verdicts: W11-1 dual-PASS; W11-3 advance-leg closer (orch, 2026-07-19) | LIVE | — | — |
| DL-72 | 1632 | W11-3 gate verdicts: session-band BLOCKERs; W11-4 rulings (orch, 2026-07-19) | LIVE | — | — |
| DL-73 | 1667 | W11-4 verdicts: band-authority unification; W11-5 rulings (orch, 2026-07-19) | LIVE | — | — |
| DL-74 | 1695 | W11-5 items 1/3/4 landed; item-2 re-scope (orch, 2026-07-19) | LIVE | — | — |
| DL-75 | 1709 | W11-5b verdicts: CAS-door authority; W11-5c rulings (orch, 2026-07-19) | LIVE | — | — |
| DL-76 | 1736 | W11-5c verdicts: two last executed shapes; W11-5d rulings (orch, 2026-07-19) | LIVE | — | — |
| DL-77 | 1766 | W11-5d verdicts: pre-closed-end door removal; W11-5e ruling (orch, 2026-07-19) | LIVE | — | — |
| DL-78 | 1791 | W11-5e: THE DOOR HELD; micro W11-5f then D3s COMMIT (orch, 2026-07-19) | LIVE | — | — |
| DL-79 | 1813 | Handoff §0b full-claims audit + fix wave (orch, 2026-07-19) | LIVE | — | — |
| DL-80 | 1852 | First live self-ingest e2e — dogfood corpus builds (orch, 2026-07-20) | LIVE | — | — |
| DL-81 | 1869 | Model-tier ruling refresh + WF-1 handoff claim audit (dev + orch, 2026-07-20b) | LIVE | — | — |
| DL-82 | 1887 | WF-2 plan ratified — 6 forks (orch, 2026-07-20c) | AMENDED | DL-84 | clause (2) bind = reserve-CAS before first durable write (:1919) |
| DL-83 | 1903 | codex #24135 FIXED on 0.144.6 — Option A unblocked (WF-5 live check, 2026-07-20c) | LIVE | — | — |
| DL-84 | 1916 | WF-2 sol-round rulings — TOFU reserve, shadow namespace, test honesty (orch, 2026-07-21) | LIVE | — | — |
| DL-85 | 1935 | D5c hashless graph-only promote ratified (orch, 2026-07-21) | LIVE | — | — |
| DL-86 | 1945 | F2 TOFU refcount design ratified: DB-backed, no auto-reap (orch, 2026-07-21) | LIVE | — | — |
| DL-87 | 1960 | WF-2 sol convergence record + closure (orch, 2026-07-21) | LIVE | — | — |
| DL-88 | 1974 | WF-3 rulings + sol record — GDD concurrency chain closed (orch, 2026-07-21b) | LIVE | — | — |
| DL-89 | 1994 | WF-6c/WF-7 deck ratifications + conflict schedule (orch, 2026-07-21c session 2) | LIVE | — | — |
| DL-90 | 2018 | Size budget raised 36→38 MiB + FE render-scaling unit added (DEV-RULED, 2026-07-22) | SUPERSEDED | DL-252 | Goal is now 40 MiB and explicitly not a hard limit; the FE render-scaling clause is unaffected |
| DL-91 | 2032 | Wave-2 landed: E4A/Em4b/Em4c + FE2 fork A ratified + sol record (orch, 2026-07-22) | LIVE | — | — |
| DL-92 | 2058 | Wave-3 landed: E4B/E6/Em4d/FE2c + authority class hardening (orch, 2026-07-22) | LIVE | — | — |
| DL-93 | 2086 | Wave-4 re-split (orch planning correction, 2026-07-22) | LIVE | — | — |
| DL-94 | 2116 | Wave-4c checkpoint + TWO architectural forks for dev (orch, 2026-07-22) | LIVE | — | — |
| DL-95 | 2143 | Both wave-4c forks RULED (dev, 2026-07-22) | LIVE | — | — |
| DL-96 | 2154 | MOD1 landed + FE3 cosmos research GO (verified pins) (orch, 2026-07-23) | LIVE | — | — |
| DL-97 | 2181 | E4C-0 + FE3a landed, adversarial lenses degraded (orch, 2026-07-23) | LIVE | — | — |
| DL-98 | 2203 | Codex-only built-in-agent policy + 2026-07-23 handoff re-audit (dev + orch) | SUPERSEDED | DL-128 | built-in-only Codex orchestration rule (:3356) |
| DL-99 | 2228 | Runtime-specific agent policy split (dev, 2026-07-23) | SUPERSEDED | DL-128 | built-in-only Codex orchestration rule (:3356) |
| DL-100 | 2240 | Docs-checkpoint gate evidence + local nextest loader/cache finding (orch, 2026-07-23) | LIVE | — | — |
| DL-101 | 2255 | Audit-first architecture rulings before resumed RISKY chain (dev + orch, 2026-07-24) | LIVE | — | — |
| DL-102 | 2280 | FE3b file-reality split + honest measurement contract (orch, 2026-07-24) | LIVE | — | — |
| DL-103 | 2310 | FE3b exact-fixture startup migration = FINDING+STOP (orch, 2026-07-24) | LIVE | — | — |
| DL-104 | 2330 | versioned post-E4C-0 fixture is FE3b authority (dev + orch, 2026-07-24) | LIVE | — | — |
| DL-105 | 2357 | Vite 8 must resolve Cosmos's gl-bench import to ESM (orch + Sol HIGH, 2026-07-24) | LIVE | — | — |
| DL-106 | 2378 | Playwright CLI-repeat provenance self-fail = FINDING+STOP (orch + Sol HIGH, 2026-07-24) | LIVE | — | — |
| DL-107 | 2408 | six camera timings pass; canonical artifact retention lost = FINDING+STOP (dev + orch + Sol HIGH, 2026-07-24) | LIVE | — | — |
| DL-108 | 2451 | isolated durable FE3b evidence + affected locks = GREEN locally (dev + orch + Sol HIGH, 2026-07-24) | LIVE | — | — |
| DL-109 | 2500 | FE3b quiet-tree checkpoint gate = GREEN locally (orch, 2026-07-24) | LIVE | — | — |
| DL-110 | 2519 | functionality/correctness/security/parallelism outrank speed + size targets (dev, 2026-07-24) | LIVE | — | — |
| DL-111 | 2538 | exact optimization values are goals, not MVP/merge needs (dev, 2026-07-24) | LIVE | — | — |
| DL-112 | 2565 | GDD delete/edit CI race: bounded artifact-exclusive delete approved (dev + orch, 2026-07-24) | LIVE | — | — |
| DL-113 | 2601 | dependency/test policy reconciliation + concept-sense and QuickJS safety gates (dev, 2026-07-24) | LIVE | — | — |
| DL-114 | 2643 | G12 rebuilds dogfood from zero; prompt production-wiring gate added (dev + orch, 2026-07-24) | LIVE | — | — |
| DL-115 | 2711 | AF32 atomic initialization + QJS1 crash-band guard landed locally (orch, 2026-07-24) | LIVE | — | — |
| DL-116 | 2763 | graph-native concept-sense identity and retry-safe homonym minting (dev + orch, 2026-07-25) | LIVE | — | — |
| DL-117 | 2795 | CS1 exact-sense chain A-E2 pushed/CI-green (orch + Sol HIGH, 2026-07-25) | LIVE | — | — |
| DL-118 | 2841 | E7b guarded substrate + FE3c-A + atomic Em4f checkpoint pushed/CI-green (orch + Sol HIGH, 2026-07-25) | LIVE | — | — |
| DL-119 | 2902 | Provider authority + guarded submit + accessible fold checkpoint (orch + Sol, 2026-07-25) | LIVE | — | — |
| DL-120 | 2992 | Split/refine architecture rulings + frontend hygiene (developer, 2026-07-25) | LIVE | — | — |
| DL-121 | 3014 | Local frontend-authority checkpoint candidate; publication and consumer closeout pending (orch, 2026-07-26) | AMENDED | DL-123 | artwork-ownership omission (:3054) |
| DL-122 | 3077 | Local frontend-authority checkpoint code gate green; publication pending (orch, 2026-07-26) | AMENDED | DL-123 | artwork-ownership omission (:3102) |
| DL-123 | 3140 | Frontend-authority publication + Hylla, Inc. artwork ownership (developer/orch, 2026-07-26) | LIVE | — | — |
| DL-124 | 3173 | Pre-dispatch E2E/Graphify/MCP audit; native Codex route (developer/orch, 2026-07-26) | LIVE | — | — |
| DL-125 | 3273 | First bounded wave lands locally with live canonical and sealed-MCP proof (orch + Sol HIGH, 2026-07-26) | LIVE | — | — |
| DL-126 | 3312 | First-wave documentation candidate completes the quiet gate (orch, 2026-07-26) | LIVE | — | — |
| DL-127 | 3338 | First bounded wave is pushed and exact-SHA CI green (orch, 2026-07-26) | LIVE | — | — |
| DL-128 | 3354 | Codex orchestration uses explicit Sol/Opus role separation (dev, 2026-07-27) | LIVE | — | — |
| DL-129 | 3372 | Bare orchestration root owns stable researcher MCP authority (dev + orch, 2026-07-27) | LIVE | — | — |
| DL-130 | 3396 | Complete agent-call audit and distinct orchestrator MCP authority (dev + orch, 2026-07-27) | LIVE | — | — |
| DL-131 | 3500 | E4C-1B0 resolves CLI vector width before schema bootstrap (dev + orch, 2026-07-27) | LIVE | — | — |
| DL-132 | 3561 | E4C-1B0 is published and exact-SHA CI-green (orch, 2026-07-27) | LIVE | — | — |
| DL-133 | 3587 | Opus is the only Claude dispatch tier (dev, 2026-07-29) | SUPERSEDED | DL-140 | tier split (:3803); had been amended by DL-138 first |
| DL-134 | 3601 | Agent tool-call audit was silently dead; delivery is now sweep-first (orch, 2026-07-29) | LIVE | — | — |
| DL-135 | 3627 | ICKPT retro-registered; only ICKPT-CHK is reviewed (orch, 2026-07-29) | LIVE | — | — |
| DL-136 | 3657 | AGENTS.md prohibitions are Codex-runtime-scoped only (dev, 2026-07-29) | LIVE | — | — |
| DL-137 | 3678 | Lagom review: DL-136 corrections + confirmed lagom defects (orch, 2026-07-29) | LIVE | — | — |
| DL-138 | 3748 | Fable owns planning and plan-proof QA; Opus executes (dev, 2026-07-29) | SUPERSEDED | DL-140 | tier split (:3803); fable retired outright by DL-148 |
| DL-139 | 3775 | Refuter verdicts must be severity-gated, not pre-committed (orch, 2026-07-29) | LIVE | — | — |
| DL-140 | 3801 | Model policy: Fable AND Sol plan, Sol falsifies, Opus does the rest (dev, 2026-08-04) | AMENDED | DL-148 | fable retired, thinking-level over family (:3947) |
| DL-141 | 3826 | Governance consolidated into HYLLA.md; AGENTS.md deleted (dev, 2026-08-04) | LIVE | — | — |
| DL-142 | 3841 | Cascade methodology reinstated for Hylla DEVELOPMENT only (dev, 2026-08-04) | LIVE | — | — |
| DL-143 | 3859 | QA density = hybrid by risk tier (dev, 2026-08-04) | AMENDED | DL-152(d) + DL-213 | LOC band re-cut by DL-152(d) (:4118); QA-TIERING half superseded by DL-213 (:7274); citation form fixed by DL-215 |
| DL-144 | 3875 | cas_* agents ship as agent files; --bare bundles are a named unit (dev, 2026-08-04) | LIVE | — | — |
| DL-145 | 3890 | Cascade tree state = Tasks live + markdown durable record (dev, 2026-08-04) | SUPERSEDED | DL-210 | cascade-artifact shape: node RECORDS, one file per node (:7164) |
| DL-146 | 3901 | Cascade node vocabulary: structural_type + kind + lens + multiplicity (dev, 2026-08-04) | LIVE | — | — |
| DL-147 | 3928 | Divergent (not "entropic") agents are a RESEARCH track, gated on a control (dev, 2026-08-04) | LIVE | — | — |
| DL-148 | 3945 | Model policy: fable retired, thinking-level over model-family, sonnet for true 1-2-block droplets (dev, 2026-08-05) | AMENDED | DL-152 | sonnet builder carve-out removed (:4090,:4102) |
| DL-149 | 3983 | R1 ruled: communities are computed IMPORTS-WEIGHTED (dev, 2026-08-05) | LIVE | — | — |
| DL-150 | 4009 | Self-loop edges rejected by family, with an exact `calls` carve-out (dev, 2026-08-05) | LIVE | — | — |
| DL-151 | 4064 | G12b = confluence; profile drift check starts WARNING, MVP ships HARD (dev, 2026-08-07) | LIVE | — | — |
| DL-152 | 4088 | Builders move to opus-low; builders stop self-measuring (dev, 2026-08-07) | LIVE | — | — |
| DL-153 | 4134 | `link_corpus` pre-filters self-loops with a reported count (dev, 2026-08-07) | LIVE | — | — |
| DL-154 | 4150 | Crash-recovery reopen paths must validate the rows they reopen (dev, 2026-08-07) | LIVE | — | — |
| DL-155 | 4170 | OAuth is the default, Hylla never dictates auth; harness-surface facts recorded (dev, 2026-08-07) | LIVE | — | — |
| DL-156 | 4269 | Agent-authority floor: allowlist for Hylla-LAUNCHED agents (dev, 2026-08-07) | SUPERSEDED | DL-157/DL-158 | self-annotated in-place at :4271 |
| DL-157 | 4346 | Hylla hardcodes NOTHING — enforcement engine, not opinion provider (dev, 2026-08-07) | LIVE | — | — |
| DL-158 | 4441 | Harness invocation, DB reset, FE scope, commit authority (dev, 2026-08-07) | LIVE | — | — |
| DL-159 | 4480 | MVP e2e demos, pipeline model policy, no budget (dev, 2026-08-07) | LIVE | — | — |
| DL-160 | 4527 | The four D2 rulings, settled on evidence (dev + orch, 2026-08-08) | LIVE | — | — |
| DL-191 | 4709 | ALL THREE EMB2 sub-plans REFUTED by both lenses; the shared defect was ONE missing abstraction (QA, 2026-08-09) | LIVE | — | — |
| DL-198 | 4793 | DELETION DETECTION IS BROKEN: a vanished file stays OPEN at HEAD forever, silently (probe, 2026-08-09) | AMENDED | DL-201 | scoped-vector-COUNT half REFUTED (:6739 title, :6780) |
| DL-197 | 4892 | DENYLISTS ARE WANTED AND CORRECT; HYLLA.md §1's "never a denylist" is WRONG (dev-ruled, 2026-08-09) | LIVE | — | — |
| DL-196 | 4928 | Sol REFUTED the CONSTITUTION: the shipped isolation default is a DENYLIST, and §10 contradicts §1 (Sol, 2026-08-09) | LIVE | — | — |
| DL-195 | 5001 | THE PROMPT AXIS IS MIS-SHAPED: bage emits RAW grammar kinds, the registry expects semantic ones — 3 of 92 match, and by accident (probe, 2026-08-09) | LIVE | — | — |
| DL-194 | 5086 | EMBEDDINGS ARE WRITE-ONLY: `vector_search` has ZERO production callers (QA, 2026-08-09) | LIVE | — | — |
| DL-193 | 5133 | ALL summary + concept GENERATION routes through the HARNESS (OAuth), never `ChatModel` (dev-ruled, 2026-08-09) | LIVE | — | — |
| DL-192 | 5236 | The `count(node_id)` oracle is FINE; `top_k` already solves it, and the misplan is ANALYZE-SENSITIVE (probe, 2026-08-09) | LIVE | — | — |
| DL-190 | 5301 | The embeddings test substrate has ONE owner: `hylla-test-support` (dev-ruled, 2026-08-09; SUPERSEDES this entry's own first ruling) | AMENDED | DL-190 | supersedes its OWN first ruling, in-place (:5301) |
| DL-189 | 5359 | The desktop startup PANIC is a BLOCKING defect, not an accepted cost (dev-ruled, 2026-08-09) | LIVE | — | — |
| DL-188 | 5387 | `AgentRoute` binds from a PERSISTED route declaration in `settings.db` (dev-ruled, 2026-08-09) | LIVE | — | — |
| DL-187 | 5422 | S5a's read surface = a NARROW TYPED LOOKUP in `hylla-audit` (dev-ruled, 2026-08-09) | LIVE | — | — |
| DL-186 | 5448 | Admission is T1-STRICT; `SPEC.md:3043-3048` is SUPERSEDED (dev-ruled, 2026-08-09) | LIVE | — | — |
| DL-185 | 5487 | Sol REFUTED the corrected handoff; THREE D2.5 rulings are OPEN (Sol, 2026-08-09) | LIVE | — | — |
| DL-184 | 5548 | Doc-QA REFUTED the orchestrator's FE root cause BY EXPERIMENT (QA, 2026-08-09) | LIVE | — | — |
| DL-183 | 5604 | DL-175 SUPERSEDED: the conversion lives ABOVE, in `hylla-runtime::routes` (dev-ruled, 2026-08-09) | LIVE | — | — |
| DL-182 | 5656 | v11 landed; a schema bump has NO COMPILE SIGNAL, and D2β-1's overage is ACCEPTED (orch, 2026-08-09) | LIVE | — | — |
| DL-181 | 5693 | Sol REFUTED the Opus audit's F5; the pinned oracle already existed (Sol, 2026-08-09) | LIVE | — | — |
| DL-180 | 5730 | The rename had a FIFTH wire site, and it was an ALLOW-LIST (Sol, 2026-08-09) | LIVE | — | — |
| DL-179 | 5776 | D2β-P1 REFUTED replay safety: the v10 guard shape loses data at v11 (probe, 2026-08-09) | LIVE | — | — |
| DL-178 | 5815 | D2-β FORK-2: a divergent `headless_cmd` FAILS THE MIGRATION LOUDLY (orch, 2026-08-09) | LIVE | — | — |
| DL-177 | 5837 | Orchestrator calls made alongside DL-173..176 (orch, 2026-08-09) | LIVE | — | — |
| DL-176 | 5880 | `pin_tools` is built IN-PROCESS in `hylla-runtime`, WF5C supersedes later (dev-ruled, 2026-08-09) | LIVE **as of this slice only** — SOURCING clause superseded by DL-286 (2026-09-02), which is outside the DL-1..DL-238 scope stated at the head of this file | — | — |
| DL-175 | 5897 | D2-β canonical profile = a NEW LEAF CRATE; supersedes the `hylla-settings` placement (dev-ruled, 2026-08-09) | SUPERSEDED | DL-183 | leaf-crate placement replaced by hylla-runtime::routes (:5606) |
| DL-174 | 5932 | Demo A: RUNTIME confirmation happens OUTSIDE Hylla (dev-ruled, 2026-08-09) | LIVE | — | — |
| DL-173 | 5970 | `ConceptGroup` RATIFIED; R2 Infomap, R3 not load-bearing, R4 declared (dev-ruled, 2026-08-09) | LIVE | — | — |
| DL-172 | 6004 | The three `AgentRoute` rulings D2.5-P1 surfaced (dev-ruled, 2026-08-08) | LIVE | — | — |
| DL-171 | 6035 | D2.5 admission is FAIL-CLOSED now, ledger later; the engine already composes (dev-ruled, 2026-08-08) | LIVE | — | — |
| DL-170 | 6105 | Both lenses FAILED D2-α; DL-169 was recreated 19 lines below its own fix (orch, 2026-08-08) | LIVE | — | — |
| DL-169 | 6165 | A deserializer is an exfiltration path; C2 squash set narrowed (orch, 2026-08-08) | LIVE | — | — |
| DL-168 | 6210 | WORKSPACE GREEN IS NOT REPO GREEN; FORK-C ruled C2 (orch, 2026-08-08) | AMENDED | DL-169 | C2 squash set narrowed (:6200) |
| DL-167 | 6268 | The HK8 workaround ate 91 GB; `GATE_TARGET` is now ONE stable reused dir (dev-approved, 2026-08-08) | LIVE | — | — |
| DL-166 | 6316 | A gate that goes red on a healthy tree is as corrosive as one that goes green on a sick one (orch, 2026-08-08) | LIVE | — | — |
| DL-165 | 6357 | D2-α: `prefix→name` DROPPED; drop-column probed, not argued (orch, 2026-08-08) | LIVE | — | — |
| DL-164 | 6395 | D2-α forks ruled; the leak has TWO write paths (orch, 2026-08-08) | LIVE | — | — |
| DL-163 | 6437 | EMB2 plan-QA corrections (orch, 2026-08-08) | LIVE | — | — |
| DL-162 | 6490 | EMB2 design forks ruled (orch, 2026-08-08) | LIVE | — | — |
| DL-161 | 6524 | EMBEDDINGS REQUIRED is a product/graph-validity invariant (dev, 2026-08-08) | LIVE | — | — |
| DL-199 | 6653 | doc-node eviction is a TOTAL no-op; every PDF edit strands the graph (probe, 2026-08-09) | AMENDED | DL-208 | the SCOPE CORRECTION paragraph only (:6681,:7039) |
| DL-200 | 6703 | the correction pass introduced a defect class of its own (orch, 2026-08-09) | LIVE | — | — |
| DL-201 | 6739 | scoping the vector COUNT causes SILENT UNDERCOUNT — DL-198 refuted (probe, 2026-08-09) | LIVE | — | — |
| DL-202 | 6788 | ebooks are routed but have no loader (probe, 2026-08-09) | LIVE | — | — |
| DL-203 | 6807 | doc architecture: four authorities, one fact one home (dev-ruled, 2026-08-09) | LIVE | — | — |
| DL-204 | 6855 | D2.5 is mis-scoped: four crates are linked into no binary (2026-08-09) | LIVE | — | — |
| DL-205 | 6885 | The DL-203 restructure, as executed, and what both lenses caught (2026-08-09) | LIVE | — | — |
| DL-206 | 6959 | FORK-3 RESOLVED — spawn credentials resolve from the live environment; `key_command` DEFERRED (dev-ruled 2026-08-09) | AMENDED | DL-229 | part 1 re-homed by moving the VALUE not the READER (:7844) |
| DL-207 | 7017 | Tier-0 code precedes the plan re-cuts; they run in PARALLEL (dev-ruled 2026-08-09) | LIVE | — | — |
| DL-208 | 7037 | SUPERSEDES DL-199's scope correction — eviction is broken for EVERY locator-less kind, in BOTH pipelines (2026-08-09) | AMENDED | DL-214 | locator-less set is EIGHT kinds, not seven (:7298) |
| DL-209 | 7088 | Harness sandbox facts re-derived at current versions; `ta` is INSPIRATION ONLY (2026-08-09) | LIVE | — | — |
| DL-210 | 7162 | SUPERSEDES DL-145's cascade-artifact shape: node RECORDS, one file per node (2026-08-09) | LIVE | — | — |
| DL-211 | 7206 | The absent `Write` tool is NOT a write boundary — planners and QA hold `Bash` (2026-08-09) | LIVE | — | — |
| DL-212 | 7230 | FORK A RESOLVED — planning SEALS the whole tree before ANY builder dispatches (dev-ruled 2026-08-09) | AMENDED | DL-237 | whole-tree seal becomes severity-gated/round-capped (:8242) |
| DL-213 | 7266 | FORK B RESOLVED — SUPERSEDES DL-143's QA tiering; EVERY dispatch gets proof ∥ falsification (dev-ruled 2026-08-09) | AMENDED | DL-215 + DL-237 | DL-215 CORRECTS its DL-143 attribution (:7344); DL-237 amends QA-on-every-droplet (:8242) |
| DL-214 | 7298 | AMENDS DL-208 — the locator-less set is EIGHT kinds, not seven: `deps.Package.<ecosystem>` was omitted (2026-08-09) | LIVE | — | — |
| DL-215 | 7344 | CORRECTS DL-213 — DL-143 carried THREE clauses, and DL-213 misattributed the sizing band (2026-08-09) | LIVE | — | — |
| DL-216 | 7382 | The write gate's ONE interpreter exemption, and the two bypasses that preceded it (2026-08-09) | DISPUTED | DL-238? | DL-238 reverses the interpreter refusal WITHOUT naming DL-216 — see CONTRADICTIONS |
| DL-217 | 7420 | TWO IDs on every node AND every edge — deterministic path id + per-version UUID (dev-ruled 2026-08-10) | LIVE | — | — |
| DL-218 | 7467 | Configurable token limit + deterministic node chunking, FE-reachable (dev-ruled 2026-08-10) | LIVE | — | — |
| DL-219 | 7506 | `version_start`/`version_end` hold SNAPSHOT values and are renamed `snapshot_*` (dev-ruled 2026-08-10) | LIVE | — | — |
| DL-220 | 7532 | SPEC.md is REBUILT, not repaired, and is SELF-LIQUIDATING (dev-ruled 2026-08-10) | AMENDED | DL-226 | an UNBUILT gate is a NAME + PROPERTY, never a designed assertion (:7692) |
| DL-221 | 7568 | MVP GDD is GIT-TRACKED ONLY; the non-git snapshot boundary is an open community question (dev-ruled 2026-08-10) | LIVE | — | — |
| DL-222 | 7587 | Enrichment metadata is FLAT INDEXED COLUMNS; the JSON blob is the defect (dev-ruled 2026-08-10) | AMENDED | DL-224 | the ONLY clause replaced; core holding stands (:7645) |
| DL-223 | 7611 | Over-cap CODE content SPLITS; permanent vector-invisibility by specification is repealed (dev-ruled 2026-08-10) | LIVE | — | — |
| DL-224 | 7637 | AMENDS DL-222 — the blob test is WHETHER HYLLA QUERIES IT, not who owns it (dev-ruled 2026-08-10) | LIVE | — | — |
| DL-225 | 7663 | A design block carries exactly ONE delimited status line (dev-ruled 2026-08-10) | LIVE | — | — |
| DL-226 | 7692 | AMENDS DL-220 — an UNBUILT gate is a NAME plus the PROPERTY it must catch, never a designed assertion (dev-ruled 2026-08-11) | LIVE | — | — |
| DL-227 | 7723 | The aggregate embedding batch budget is a DECLARED value with a SHIPPED DEFAULT DEFINITION, never a required key and never a compiled constant (orch-ruled 2026-08-12) | AMENDED | DL-231 | shipped default moves to an algo-INDEPENDENT keypath (:7908) |
| DL-228 | 7776 | T0 eviction — FK-1 is arm (c), FK-2 is arm (i) in DECLARATION-DRIVEN form (orch-ruled 2026-08-12) | LIVE | — | — |
| DL-229 | 7844 | DL-206 part 1 is re-homed by moving the VALUE, not the READER (orch-ruled 2026-08-12) | LIVE | — | — |
| DL-230 | 7879 | The 19 open units are re-derived AT PLAN TIME, never in a sweep (orch-ruled 2026-08-12) | LIVE | — | — |
| DL-231 | 7908 | AMENDS DL-227 — the SHIPPED DEFAULT lives at an algo-INDEPENDENT keypath; only the OVERRIDE is a `models.<algo_id>` leaf (orch-ruled 2026-08-12) | LIVE | — | — |
| DL-232 | 7958 | T0 working-row delta — ACCEPT THE TRIP; eviction over a live GDD session fails loud (orch-ruled 2026-08-12) | SUPERSEDED | DL-234 | in full; auto-clean REPEALED (:8042) |
| DL-233 | 7996 | The `file_root_kinds` declaration is a REQUIRED constructor parameter on the AUTHORITATIVE-WALK path (orch-ruled 2026-08-12) | LIVE | — | — |
| DL-234 | 8040 | SUPERSEDES DL-232 — ingest REFUSES on GDD working rows; auto-clean repealed; override cleans inside the candidate-apply txn; band-mutation authority is a NAMED GATE (dev-ruled 2026-08-23) | LIVE | — | — |
| DL-235 | 8165 | A QA twin is a SIBLING of its target, never its child — three relations kept separate (dev-ruled 2026-08-23) | AMENDED | DL-236 | plan-QA twins carry NO blocker; PARENT half stands (:8205) |
| DL-236 | 8203 | AMENDS DL-235 — plan-QA twins carry NO blocker; the DL-212 seal becomes a NODE (dev-ruled 2026-08-23) | LIVE | — | — |
| DL-237 | 8240 | AMENDS DL-212/DL-213 — plan-QA is severity-gated and round-capped (dev-ruled 2026-08-25) | LIVE | — | — |
| DL-238 | 8277 | QA lenses get an OS boundary instead of an interpreter ban; sandbox is SESSION-wide, never per-agent (dev-ruled 2026-08-26) | LIVE | — | — |

### 1a. Supersession claims that do NOT target another DL

Recorded so a reader does not mistake them for DL-to-DL links:

| DL:line | supersedes | note |
|---|---|---|
| DL-40:753 | `SPEC.md` §1.1.12 Go-era binary list | keep |
| DL-160:4592 | `SPEC.md` §1.1.29 universal spawned-agent wording | keep |
| DL-160:4646 | `migrate.rs:17-18` "every DDL_V* is FROZEN" | keep |
| DL-161:6641 | `docs/HANDOFF.md:123-129`, **for R4 + workflow-trigger-surface status ONLY** | scoped |
| DL-175:5899 | `docs/HANDOFF.md:103` canonical-type placement | itself later superseded by DL-183 |
| DL-186:5448 | `SPEC.md:3043-3048` two-branch admission | resolves the DL-185(a) fork |
| DL-205:6915 | `SPEC.md` "OPTIONAL FAST PATH" for MCP sampling | keep |

### 1b. Explicit NON-supersessions (stated so nobody infers one)

- `DL-217:7461` — *"DL-116 DOES NOT FORECLOSE THIS… this ruling supersedes nothing."*
- `DL-227:7758` and `DL-228:7815` — *"DL-196/DL-197 are NOT superseded and no supersession is claimed."*
- `DL-188:5407` — *"PRIOR PARTIAL RULINGS STAND, not superseded: DL-172 … DL-176."*
  **This sentence's re-affirmation of DL-176's in-process SOURCING clause is itself superseded by
  DL-286 (2026-09-02), outside this slice's scope. It was the SECOND site carrying that clause, and
  a reader resolving `pin_tools` by DL number lands here — which is why DL-286 names it explicitly.
  DL-188's `agent_routes` ruling STANDS and is what the replacement resolves onto.**
- `DL-236:8205` — *"AMENDS `DL-235`. Its PARENT half stands unchanged."*
- `DL-224:7645` — supersedes DL-222's `ONLY` clause *"and nothing else in DL-222."*

## 2. Ratified rulings that nothing implements

Row format per `docs/consolidation/README.md`. `PLANNED` is not a defect on its own — the value is
in the DATE. A ruling from 2026-08-10 with zero code is a two-week-old gap; one from 2026-08-26 is
yesterday's.

**Count: 12 rulings verified ratified-but-unimplemented or orphaned.**

| doc:line | claim (one line) | verdict | disposition | note |
|---|---|---|---|---|
| MVP_DECISIONS_LOG.md:7420 | DL-217: every node AND every edge carries a path id + a per-version UUID | PLANNED | KEEP | `rg -n 'uuid' crates/hylla-model/src/node.rs crates/hylla-model/src/edge.rs` = **0 hits**. Graphify BFS over `Edge` lists its fields as EdgeFamily/Option/ConfidenceTier/NodeId/Scope/SnapshotWindow/SmolStr — no id field. Ruled 2026-08-10, 16 days, nothing built. DL-223 already declares a BINDING DEPENDENCY on it. |
| MVP_DECISIONS_LOG.md:7506 | DL-219: `version_start`/`version_end` are renamed `snapshot_start`/`snapshot_end` | PLANNED | KEEP | `rg 'version_start\|version_end' crates/ app/src-tauri/src` = **1742 hits**; `rg 'snapshot_start\|snapshot_end' crates/` = **0**. Ruled 2026-08-10. The TYPE half (`VersionWindow`→`SnapshotWindow`) landed; the FIELD/COLUMN half did not. |
| MVP_DECISIONS_LOG.md:8040 | DL-234: reconcile REFUSES on GDD working rows; auto-clean REPEALED; cleanup moves inside the candidate-apply txn | PLANNED / CONTRADICTED | FIX | Code still auto-cleans: `crates/hylla-storage-libsql/src/reconcile.rs:369,382` `DELETE FROM nodes` / `DELETE FROM edges`; `crates/hylla-ingest/src/pipeline.rs:835-854` calls the sweep and logs `working_rows_removed`; the repo TESTS the repealed behaviour (`pipeline.rs:2312 reingest_reconciles_stranded_working_band_rows`). `Storage::apply_ingest_candidate` exists (`traits.rs:1462`) with no cleanup branch. **DL-234 itself names five docs that still mandate the repealed behaviour, incl. `HYLLA.md:134`.** |
| MVP_DECISIONS_LOG.md:7723 + :7908 | DL-227/DL-231: aggregate embedding batch budget = declared `models.<algo_id>.max_batch_tokens` + shipped default at an algo-independent keypath | PLANNED | KEEP | `rg 'max_batch_tokens' crates/ app/src` = **0**. `MODEL_ENTRY_LEAF_FIELDS` is still `[&str; 7]` (`crates/hylla-config/src/models.rs:607-615`) with no 8th leaf. DL-227's own measured evidence: **a user whose corpus exceeds the route's aggregate cap cannot ingest AT ALL today** (`guard.rs:203` kills the ingest; `is_length_error` returns false so `embed_bisect` never fires). |
| MVP_DECISIONS_LOG.md:7996 | DL-233: `file_root_kinds` is a REQUIRED constructor parameter on the authoritative-walk path | PLANNED | KEEP | `rg 'file_root_kinds' crates/` = **0 hits**. |
| MVP_DECISIONS_LOG.md:7611 | DL-223: over-cap CODE content SPLITS; permanent vector-invisibility by specification is repealed | PLANNED | KEEP | Blocked behind DL-217 (deterministic chunk ids) and DL-218 (token-based boundary), both also unbuilt. `rg -i 'node_split\|hylla_node_split' crates/ app/src` = **0** — no CLI, MCP or FE surface. |
| MVP_DECISIONS_LOG.md:7467 | DL-218: user-configurable token limit, deterministic chunking, FE-reachable | PLANNED / ORPHANED | KEEP | Re-verified 2026-08-26, all three of DL-218's measured claims still hold: `split_prose` (`crates/hylla-doc/src/split.rs:86`) has callers ONLY in its own `#[cfg(test)]` block plus the `lib.rs:22` re-export — **ORPHANED**; `AlgoModelSetting::to_layer_pairs` (`crates/hylla-config/src/models.rs:430`) is called only from tests at `:1124-1325` and docstrings — **ORPHANED**, so the shipped FE "Max input tokens" control still reaches nothing. |
| MVP_DECISIONS_LOG.md:7451 | DL-217's premise: `Enrichment.review_due` has ZERO production writers | ORPHANED | KEEP | Re-verified. `rg 'review_due' crates/` — every production site assigns `false` (`hylla-enrich/src/handlers/submit.rs:146`, `context.rs:557`, `ready.rs:370/474/641`); the only `review_due = true` is `crates/hylla-test-support/src/contract.rs:786`. **Nothing in Hylla ever marks a summary stale.** |
| MVP_DECISIONS_LOG.md:5448 | DL-186: admission is T1-STRICT | PLANNED | KEEP | `crates/hylla-runtime/src/lib.rs:30` is `pub mod admission {}` — empty braces. Ruled 2026-08-09. |
| MVP_DECISIONS_LOG.md:5604 | DL-183: the settings-row-to-profile conversion lives in `hylla-runtime::routes` | ORPHANED | KEEP | `to_harness_profile` exists (`crates/hylla-runtime/src/routes.rs:52`); `rg 'to_harness_profile' crates/ app/src-tauri/src` returns the definition plus **only** `routes.rs:142-256`, its own tests. Zero production callers. |
| MVP_DECISIONS_LOG.md:5387 | DL-188: `AgentRoute` binds from a PERSISTED route declaration in `settings.db` | PLANNED | KEEP | `AgentRoute` is a `hylla-harness` struct (`workflow.rs:88`); its only non-test consumers are inside `hylla-harness` itself. No `settings.db` route table — consistent with DL-185(c)'s measured `rg 'AgentRoute\|base_policy\|pin_tools\|bind_gdd_identity\|extra_seed_files' crates/hylla-settings/src` -> 0. |
| MVP_DECISIONS_LOG.md:5970 | DL-173 R2: Infomap community detection is the graphify-parity work | PLANNED | KEEP | `rg -i 'infomap\|louvain\|leiden\|modularity' crates/` returns exactly ONE hit, and it is a docstring saying the code does NOT exist: `crates/hylla-search/src/analytics/concept_group.rs:21-22` — *"which this workspace does not implement (no Louvain/Leiden/modularity/Infomap/SBM code exists)."* Also the standing ORPHAN behind DL-149. |
| MVP_DECISIONS_LOG.md:8277 | DL-238: session-wide OS sandbox replaces the interpreter ban; `allowUnsandboxedCommands: false` | PLANNED | KEEP | Ruled **yesterday** (2026-08-26) and probe-first BY DESIGN, so this is expected, not a gap. State: `rg 'sandbox\|allowUnsandboxedCommands\|allowWrite' .claude/settings.json ../.claude/settings.json` = **0**; `.claude/hooks/subagent_gate.py:117-118,:221-225` still refuses interpreters. Listed for completeness only. |

### 2a. Rulings verified WIRED (spot checks, so the list above is not read as "nothing is built")

| DL | verdict | production path |
|---|---|---|
| DL-40 (no GDD edit without the language's LSP) | WIRED | `crates/hylla-mcp/src/tools/gdd.rs:2247` and `:2388` call `self.lsp_gate(...)` on the edit and create/move-destination legs; the generated tool description at `:1674` states the refusal. |
| DL-150 (self-loops rejected by family, `calls` carve-out) | WIRED | `crates/hylla-model/src/edge.rs:176-180` in `Edge::validate` — the ChangeSet validate-all path, not a test. |
| DL-154 (crash-recovery reopen paths validate the rows they reopen) | WIRED | `crates/hylla-storage-libsql/src/reconcile.rs` — `REOPEN_ANOMALY_SQL` + guarded reopen UPDATE, anomalies surfaced in `ReconcileReport::reopen_anomalies`. |
| DL-222/DL-224 (queried enrichment fields become indexed columns) | PARTIAL | `crates/hylla-storage-libsql/src/schema.rs:299-301` promotes `enrichment_status`/`review_due`/`review_pass` to real columns with an index. **`enrichment_json` still exists (`schema.rs:81`)**, and DL-222's named trio (`algo_provenance`, `algo_version`, `last_reviewed_at`) is NOT yet promoted. Ruling half-delivered. |

## 3. Live contradictions

### C-1 · DL-238 reverses DL-216 without naming it — `ASK`

- `DL-216:7387` (2026-08-09): *"`.claude/hooks/subagent_gate.py` refuses interpreters to the six
  planner/QA `agent_type`s, with exactly ONE exemption."* Recorded, in its own first line, as
  *"A security-boundary change, recorded as a dated ruling because DL-211's boundary is
  load-bearing and was silently weakened without one."*
- `DL-238:8289` (2026-08-26): *"**RULING: invert the design.** Let QA personas run interpreters, and
  enforce write confinement at the OS level."*

DL-238 names no DL as superseded anywhere in its 64 lines. The `HYLLA.md` precedence header requires
*"a new dated ruling naming what it supersedes"* — and DL-215:7378 exists precisely because a ruling
that *"silently repeals live rules"* is the failure this project already had once. **Both entries are
formally LIVE and cannot both be followed.** DL-216 also carries a hardening half (realpath equality,
no-space redirect normalisation, fail-closed dangling redirect) which DL-238 does not touch and which
must survive whatever resolves this. Needs a dated ruling naming DL-216 explicitly.

### C-2 · DL-211's OWED fix vs DL-238's mechanism — `ASK` (softer)

`DL-211:7222`: *"**OWED, and it is the real fix:** extend `subagent_gate.py` to deny shell writes
outside `docs/cascades/` for planner and QA personas — tool-layer enforcement to replace a
prompt-layer claim."* `DL-238:8333` instead moves confinement to the OS sandbox and keeps the hook
alive only for the two surfaces the sandbox does not cover. Not a flat contradiction — DL-238's
sandbox is a strictly stronger boundary — but DL-211's owed work is now either
satisfied-by-substitution or still owed, and the log does not say which. One sentence in a future
ruling closes it.

### C-3 · DL-234 vs five still-active documents — `FIX`, not `ASK`

DL-234 already names the conflict and the resolution direction, so no developer ruling is needed —
only the doc edits. Named at `:8043-8046`: `SPEC.md:211-212` (INV-077), **`HYLLA.md:134`**,
`docs/PLATFORM_VISION.md:233`, `docs/MVP_EXECUTION_PLAN.md:253`, `docs/DEFERRED.md:26`; plus
`docs/HANDOFF.md:67-96` still presenting it as an unresolved fork. `HYLLA.md:134` verbatim today:
`auto-clean).` — the tail of *"Ingest = reconcile path (stranded working rows -> fail-loud report +
auto-clean)"*. **Owner: the HYLLA.md researcher, not R7.**

### Checked and found NOT contradictory

- DL-227/DL-231 vs DL-196/DL-197 (hardcodes-nothing) — both later entries disclaim supersession
  explicitly and route the default through the config cascade, so §1 holds.
- DL-213 vs `HYLLA.md` §5 — DL-213:7288 states `HYLLA.md` §5's *"parallel pair … after EVERY
  dispatch"* is **CORRECT AS WRITTEN and must not be narrowed**. No defect.
- DL-185(a)'s named T1-strict-vs-`SPEC.md:3043` contradiction — RESOLVED by DL-186:5448-5451, which
  names the SPEC clause it supersedes.

## 4. Where `HYLLA.md` is narrower than the record

**The structural finding, which subsumes the individual rows: `HYLLA.md` cites NO ruling later than
DL-208.** Measured `grep -o 'DL-[0-9]*' HYLLA.md | sort -u -V`: the cited set ends
`… DL-198 DL-199 DL-203 DL-208`. **DL-209 through DL-238 — thirty consecutive ratified rulings,
2026-08-09 to 2026-08-26 — appear nowhere in the constitution.** Under the header's own rule
(*"A clause present in a record and absent here is a DEFECT HERE, never a repeal"*) that is thirty
defects, not thirty repeals. Individually load-bearing ones:

| DL clause | HYLLA.md line that lost it | disposition |
|---|---|---|
| DL-234: reconcile REFUSES; auto-clean REPEALED | `HYLLA.md:134` still reads `auto-clean).` | FIX |
| DL-217: two IDs on every node AND edge (path id + per-version UUID); an edge must CLOSE when either endpoint changes version | §1 versioning bullet says only *"identity-triple upserts"*; no id model at all | FIX |
| DL-219: fields/columns become `snapshot_start`/`snapshot_end` | §10 `hylla-model` cell says *"VersionWindow->SnapshotWindow rename LANDED"* — true of the TYPE, and it reads as the whole rename being done | FIX |
| DL-223: over-cap CODE content SPLITS; vector-invisibility-by-spec repealed | §1 DL-41 bullet still frames fallback as *"resummarize\|split\|reject … (SPEC §6.3.2)"* with the SPEC §6.10 code-rejects rule intact | FIX |
| DL-218: token limit is user-declared, FE-reachable, chunk ids deterministic; doc chunking must not be a hardcoded char count | §1 DL-41 bullet covers the per-model `max_input_tokens` guard only | FIX |
| DL-227/DL-231: aggregate `max_batch_tokens` with a shipped default at an algo-INDEPENDENT keypath, and the generalized "never seed a probed namespace" rule | absent | FIX |
| DL-221: MVP GDD is GIT-TRACKED ONLY | §1 GDD bullet does not state the boundary | FIX |
| DL-238: session-wide OS sandbox, `allowUnsandboxedCommands: false`, sandbox CANNOT be per-subagent | §1/§12 still describe `denyRead`/`denyWrite` generically | FIX (after DL-238's probe passes) |

`HYLLA.md` §1 declares *"This section STOPS SUMMARIZING RULINGS: it states the invariant and cites
the DL."* The DL-209..238 gap means that promise is unkept for the most recent third of the record.

## 5. The index question — VERDICT: BUILD IT

**Mechanically derivable: YES, fully, from the `## DL-N ·` headings.** All 241 headings match
`^## (DL-[0-9]+[a-z]?) · (.*)$` with zero misses (verified by script — 241 parsed of 241 grepped).

**It is worth building because the file is NOT in DL order.** Measured: the heading sequence is NOT
monotonic. Two discontinuities:
1. `DL-59 -> DL-44` (line 1052 -> 1063) — DL-44..DL-52 sit AFTER DL-53..DL-59.
2. A 37-step **descending** run: `DL-198 -> DL-197 -> … -> DL-161` (lines 4793 -> 6524), with DL-191
   at 4709 landing before DL-198, and DL-199 resuming ascending order at 6653.

A reader resolving "what does DL-170 say?" therefore cannot binary-search or scroll-estimate; they
must grep. With 8340 lines and no TOC that is the difference between one lookup and a scan.

**Fields it should carry** (all extractable except the last, which this file supplies):
- `DL number` — sort key, and the resolution key `HYLLA.md` §1 mandates (*"resolve by DL NUMBER"*).
- `line` — direct jump; the file is unordered so this is the only reliable address.
- `title` — the heading text after the middot, already written as a one-line holding.
- `date` — parseable from the heading for **198 of 241**. The other **43 are DL-1..DL-43-era
  headings carrying no date** (e.g. `## DL-1 · Trust-boundary surface split codified (dev-ruled,
  orch-worded)`). Do NOT fabricate them; emit an em-dash and recover them from repository history in
  a separate pass if wanted.
- `authority` — also in the heading parens: `dev-ruled` / `orch-ruled` / `probe` / `QA` / `Sol`.
  Load-bearing, because `HYLLA.md` §3 says only a **developer** ruling can make a numeric threshold
  an immutable blocker.
- `status` + `changed-by` — **NOT derivable from headings alone.** Only 14 of the 32 relations are
  announced in a heading (DL-183, DL-186, DL-190, DL-208, DL-210, DL-213, DL-214, DL-215, DL-224,
  DL-226, DL-231, DL-234, DL-236, DL-237); the other 18 are stated in body prose (DL-28's
  supersession is at DL-31:527; DL-156's is at its own :4271). **Seed the index from §1 of this file.**

**Build rule:** generate it, do not hand-maintain it. A hand-kept index of an append-only file drifts
by exactly one row per ruling. A ~30-line script over the headings plus a checked-in relation map is
the maintainable shape. Placement: `docs/MVP_DECISIONS_LOG.md` itself, immediately after the file
header — a separate index file would violate DL-203's one-fact-one-home rule for its own contents.

## SEARCHES I RAN

Graphify (mandatory first stop; graph read at 16802 nodes / 43946 edges):
- `graph_stats` — confirmed the graph is current.
- `query_graph "node path id and per-version uuid on node and edge"` depth=2 — returned `Edge`
  (`crates/hylla-model/src/edge.rs:203`) with field edges to EdgeFamily / Option / ConfidenceTier /
  NodeId / Scope / SnapshotWindow / SmolStr and **no id-bearing field**, which is what sent me to the
  bytes for DL-217.

Structure of the log:
- `wc -l docs/MVP_DECISIONS_LOG.md` -> 8340
- `grep -c '^## DL-'` -> 241 · `grep -o '^## DL-[0-9a-z]*' | sort -n | uniq -d` -> empty (no dups)
- `grep -c '^## DL-.*20[0-9][0-9]-[0-9][0-9]-[0-9][0-9]'` -> 198 dated headings
- python over the extracted numbers -> NOT monotonic; out-of-order adjacent pairs listed in §5
- python regex `^## (DL-[0-9]+[a-z]?) · (.*)$` over all 8340 lines -> 241/241 parsed
- python keyword scan `SUPERSEDES|SUPERSEDED|AMENDS|AMENDED|CORRECTS|REPEALS|REPLACES` (both cases)
  with each hit attributed to its owning `## DL-` heading -> 86 hits, hand-triaged into §1/§1a/§1b

Implementation checks (all `rg`, from the worktree root):
- `rg -n 'uuid' crates/hylla-model/src/node.rs crates/hylla-model/src/edge.rs` -> 0
- `rg 'version_start|version_end' crates/ app/src-tauri/src | wc -l` -> 1742 ·
  `rg 'snapshot_start|snapshot_end' crates/ | wc -l` -> 0
- `rg -n 'split_prose' crates/ app/src-tauri/src` -> definition + `lib.rs:22` re-export + 11 sites
  inside `split.rs`'s own `#[cfg(test)]` -> ORPHANED
- `rg -n 'to_layer_pairs' crates/ app/src-tauri/src` -> definition `models.rs:430`, 4 docstrings,
  all remaining sites `models.rs:1124-1325` (tests) -> ORPHANED
- `rg -n -i 'node_split|hylla_node_split' crates/ app/src --glob '!*test*'` -> 0
- `rg -n 'review_due' crates/` -> production writes are all `= false`; the only `= true` is
  `hylla-test-support/src/contract.rs:786`
- `rg -n 'file_root_kinds' crates/` -> 0
- `rg -n 'max_batch_tokens' crates/ app/src` -> 0; `rg -n -A12 'MODEL_ENTRY_LEAF_FIELDS: '
  crates/hylla-config/src/models.rs` -> `[&str; 7]`, leaves at `:608-614`
- `rg -n 'DELETE FROM' crates/hylla-storage-libsql/src/reconcile.rs` -> `:369`, `:382`, `:508`, `:517`
- `rg -n -i 'working_row|stranded|auto_clean' crates/hylla-ingest/src` -> `pipeline.rs:835-854`,
  test `:2312`
- `rg -n 'apply_ingest_candidate' crates/hylla-storage/src/traits.rs crates/hylla-storage-libsql/src/lib.rs`
- `rg -n -i 'infomap|louvain|leiden|modularity' crates/` -> 1 hit, a docstring stating absence
- `rg -n 'vector_search' crates/ app/src-tauri/src` -> definition `hylla-search/src/vector.rs:27` +
  `lib.rs:43` re-export; every call site is inside `vector.rs`'s own test module -> still ORPHANED,
  DL-194 holds
- `rg -n 'to_harness_profile' crates/ app/src-tauri/src` -> definition `routes.rs:52`; all callers
  `routes.rs:142-256` (tests)
- `rg -n 'AgentRoute' crates/` · `rg -n 'pin_tools' crates/` · `rg -n -i 'admission'
  crates/hylla-runtime/src/*.rs`
- `rg -n -i 'lsp' crates/hylla-gdd/src crates/hylla-mcp/src/tools/gdd.rs` -> `lsp_gate` at `:2247`,
  `:2388`, described `:1674`
- `rg -n -i 'self_loop|self-loop' crates/ --glob '!*test*'` -> `hylla-model/src/edge.rs:176-180`
- `rg -n 'enrichment' crates/hylla-storage-libsql/src/*.rs` -> `schema.rs:81-82`, `:289-301`
- `rg -n 'sandbox|allowUnsandboxedCommands|allowWrite' .claude/settings.json ../.claude/settings.json` -> 0
- `rg -n -i 'INTERPRET|python3|WRITE_CONFINED_AGENTS' .claude/hooks/subagent_gate.py`
- `grep -o 'DL-[0-9]*' HYLLA.md | sort -u -V` -> cited set ends at DL-208; a shell loop over
  DL-217..DL-238 confirmed each absent

Files READ in full or in the cited range: `docs/consolidation/README.md`; `HYLLA.md` (loaded as
project memory); `docs/MVP_DECISIONS_LOG.md` at 3801-3830, 3945-3984, 4088-4133, 5485-5548,
7206-7231, 7266-7300, 7382-7419, 7420-7540, 7611-7665, 7723-7782, 7908-7959, 8040-8099, 8277-8340.

## WHAT I COULD NOT SETTLE

- **DL-1..DL-43 heading dates.** 43 headings carry no date. I did not attempt repository-history
  recovery; the index should emit an em-dash rather than a guess.
- **Per-clause implementation status for the ~209 LIVE entries.** §2 is a targeted sweep of the
  code-mandating rulings from DL-149 onward plus the DL-183..DL-194 orphan cluster, not an
  exhaustive audit. **Absence of a DL from §2 is NOT evidence it is wired.**
- **Whether DL-234's five named doc conflicts have been reconciled since 2026-08-23.** I verified
  `HYLLA.md:134` only; the other four (`SPEC.md:211-212`, `PLATFORM_VISION.md:233`,
  `MVP_EXECUTION_PLAN.md:253`, `DEFERRED.md:26`) belong to other researchers' slices.
- **Whether the 22 body-prose supersession relations are exhaustive.** They were found by keyword
  scan; a ruling that reverses another WITHOUT any of those seven keywords would be invisible to it.
  C-1 (DL-238 vs DL-216) was found by reading, not by the scan, which is direct evidence the scan
  alone is insufficient.
