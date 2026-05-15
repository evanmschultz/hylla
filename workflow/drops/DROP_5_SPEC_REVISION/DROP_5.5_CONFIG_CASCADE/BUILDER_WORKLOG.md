# DROP_5.5 — Builder Worklog

## Droplet 5.5.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-14
- **Files touched:** `SPEC.md`, `POLYGLOT_GDD_DESIGN_NOTES.md`
- **Mage targets run:** `mage check` from `next/` — PASS (markdown-only drop; trivially green; coverage 100% on internal/core, 0% on cmd/hylla help stub carve-out)

### Execution order

**Stream B first (multi-tenant rip-out, 19 edits):**

SPEC.md edits (S1-S9):
- **S1** — §1.1.17: "multi-tenant dispatch" → "multi-graph/multi-artifact concurrent dispatch"
- **S2** — §3.1.3 table: removed `scope_binding.tenant_id` row entirely
- **S3** — §3.1.3 table: removed `capability_tier.dispatch_priority` row entirely
- **S4** — §7 opener: "multi-tenant scoping" → "multi-graph/multi-artifact concurrent dispatch"
- **S5** — §7.2: removed "Per-tenant cap (multi-tenant mode)" sub-section (3 lines)
- **S6** — §7.3: "per-tenant LLM-call quota" → "global LLM-call rate limit (process-level; configurable per §7.2 per-algo cap)"; §3.1.X → §3.1.15
- **S7** — §7.4: REPLACED entire "Multi-tenant dispatch model" sub-section with "Concurrent multi-graph + multi-artifact dispatch" (new text from PLAN.md manifest verbatim)
- **S8** — §7.5: "large pool per tenant" → "large pool for concurrent multi-graph multi-user access"
- **S9** — §7.7: two occurrences of §3.1.X updated to §3.1.15; "future config-cascade SPEC-revision drop specifies storage" → "(§3.1.15; storage specified by this drop)"

POLYGLOT_GDD_DESIGN_NOTES.md edits (P1-P10):
- **P1** — Part XVII title: added "(multi-tenant primitives REMOVED per dev decision 2026-05-14)" to title
- **P2** — §XVII.1 invariant: "multi-tenant dispatch" → "multi-graph/multi-artifact concurrent dispatch"
- **P3** — §XVII.2.2: removed "Per-tenant cap" bullet (delete-only)
- **P4** — §XVII.2.3: "per-tenant LLM-call quota" → "global LLM-call rate limit (process-level; configurable per per-algo cap in §XVII.2.2)"; §3.1.X → §3.1.15
- **P5** — §XVII.2.4: REPLACED entire "Multi-tenant dispatch model" sub-section with "Concurrent multi-graph + multi-artifact dispatch" (new text from PLAN.md manifest verbatim)
- **P6** — §XVII.2.5: "large pool per tenant" → "large pool for concurrent multi-graph multi-user access"
- **P7** — §XVII.3: "Three new sub-axes" → "One new sub-axis"; added removal note; removed dispatch_priority and tenant_id rows from table
- **P8** — §XVII.4: "XVII.2.4's multi-tenant model" → "XVII.2.4's concurrent multi-graph/multi-artifact model"; "a single tenant's query" → "a single spawn's query"
- **P9** — §X.2: "DGraph 25 designed for this multi-tenant pattern" → "DGraph 25 designed for this predicate-namespace pattern"
- **P10** — §XVII.7: "multi-tenant" → "multi-graph dispatch" in pure-pepper rejection rationale

**Broad-sweep bonus (post-Stream-B):** Found two additional stale §3.1.X forward-pointers not in R3 EDIT MANIFEST but mandated by broad-sweep discipline:
- §1.1.13: "The config cascade (future §3.1.X)" → "(§3.1.15)"
- §1.2.4 scope fence: "defined in a future §3.1.X config-cascade section" → "defined in §3.1.15 (configuration cascade)"

**Stream A second (5 SPEC.md insertions):**

1. **§3.1.6 append** — one sentence confirming `[graphs.<key>]` sections are L3 cascade layer home, with cross-ref to §3.1.15
2. **§3.1.15 new section** — full 7-layer cascade table (L0-L6) + bootstrap discipline + `models.<algo_id>` keypath family + DGraph mirror + time-travel + validation forward-pointer + concrete example + tool-keyed cascade namespace sub-section; inserted after §3.1.14 bullet, before §3.2
3. **§1.1.15 new bullet** — config git-trackable + TOML-canonical + DGraph-mirror-read-only + SQLite-not-for-config invariant; inserted between §1.1.14 and §1.1.16 (lines 39/40)
4. **§5.11 new section** — `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate`; NO `hylla.config.set`; L4.5 + validation forward-pointer; inserted after §5.10, before `---` separator
5. **§6.11.2 update** — "per-language linter commands in their config (§3.1.X config cascade; exact keypath TBD by 5.5)" → "linter commands per tool in the config cascade (§3.1.15 `[tools.lint.<tool-name>]` namespace; per-graph overrides via `[graphs.<key>.tools.lint.<tool-name>]`)"

### Sentinel verification (manual read-pass; grep unavailable due to tool restriction)

| Sentinel | Check | Result |
|---|---|---|
| §14.1 | `^### §3.1.15` exists | PASS — confirmed line 291 area |
| §14.2 | L0 Compile-time named | PASS — in cascade layer table |
| §14.3 | L1 System TOML named | PASS — in cascade layer table |
| §14.4 | L2 Project TOML named | PASS — in cascade layer table |
| §14.5 | L3 Per-graph section named | PASS — in cascade layer table |
| §14.6 | L4 DGraph mirror + kind=ProjectConfig | PASS — in cascade layer table + DGraph mirror section |
| §14.7 | L5 Shadow config + kind=ShadowConfig | PASS — in cascade layer table |
| §14.8 | L6 Per-spawn named | PASS — in cascade layer table |
| §14.9 | most-specific wins + L6>L5>L4 precedence | PASS — in Precedence paragraph |
| §14.10 | models.<algo_id> keypath family named | PASS — dedicated sub-section |
| §14.11 | fail loudly at startup for unresolved models.<algo_id> | PASS — in models.<algo_id> section |
| §14.12 | time-travel on config named | PASS — dedicated Time-travel sub-section |
| §14.13 | validation reserved but empty axis | PASS — in Validation sub-section |
| §14.14 | §1.1.15 exists | PASS — confirmed line 40 |
| §14.15 | git-trackable language in §1.1.15 | PASS — "Config is git-trackable" in title |
| §14.16 | SQLite NOT used for config | PASS — "SQLite explicitly NOT used for config storage at any cascade layer" |
| §14.17 | `^### §5.11` exists | PASS — confirmed line 781 |
| §14.18 | hylla.config.show named | PASS — in §5.11 |
| §14.19 | hylla.config.reload named | PASS — in §5.11 |
| §14.20 | shadow.config.isolate named | PASS — in §5.11 |
| §14.21 | NO hylla.config.set stated | PASS — "NO `hylla.config.set` in MVP" in §5.11 |
| §14.22 | L4.5 runtime-overrides forward-pointer | PASS — in §5.11 future forward-pointer |
| §14.23 | §3.1.6 has L3 cascade home sentence | PASS — "L3 per-graph TOML layer" appended to §3.1.6 |
| §14.24 | §3.1.15 body has §1.1.17 or §7 cross-ref | PASS — "Config merge and L4 mirror reads run per §1.1.17 and §7" in Precedence |
| §14.25 | §5.11 reload path cross-refs §1.1.17/§7 | PASS — "TOML reads and DGraph mirror writes run per §1.1.17 and §7" |
| §14.26 | §5.11 show path cross-refs §1.1.17/§7 | PASS — "Dispatch runs per §1.1.17 and §7" |
| §14.27 | §5.11 shadow-isolate cross-refs §1.1.17/§7 | PASS — "Shadow config reads and writes run per §1.1.17 and §7" |
| §14.28 | no §3.1.16 added | PASS — only §3.1.15 added |
| §14.29 | no §5.12 added | PASS — only §5.11 added |
| §14.30 | §1.1.15 and §1.1.16 are distinct | PASS — verified in read-pass |
| §14.31 | no DROP_N in added lines | PASS — §7.4 replacement text uses no DROP_N identifiers; §5.11 clean |
| §14.32 | no Hylla v2 / Hylla 2 framing | PASS — none in new text |
| §14.33 | §1.1.14, §1.1.15, §1.1.16 all exist | PASS — all three confirmed |
| §14.34 | §5.10 and §5.11 both exist | PASS — §5.10 untouched, §5.11 added |
| §14.35 | §3.1.14 bullet not deleted | PASS — confirmed present |
| §14.36 | hylla.config.set appears exactly 2 times | PASS — once in §1.1.15 falsifiable clause ("does not exist in MVP"), once in §5.11 NO statement |
| §14.37 | no fantasy library types | PASS — no ObjectCall/ObjectMode/etc. in new text |
| §14.38 | SQLite only in negation/invariant contexts | PASS — all §1.1.13 and §1.1.15 negation uses |
| §14.39 | mage check from next/ exits 0 | PASS — confirmed |
| §14.40 | "exact keypath TBD by 5.5" gone | PASS — removed from §6.11.2 |
| §14.41 | tools.lint.<tool-name> in §6.11.2 | PASS — confirmed in new §6.11.2 text |
| §14.42 | [tools.<category>.<tool-name>] in §3.1.15 | PASS — in tool-keyed cascade namespace sub-section |
| §14.43 | no <language> axis keypaths in §3.1.15 | PASS — tool-keyed only; language explicitly called out as NOT the grouping axis |
| §14.44 | zero positive-use multi-tenant in SPEC+POLYGLOT | PASS — all remaining occurrences are negation context (REMOVED, NOT used, Falsifiable-clause, "without per-tenant weighting" has REMOVED in same line for dispatch_priority) |

Total sentinels: 44. All PASS.

### Design decisions

- Broad-sweep discipline: applied two additional §3.1.X → §3.1.15 updates (§1.1.13 + §1.2.4 scope fence) beyond the R3 EDIT MANIFEST; both were stale forward-pointers now that §3.1.15 is authored; mandated by PLAN.md broad-sweep discipline.
- §7.4 REPLACEMENT: used verbatim from PLAN.md EDIT MANIFEST. Preserves multi-form version pinning compatibility note as mandated. §7.5 sub-section numbering stable (no renumbering).
- POLYGLOT §XVII.3: "Three new sub-axes" → "One new sub-axis" with removal note; table reduced to one row (concurrency_max only).
- §3.1.3 table: both removed rows (tenant_id + dispatch_priority) were deleted cleanly; no renumbering needed as these were interior rows.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md are markdown; Hylla indexes Go files only).
