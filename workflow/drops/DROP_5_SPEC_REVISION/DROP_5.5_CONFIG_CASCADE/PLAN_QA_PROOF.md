# DROP_5.5 — Plan-QA Proof Review (Round 1)

**Verdict:** pass

**Scope:** Verify the DROP_5.5 PLAN.md droplet 5.5.1 + SKETCH.md R1 are well-formed, source-faithful to POLYGLOT_GDD_DESIGN_NOTES.md Part XIV, slot-vacancy-correct against current SPEC.md, boundary-respecting against 5.2/5.4/5.7 ownership, and resolve the §7.2/§7.4/§7.7 forward-pointer brackets per OWNERSHIP_CONTRACT row 77.

**Sources read:**
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/PLAN.md` (drop PLAN)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/SKETCH.md` R1
- `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` (container, §2 slot table)
- `POLYGLOT_GDD_DESIGN_NOTES.md` Part XIV lines 854-978
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` §1 rows 44/45/46/77 + §6 + §2 slot table
- `SPEC.md` line 30-65 (§1.1.13-§1.1.17), line 278-302 (§3.1.4-§3.2.7), line 700-722 (§5.9-§5.10 ending), line 1060-1255 (§6.9-§7.7)

---

## 1. Per-A-bullet acceptance-criteria coverage

| AC | Claim | Verdict | Evidence |
|---|---|---|---|
| AC1 | All §14.1-§14.39 sentinels pass | PASS | SKETCH §8 enumerates 39 sentinels; each is a deterministic grep over post-amended SPEC.md. Coverage matrix below confirms each AC2-AC6 sub-claim maps to ≥1 sentinel. |
| AC2 | §3.1.15 exists with 7 layers + precedence + `models.<algo_id>` + §1.1.17/§7 cross-ref | PASS | SKETCH §3.2 contains full §3.1.15 text with L0-L6 table, "L6 > L5 > L4 > L3 > L2 > L1 > L0" precedence, `models.<algo_id>` family sub-section, and four explicit "run per §1.1.17 and §7" anchors (cascade merge, L4 mirror reads/writes, per-tenant scope, DGraph mirror). Sentinels §14.1-§14.13 + §14.24. |
| AC3 | §1.1.15 bullet between §1.1.14 and §1.1.16, git-trackable + TOML-canonical + no-SQLite-for-config | PASS | SKETCH §5.2 contains §1.1.15 text. Reads SPEC.md line 39 (§1.1.14 "Hylla never runs tests") and line 40 (§1.1.16 "Search-result + graph-nav consumer-gate") — slot between is vacant. Bullet body asserts TOML-canonical, git-tracked L2 design, DGraph-mirror-read-only, "SQLite is explicitly NOT used for config storage at any cascade layer." Sentinels §14.14-§14.16, §14.33. |
| AC4 | §5.11 with show + reload + shadow.config.isolate, all dispatch cross-ref §1.1.17/§7, no `hylla.config.set` | PASS | SKETCH §6.2 contains §5.11 with all three tool bullets, each carrying explicit "Dispatch runs per §1.1.17 and §7" / "TOML reads and DGraph mirror writes run per §1.1.17 and §7" / "Shadow config reads and writes run per §1.1.17 and §7." Body asserts "NO `hylla.config.set` in MVP" + rationale. Sentinels §14.17-§14.22, §14.25-§14.27, §14.36. |
| AC5 | §3.1.6 bullet has L3 cascade home sentence appended | PASS | SKETCH §4.2 specifies APPEND ("APPENDS a second sentence … existing text MUST NOT be modified"). Sentinel §14.23 detects the L3-home phrase via 1-line lookahead from §3.1.6. SPEC.md line 282 confirms current §3.1.6 text matches the SKETCH's quoted anchor. |
| AC6 | No existing SPEC.md section renumbered or deleted | PASS | SKETCH §2.5 explicit "No renumbering" boundary invariant. Sentinels §14.28-§14.35 verify §3.1.16 / §5.12 absent, §1.1.14/15/16 + §5.10/11 + §3.1.14 all present post-edit. Builder action sequence §7 is insertion-only + append-only. |
| AC7 | `mage check` from `next/` exits 0 | PASS | SKETCH §2.1 + §14.39 — markdown-only edits to worktree-root SPEC.md don't enter `next/` Go compile path; trivially green. |

---

## 2. LOCK alignment — each §10.X LOCK maps to ≥1 detection sentinel

| LOCK | Decision | Detecting sentinel(s) |
|---|---|---|
| §14.1 | All §3.1.3 tuple sub-axes resolve through L0-L6 cascade; L6 wins | §14.1 (§3.1.15 header), §14.9 (precedence rule) |
| §14.2 | L0-L1 mandatorily TOML/compile-time | §14.2 (L0 named), §14.3 (L1 named) — partial; bootstrap-discipline prose in §3.2 body covers semantic but no dedicated sentinel asserts the "mandatorily file-based" phrase. Acceptable — sentinels detect presence of the layers, and the SKETCH-§3.2 body verbatim carries the rule. Advisory only. |
| §14.3 | `[graphs.<key>]` sections = L3 home | §14.23 (§3.1.6 amended), §14.5 (L3 named) |
| §14.4 | L4 DGraph mirror read-only-queryable, NOT canonical | §14.6 (L4 named), §14.16 (SQLite-NOT-for-config) — L4 read-only-queryable phrase in §3.2 body; sentinel §14.6 detects layer presence. Sufficient. |
| §14.5 | `models.<algo_id>` family resolves L0-L6, fail-loud if unset | §14.10 (family named), §14.11 (fail-loud rule) |
| §14.6 | MVP MCP surface = show + reload + isolate ONLY; no `hylla.config.set` | §14.17 (§5.11), §14.18-§14.20 (3 tools), §14.21 + §14.36 (no `hylla.config.set`) |
| §14.7 | `shadow.config.isolate` copies on demand; default inherits | §14.20 + body text in §6.2 |
| §14.8 | Validation is named-but-empty future axis | §14.13 (reserved-empty phrase) |
| §14.9 | Time-travel real; L4 has `version_start/version_end` | §14.12 (time-travel-config phrase) |
| §14.10 | All cascade/mirror/MCP/shadow paths cross-ref §1.1.17/§7 | §14.24-§14.27 (four explicit cross-ref sentinels covering §3.1.15 body + each of §5.11's three tools) |

All 10 LOCKs have ≥1 detection sentinel. §14.2 + §14.4 detection is layer-presence-based rather than rule-prose-direct, but the SKETCH §3.2 verbatim text carries the rule phrasing, so a builder cannot land §3.1.15 without the bootstrap-discipline + read-only-queryable language. Sufficient for plan-QA-proof.

---

## 3. Source fidelity — SKETCH §3-§6 vs Part XIV

| Region | Status | Notes |
|---|---|---|
| SKETCH §3.2 cascade table (L0-L6) | Faithful with controlled extensions | L0 Examples extended from Part XIV's "token_floor=50, default model IDs" to "summary_policy.token_floor = 50; default pool size; file_write_mode = read-only-graph" — picks up post-5.4/5.7 vocabulary (`file_write_mode`). Legitimate extension since 5.5 lands after 5.4/5.7. L3 Examples extended to include "per-graph `models.<algo_id>` values" — coherent with §3.1.15 `models.<algo_id>` family declaration. Neither extension changes scope/lifetime/store semantics. |
| SKETCH §3.2 precedence rule | Verbatim | "Most-specific wins. L6 > L5 > L4 > L3 > L2 > L1 > L0." matches Part XIV §XIV.1. |
| SKETCH §3.2 bootstrap discipline | Faithful | Part XIV §XIV.2 ("L0 + L1 mandatorily file-based"; chicken-egg bootstrap rationale; TOML non-negotiable) reproduced with minor wording smoothing. Semantics preserved. |
| SKETCH §3.2 time-travel | Faithful | Part XIV §XIV.4 use cases (`token_floor` at edge version_start; `enrichment_mode` switch query) reproduced with "first-class time-travel axis" framing. Consistent. |
| SKETCH §3.2 concrete example | Faithful | `summary_policy.token_floor` walkthrough — L0=50, L1=75, L2=100, L3=50, L4 ProjectConfig node, L5=200, L6=20, effective=20 — matches Part XIV §XIV.8 exactly. |
| SKETCH §3.2 validation reserved | Faithful | Part XIV §XIV.7 ("rule language design open, violation handling open, per-layer rules open, named-but-empty axis") reproduced with same hedge framing. |
| SKETCH §3.2 `models.<algo_id>` family | Faithful + extension | Part XIV does not directly enumerate `models.<algo_id>` as a cascade-keypath family — that material comes from OWNERSHIP_CONTRACT row 77 + SPEC.md §7.7. SKETCH §3.2 synthesizes the family declaration consistent with §7.7 and commits L3 as idiomatic home. Coherent. |
| SKETCH §3.2 per-tenant config isolation | Faithful + extension | Part XIV does not enumerate per-tenant config isolation in detail; this comes from 5.7's §7.4 multi-tenant dispatch model. SKETCH §3.2 synthesizes the cross-cut from §7.4 and pins per-tenant goroutine keypath ownership to 5.6/future-multi-tenant drop. Coherent with §9.1 routed open question. |
| SKETCH §3.2 DGraph mirror L4 | Faithful | Part XIV §XIV.3 (hybrid TOML-canonical + DGraph-mirror; SQLite rejected) + §XIV.1 (`kind=ProjectConfig` + `version_start/version_end`) reproduced. |
| SKETCH §4.2 §3.1.6 append | Faithful | One-sentence append confirming `[graphs.<key>]` = L3 home — matches Part XIV §XIV.9 ("§3.1.6 graph-registry pattern — confirm `[graphs.<key>]` sections are the L3 home"). |
| SKETCH §5.2 §1.1.15 | Faithful | Part XIV §XIV.9 invariant statement ("config is git-trackable; canonical source is TOML; DGraph mirror is read-only-queryable; SQLite explicitly NOT used for config") reproduced with the falsifiable clause appended. Falsifiable clause enumerates 4 violation cases — consistent with project memory `feedback_fail_loud_always`. |
| SKETCH §6.2 §5.11 | Faithful | Part XIV §XIV.5 (3-tool MVP surface + no write tool + rationale) + §XIV.6 (`shadow.config.isolate`) + §XIV.7 (validation forward-pointer) + post-MVP L4.5 forward-pointer all reproduced. |

**No verbatim-vs-paraphrase concerns.** Where SKETCH text extends source (L0 examples picking up `file_write_mode`; L3 examples adding `models.<algo_id>`; per-tenant isolation pulling from §7.4), the extensions are explicitly noted as cross-drop integration with 5.4/5.7 — legitimate planner scope.

---

## 4. Slot-vacancy verification

| Slot | Claim | Verdict | Evidence |
|---|---|---|---|
| §1.1.15 | Vacant between §1.1.14 (line 39) and §1.1.16 (line 40) | PASS | SPEC.md line 39 starts `- **§1.1.14 Hylla never runs tests.`; line 40 starts `- **§1.1.16 Search-result + graph-nav consumer-gate invariant.`. No §1.1.15 bullet exists between them. Container PLAN.md §2 row "§1.1.15 \| Config canonical TOML + git-trackable \| 5.5 \| Reserved" confirms slot reservation. OWNERSHIP_CONTRACT §1 row 46 confirms 5.5 owns. |
| §3.1.15 | Vacant — last §3.1.X is §3.1.14 | PASS | SPEC.md line 290 is `- **§3.1.14 The Hylla-feedback friction corpus.`; line 292 begins `### 3.2 What coupling problems get LEFT BEHIND`. §3.1.15 absent. SKETCH §3.1 confirms "no `§3.1.15` appears in SPEC.md." |
| §5.11 | Vacant — last §5.X is §5.10 ending at line 720 with `---` at 722 | PASS | SPEC.md line 713 is `### §5.10 Local-overlay dirty-mode`; section ends line 720; line 722 is `---`; line 724 begins `## 6. Polyglot tree-sitter ingestion`. No §5.11 between §5.10 closing line and the `---`. SKETCH §6.1 confirms. |
| §3.1.6 append target | Existing one-sentence bullet to append after | PASS | SPEC.md line 282 reads `- **§3.1.6 The graph-registry pattern** (multiple [graphs.<key>] per core.GraphConfig). Extends to multi-branch ingestion per §3.6.` — matches SKETCH §4.1's quoted anchor verbatim. Append target is the existing terminal sentence. |

---

## 5. Bracket-resolution correctness — §7.2 / §7.4 / §7.7 / §6.11.2

Forward-pointer brackets in current SPEC.md that the planner claims to resolve:

| Bracket | Source line | Resolution | Verdict |
|---|---|---|---|
| §7.2 ("Default 4 workers per tenant; config-cascade-owned (exact storage in a future config-cascade SPEC-revision drop)") | SPEC.md:1158 | SKETCH §3.2 per-tenant section: "per-tenant goroutine slot count (§7.2: 'default 4 workers per tenant; config-cascade-owned') is stored as a cascade key; the per-tenant cap keypath and its default value are declared at the multi-tenant dispatch sub-drop (DROP_5.6 / future multi-tenant SPEC-revision drop)." | RESOLVED-AS-NAMED-DEFERRAL. 5.5 commits the cascade *layer home* (a cascade key) but the *exact keypath shape* is deferred to 5.6 / multi-tenant drop. Per SKETCH §9.1, this is explicitly routed to orchestrator. **Acceptable** — 5.5 does what OWNERSHIP_CONTRACT row 31/34 commits it to (cascade storage anchoring), and SKETCH §9.1 surfaces the residual keypath-shape decision as a tracked open question, not a silent gap. |
| §7.4 ("Tenant config isolation: config cascade layers are per-tenant (§3.1.X; §7.4 references — exact storage in a future config-cascade SPEC-revision drop)") | SPEC.md:1197 | SKETCH §3.2 per-tenant config isolation sub-section: declares L2/L3 TOML `[tenants.<tenant_id>]` table family + L4 `kind=ProjectConfig` per-tenant rows + L6 inherently-per-tenant. | RESOLVED. SKETCH §3.2 gives concrete storage semantics for L2/L3/L4/L6 in multi-tenant mode. |
| §7.7 ("`models.<algo_id>` cascade keypath FAMILY is owned by the config cascade layer (a future config-cascade SPEC-revision drop specifies storage)") | SPEC.md:1252 | SKETCH §3.2 `models.<algo_id>` cascade keypath family sub-section: declares family + L0-L6 resolution + fail-loud rule (cross-ref §7.7) + "Any cascade layer (L0 through L6) may set a `models.<algo_id>` value; no layer is the exclusive home. L3 (`[graphs.<key>.models.<algo_id>]`) is the idiomatic home." | RESOLVED. Family declared, resolution semantics committed, idiomatic layer pinned. C3 satisfied. |
| §6.11.2 ("consumers declare per-language linter commands in their config (§3.1.X config cascade; exact keypath TBD by 5.5)") | SPEC.md:1111 | SKETCH §3.3 closing line + §9.2: "5.5 names the cascade layer (L2/L3) as the linter-config home … exact keypath shape (e.g. `[graphs.<key>.lint.<language>]`) is builder-drop scope for §6.11.2's consuming drop." | RESOLVED-AS-LAYER-PIN. 5.5 names L2/L3 as the linter-config home in cascade terms; exact TOML key shape (e.g. `lint.<language>` sub-table form) is deferred to the eventual §6.11.2-consuming builder drop. Per SKETCH §9.2, this is explicitly routed to orchestrator as an interpretive call. **Acceptable** — the §6.11.2 bracket text says "exact keypath TBD by 5.5"; SKETCH §9.2's interpretation that "layer home is 5.5's scope; exact key shape is the consuming drop's scope" is a reasonable plan-time read. Orchestrator should confirm with dev or accept the SKETCH's framing. |

All four brackets either RESOLVED or RESOLVED-AS-NAMED-DEFERRAL with explicit §9 open-question routing. No silent gap.

---

## 6. Cross-ref discipline (OWNERSHIP §6 mandate)

OWNERSHIP_CONTRACT §6 mandates §1.1.17 / §7 anchors on any SPEC text describing reads/writes, LLM dispatch, structural parsing, LSP query, cascade walking, ingestion dispatch, doc enrichment, algo registry invocation, shadow ops, multi-tenant scoping. The mandate scopes "FROM 5.4 ONWARD." 5.5 is post-5.4 and IN scope.

| Operation path in 5.5 SPEC text | Anchor present? |
|---|---|
| §3.1.15 cascade resolution merge | YES — "Config merge and L4 mirror reads run per §1.1.17 and §7" |
| §3.1.15 L4 DGraph mirror reads/writes | YES — "L4 mirror reads and writes run per §1.1.17 and §7" |
| §3.1.15 per-tenant config resolution + DGraph mirror writes | YES — "Config cascade resolution, DGraph mirror reads, and tenant-scoped writes all run per §1.1.17 and §7" |
| §5.11 `hylla.config.show` dispatch | YES — "Dispatch runs per §1.1.17 and §7" |
| §5.11 `hylla.config.reload` TOML reads + DGraph mirror writes | YES — "TOML reads and DGraph mirror writes run per §1.1.17 and §7" |
| §5.11 `shadow.config.isolate` shadow config reads + writes | YES — "Shadow config reads and writes run per §1.1.17 and §7" |
| §1.1.15 invariant statement (mentions DGraph mirror as read-only-queryable + falsifiable clause enumerating write-path violations) | NO direct anchor present. Invariant body cross-refs `§3.1.15` and `§5.11` (which themselves anchor §1.1.17/§7), but no direct `§1.1.17` / `§7` token in the §1.1.15 prose. |

**§1.1.15 advisory:** §1.1.15 is an invariant clause (not an operation-path description). OWNERSHIP §6 mandate text scopes "SPEC.md text … that describes ANY of the following operation paths" — invariants enumerating violation cases are arguably outside the operation-path-description scope. The §1.1.15 body anchors to `§3.1.15` and `§5.11` (which DO cross-ref §1.1.17/§7), making the chain reachable. This is consistent with how other invariants (e.g. §1.1.13, §1.1.14) treat their cross-refs (anchor to nearest section that does the work). **Not a blocker; advisory observation only.** Builder may add `(per §1.1.17 / §7)` to the §1.1.15 DGraph-mirror clause for symmetry if desired, but not required by the OWNERSHIP §6 mandate text as written.

Cross-sub-drop boundary respect: SKETCH §2.2 (no §3.1.3 edits — 5.2-owned), §2.3 (no §7 edits — 5.7-owned), §2.4 (no §5.4 SPEC-section edits), §2.6 (no OWNERSHIP §6 extension needed), §2.7 (no DROP-IDs in SPEC), §2.8 (no fantasy lib type names), §2.9 (no `hylla.config.set` in MVP) — all boundary fences explicit and verified against current SPEC.

---

## 7. Concern verdicts

### C1 — §1.1.15 slot reservation in container PLAN.md

PASS. Container `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` §2 slot table line 95: `§1.1.15 | Config canonical TOML + git-trackable | 5.5 | Reserved`. OWNERSHIP_CONTRACT §2 line 95 (sic) also confirms `§1.1.15 | Config canonical TOML + git-trackable | 5.5 | Reserved`. Slot reserved for 5.5; SPEC.md slot is vacant; SKETCH §5.2 lands the bullet there.

### C2 — Part XIV 7-layer completeness

PASS. Part XIV §XIV.1 enumerates exactly 7 layers L0-L6:
- L0 Compile-time defaults (Go source)
- L1 System TOML (`~/.hylla/config.toml`)
- L2 Project TOML (`<repo>/.hylla/config.toml`)
- L3 Per-graph TOML section (`[graphs.<key>]` tables)
- L4 DGraph mirror (`kind=ProjectConfig`)
- L5 Shadow config (optional, `kind=ShadowConfig`)
- L6 Per-spawn tuple

SKETCH §3.2 cascade layer table names all 7 with same scope/lifetime/store/examples semantics. Precedence rule (L6 > L5 > L4 > L3 > L2 > L1 > L0) reproduced. ✓

### C3 — `models.<algo_id>` keypath family canonicality + storage commitment

PASS. OWNERSHIP_CONTRACT §1 row 77 assigns 5.5 the `models.<algo_id>` cascade keypath family declaration + storage. SKETCH §3.2 `models.<algo_id>` sub-section:
- Declares the family ("Each algorithm registered in the algorithm registry … MAY have a corresponding `models.<algo_id>` key").
- Names concrete examples (`models.dm_llm`, `models.concept_extraction`, `models.summarization`).
- Commits resolution semantics ("Resolution follows L0-L6; the most-specific non-empty layer wins").
- Commits storage layer semantics ("Any cascade layer (L0 through L6) may set a `models.<algo_id>` value; no layer is the exclusive home. L3 (`[graphs.<key>.models.<algo_id>]`) is the idiomatic home for per-graph model selection").
- Commits fail-loud rule (cross-ref §7.7).

Storage layer commitment present. Family canonically declared. ✓

---

## 8. Falsification — counterexamples attempted

- **Does SKETCH §3.2 paraphrase Part XIV in a way that loses semantics?** No — L0 / L3 examples extended (post-5.4/5.7 vocabulary; coherent), bootstrap discipline + precedence + concrete example reproduced faithfully.
- **Does any sentinel detect a phrase the SKETCH doesn't actually require?** Spot-checked §14.11 (`fail loudly at startup.*unresolved`) — SKETCH §3.2 says "Hylla MUST fail loudly at startup — no silent fallback to any default model." Matches. §14.13 (`reserved.*but.*empty`) — SKETCH says "names `validation` as a reserved but empty axis in MVP." Matches.
- **Could the §3.1.6 append corrupt existing §3.1.6 text?** SKETCH §4.1 quotes existing text verbatim + §4.2 explicit "existing text MUST NOT be modified." Sentinel §14.23 uses `grep -A 1` lookahead so the appended sentence must follow the existing bullet. Safe.
- **Could §1.1.15 insertion shift line numbers and break downstream cross-refs?** Insertion adds one new bullet between §1.1.14 and §1.1.16; no existing section is renumbered (§-anchors are by section number not line). Sentinel §14.33 verifies §1.1.14 / §1.1.15 / §1.1.16 all exist post-edit. Safe.
- **Could §5.11 collide with §5.4 (Config-Mutation: EXCLUDED)?** SKETCH §6.1 explicit disambiguation: §5.4 EXCLUDES config-write capability; §5.11 is READ + reload-triggering only. No tool in §5.11 is a config write. Sentinel §14.36 verifies `hylla.config.set` appears only inside the negation clause. Safe.
- **Could the `hylla.config.reload` semantics conflict with §3.2.5 (rebuild redesigns config-refresh as per-spawn restart)?** SKETCH §6.2 says "A currently-live spawn retains its L6 per-spawn tuple; reload affects future spawns and the L4 mirror." Consistent with §3.2.5's per-spawn-restart framing — reload doesn't swap state mid-session for existing spawns. Safe.
- **Could the per-tenant config isolation invent a new tuple sub-axis that conflicts with 5.7's §3.1.3 additions?** SKETCH §3.2 per-tenant section references `scope_binding.tenant_id` (5.7-owned, already in §3.1.3 per OWNERSHIP row 36) and pins per-tenant goroutine keypath to a future drop. No new tuple sub-axis invented. Safe.
- **Could the L0 example `file_write_mode = read-only-graph` conflict with 5.4's §1.1.3 enum?** 5.4 enum (per OWNERSHIP §1 + post-5.4 SPEC) names modes; "read-only-graph" is a paraphrase of mode 1. The example is descriptive, not a normative re-declaration. Safe but **advisory**: builder should verify the exact L0 default value matches 5.4's §1.1.3 normative wording before insertion (mode 1 is named in §1.1.3 — pick the exact string the enum uses). Plan-QA does not block on this; it's a build-time mechanical check.

No unmitigated counterexample found.

---

## 9. Advisories (non-blocking; builder/orchestrator awareness)

1. **§1.1.15 body does not directly anchor §1.1.17/§7.** Invariant statements arguably outside OWNERSHIP §6 mandate's "operation-path" scope; chain-anchors through §3.1.15 + §5.11. Builder may add `(per §1.1.17 / §7)` to the DGraph-mirror clause for symmetry. Not a plan-QA blocker.
2. **L0 example string `file_write_mode = read-only-graph` may need exact-string alignment with 5.4's §1.1.3 enum.** Builder verifies exact mode string at insertion time.
3. **SKETCH §9.1 (per-tenant goroutine cap keypath) + §9.2 (style-lint keypath shape) routed to orchestrator** as named open questions. Orchestrator should confirm: (a) 5.6 picks up §9.1, (b) accept SKETCH §9.2's interpretation that 5.5 names layer-home only.
4. **§14.2 + §14.4 LOCK detection is layer-presence-based rather than rule-prose-direct.** Bootstrap-discipline + L4-read-only-queryable language IS in §3.2 body but no dedicated sentinel asserts the exact rule phrase. Acceptable — builder must land §3.2 verbatim, which includes the rules. Mild brittleness if SKETCH body drift were to occur, but §3.2 is the verbatim-insert target so drift is structurally prevented.

---

## Hylla Feedback

N/A — this plan-QA reviewed markdown-only drop content (SPEC.md amendments + workflow docs + design notes). Hylla is Go-only today; non-Go artifacts queried via Read directly. No Hylla MCP search invoked, none needed.
