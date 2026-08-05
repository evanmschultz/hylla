# HANDOFF — next session (2026-08-05 · local gate GREEN at 524bbd36 · 8 unpushed · resume = §0-NOW)

> Full prior handoff (143 KB) is at `git show 524bbd36:docs/HANDOFF_NEXT_SESSION.md`.
> Historical checkpoint evidence, landed-unit lists, and archived handoffs were DELETED here
> because `git log` and `docs/MVP_DECISIONS_LOG.md` already hold them. **Nothing live was cut.**
> Everything below is CURRENT and ACTIONABLE. Keep it that way — if a block stops being
> actionable, delete it rather than marking it historical.

## 0-NOW. CURRENT STATE (byte-verified 2026-08-05)

- **`cargo xtask ci` = ALL GATES GREEN**, exit 0, at `a9fb7785`, with the §11 Homebrew-shadow
  workaround (`PATH=~/.cargo/bin:$PATH`; Homebrew rustc 1.97.1 shadows rustup 1.97.0). Line
  coverage **93.20%** (floor 70%). Full CLI **37.55 / 38 MiB** — **0.45 MiB headroom, tightening**.
  Slim sidecar SKIPPED pending Q4.
- **`main` is 8 commits ahead of `origin/main`, UNPUSHED. Tree clean.** HEAD `524bbd36`.
- **Hosted CI has NOT run these commits.** Local green ≠ hosted green. Push (with consent) and
  watch the exact SHA.
- Graphify current: 15,802 nodes / 43,899 edges / 634 communities.

### The red CI is FIXED — and how the diagnosis went wrong

Cause was `StorageAdapter` missing checkpoint forwarding, exactly as the prior handoff and DL-140
said. **This session's orchestrator contradicted both and was wrong**: it ran `cargo check` +
clippy, saw exit 0, concluded the claim was stale. Those five methods have **fail-loud trait
DEFAULTS** (`crates/hylla-storage/src/traits.rs:1437/1451/1462/1475/1523`) — the code compiles and
fails at RUNTIME.

**Lesson: `cargo check` exit 0 says nothing about a trait-default runtime failure. Run the tests.**

Landed: 8 clippy sites cleared (zero `#[allow]`), five checkpoint/epoch methods forwarded through
both `StorageAdapter` (`tools/ingest.rs:121` — the handoff's `:106` was stale) and
`CommittedOnlyReads` (`tools/skill.rs:152`). `hylla-mcp` 424/6 → **430/430**; `hylla-ingest`
**310/310**. Plain delegation was ruled correct for `CommittedOnlyReads` with evidence:
`IngestCheckpoint` carries no node/edge rows, ingest never mints working bands, and the wrapper's
filter lives entirely in `nodes`/`edges`, which stay overridden.

### Cascade reinstated — DL-142…147

`docs/CASCADE_METHODOLOGY.md` is a REWRITE of the doc deleted by `06b64cd8`. Deliberate reversal.
**Scope: cascade governs how WE build Hylla. It never enters the product, the binary, or any
user-facing enum.** Corollary: **Hylla supplies ENFORCEMENT; the user supplies the TAXONOMY.**
QA density = hybrid by risk tier · builder cap 1–2 blocks / **≤60 prod LOC** · `cas_*` agents as
agent files with `--bare` bundles as a named unit · Tasks live + `docs/cascades/<name>.md` durable
· vocabulary = `structural_type` + `kind` + `lens` + `multiplicity`, `role` dropped.
`docs/ARTICLES.md` maps 16 articles across 6 tracks with falsification conditions.

### Terminology rulings (dev, 2026-08-05) — SPEC §4.20 is the authority

- **Topological community detection is an MVP FEATURE.** Ruled in, **NOT designed, NOT
  scheduled.** SPEC §4.20.3 lists six research items that MUST complete first. No
  Louvain/Leiden/modularity/Infomap/SBM code exists anywhere today.
- **`Community`/`get_community`/`hylla_community` are RENAMED** (`ConceptGroup` proposed). Clean
  break, no aliases, per DL-45. The name `community` is RESERVED for topological detection.
- **`concept` is KEPT** pending verification and a `/grill` pass.

### ⚠️ EVERY TERMINOLOGY CLAIM IN THESE DOCS IS UNVERIFIED TRAINING RECALL

ISO 1087/704, W3C SKOS, WordNet, Formal Concept Analysis, Newman–Girvan, Louvain, Leiden, Infomap,
Karrer–Newman, Peixoto, Fortunato–Barthélemy — in SPEC §4.20 and `docs/ARTICLES.md`. **NOT ONE was
looked up. NOT ONE has a verified source, clause number, or access date.** They are LEADS.
**Verify against PRIMARY sources before any appears in an article, code comment, or third-party
claim.** A confident-sounding citation from a model is a hypothesis, not a fact.

---

## 0-NEXT. MANDATE FOR THE NEXT SESSION (dev-ruled 2026-08-05)

A **research + hardening + planning** session. It does NOT build product features. Deliverable: a
repo whose docs are true and minimal, a cascade setup, and a handoff a following session can
`/cascade` to MVP feature-complete.

### Phase 1 — Real research

1. Verify every terminology claim in SPEC §4.20 against primary sources; correct SPEC and
   `ARTICLES.md` where training recall was wrong. Record URL + access date.
2. `/grill` the `concept` model: does the concept node / `expresses` edge / alias / `sense_id`
   design actually match established practice and do everything intended? Surface mismatches.
3. Research SPEC §4.20.3's six items and produce a design proposal with stated tradeoffs.

### Phase 2 — Doc hardening + TOKEN REDUCTION (report measured before/after)

Always-loaded ≈ 20,500 tok. Read-first set §13 mandates ≈ 71,700 tok.

1. **`HYLLA.md` is 45,377 ch, over the ~40,000 warning threshold.** Trim §9/§1 status prose (commit
   SHAs, run IDs, ms measurements, test counts — a changelog, not a constitution) and §10's
   per-crate gotcha duplication. **Cut no rule.** Correct §10's `hylla-search` row, which says
   "community projections" and is now misleading. **Batch ALL edits into ONE write** — editing an
   always-loaded memory file mid-session re-injects the whole file (~11.3k tok).
2. Contradiction sweep. Stale terms: `as_of_version` → `as_of` (8 files) · `dgraph` in
   `REMEDIATION_AND_ENRICHMENT_PLAN.md` · `hylla-edit` (5 files, crate never existed) · `turso` →
   `libsql` prose. Mark `MVP_BUILD_PLAN.md` / `WAVE2_PLAN.md` / `GROUP_D_PLAN.md` superseded or
   delete — nothing references them.
3. `~/.claude/projects/-Users-evanschultz-Developer-hylla-hylla/memory/MEMORY.md` — 79 entries,
   ~30 self-labelled SUPERSEDED. Prune. Costs ~4,200 tok/session.
4. `docs/DEV.md` is a 72-byte title with no body. Resolve or delete.
5. **Keep THIS file lean.** It was cut from 143 KB on 2026-08-05. Do not let it regrow.

### Phase 3 — Cascade setup

1. `cas_*` agents in `main/.claude/agents/`, converting and REPLACING the nine `ta_*` personas.
2. `/cascade` skill at `main/.claude/skills/cascade/SKILL.md`, **per-skill symlinked** from the
   bare root per the bare `CLAUDE.md` discipline block. Never duplicate.
3. Audit-recorder unit. `PreToolUse`/`PostToolUse` DO fire inside subagents carrying `agent_id`;
   current matchers (`Bash`, `Agent`) miss every internal call. **Do NOT just widen to `.*`** —
   that fires a cold `python3` on every main-loop call, and `agent_audit.py` injects
   `additionalContext` uncapped with O(n²) growth. Needs a separate lightweight recorder that
   writes to disk only when `agent_id` is present and injects nothing.
4. `Community` → `ConceptGroup` rename unit (code + MCP wire name + docs) per SPEC §4.20.

### Phase 4 — Plan to MVP feature-complete, then hand off

Must include the fresh-DB G12 e2e with dev-ruled model tiering: **smaller model + less thinking for
block summaries; larger model + more thinking for concept connections** (codex terra/sol preferred;
sonnet/opus only if those cannot serve the openai-compat adapter — verify, do not assume).
**Embeddings via OpenRouter/OpenAI.** Old dogfood DB DELETED and rebuilt fresh per HYLLA.md §3's
G12 preflight (exact identity/hash requirements, not optional). Verify every artifact type actually
parses so embeddings can happen — a silent parse gap invalidates the run. **The e2e must be able to
come out NEGATIVE.** Findings that could not disprove anything are not findings.

### Standing constraints

- **Every governance/doc edit gets a Sol falsification pass before it is done** (DL-140, §5).
  Orchestrator doc output is NOT self-certifying.
- Line numbers from ANY source — graph, handoff, dispatch brief — are hints to RE-DERIVE. Three
  drift instances found on 2026-08-04.
- Never push without explicit consent.

---

## 1. THE DECISIVE FINDING — BUILT, TESTED, NEVER WIRED

Four capabilities are implemented, green in isolation, and NOT REACHABLE IN PRODUCTION. **This —
not unit count — is why Hylla cannot be dogfooded.** Per-unit QA cannot see it; only cross-seam
audit does.

1. **You cannot edit one line of Hylla CODE through Hylla.** `SettingsDb::lsp_set`
   (`crates/hylla-settings/src/lsp.rs:63`) has ZERO production callers — every call site is under
   `#[cfg(test)]`. No `hylla lsp` CLI subcommand, no devserver/Tauri write route. So `lsp_gate`
   fail-closes and every `edit_region`/`create_file`/`move_file` on a `.rs` file is REFUSED.
   **Nuance:** non-code files ARE writable by design (`hylla-mcp/src/tools/gdd.rs:3506-3515`,
   `:3539` exempt Markdown/Text/Json/Yaml/Toml/Xml/Makefile so G12 can write plain+config files).
   GDD works for docs TODAY and is dead for code. The product thesis is switched off with no switch.
2. **Prompt templates are WRITE-ONLY w.r.t. generation.** CRUD surfaces exist (devserver `/prompt`,
   Tauri `hylla_prompt_*`, FE e2e coverage). The real defect is narrower: **NO generation path ever
   READS a settings prompt template.** `hylla-llm`'s registry is consumed outside its crate only by
   `hylla-concept/src/analogy/verdict.rs`, and `hylla-mcp/src/tools/enrich.rs`'s
   `EnrichmentContextOutput` has NO prompt field. Enrichment cannot produce grounded summaries.
3. **The prompt registry is keyed on a vocabulary structural ingest never emits.**
   `hylla-ingest/src/builder/code.rs:695` mints `format!("code.{}", block.kind)` where `block.kind`
   is the RAW TREE-SITTER GRAMMAR KIND — `code.function_item`, `code.struct_item`. But
   `from_bage_kind` (`hylla-llm/src/prompts/mod.rs:83-99`) expects a NORMALIZED taxonomy
   (`"function"`, `"struct"`). Every declaration in every language fails `prompt-unregistered`
   EXCEPT Ruby's bare `method`/`class`/`module`, which coincidentally match. **Not a mapping
   patch:** grammar kinds are per-language and unbounded, so teaching `from_bage_kind` the grammar
   vocabulary does not converge. `builder/code.rs:345` shows TIER-2 already uses canonical
   `code.<Family>`; tier-1 never adopted it. Normalizing tier-1 kinds touches NODE IDENTITY, so
   this is a design unit. **PR1a is BLOCKING**; its three files were REVERTED 2026-08-03 — tests
   passed while real data would fail, because fixtures fed the registry its own vocabulary.
4. **`hylla serve` with no authority tuple binds UNRESTRICTED** —
   `crates/hylla-cli/src/cmd/serve.rs:90-92`. All narrowing comes from lagom arg-pins only.

## 2. DUPLICATED-LOGIC CLASS — hand-written `impl Storage for X` forwarders

`rg "impl Storage for" crates/` = **14 hand-written implementations.** Two are PRODUCTION
forwarding newtypes (`tools/ingest.rs`, `tools/skill.rs`); the rest are test-side with the same
gap. **Every time the `Storage` trait grows, ~14 sites must be updated by hand, and any missed one
silently inherits a fail-loud default.** A manual mirror maintained by discipline, not by the type
system. ICKPT is the receipt: five new methods, two production forwarders not updated, CI red.

`contract.rs` contains ZERO checkpoint methods — the contract suite does not cover ICKPT, so a
"faithful double" would NOT have caught this. `InMemoryStorage` lives solely in
`hylla-test-support/tests/self_test.rs` (~2.8k lines); deleting it is a SEPARATE, smaller question
and is NOT the fix.

**FIX DIRECTION — needs a developer ruling, do NOT execute unasked:** (i) a blanket
`impl<T: Deref<Target = dyn Storage>> Storage for T` or a delegating macro so a wrapper cannot
silently omit a method; (ii) give the checkpoint methods NO default body so every impl must decide
explicitly and the compiler enforces it; (iii) extend `storage_contract_suite` to cover the
checkpoint surface. **(ii) + (iii) together would have made this failure impossible.**

### MANDATORY SWEEP — find every other instance of the class

Report findings with `file:line`, severity-tagged per DL-139. Do not fix silently.

1. **Hand-written forwarders over a port.** For each port run `rg "impl <Trait> for"` and ask:
   how many hand-written impls, and would adding a defaulted method silently break any? Check
   `Embedder`/`ChatModel`/`AnalogyJudge`, `DocLoader`/`BlobStore`, the parser port. A wrapper that
   FORWARDS is duplication; a genuinely different adapter is not.
2. **Semantics restated in more than one place.** CAS/ABA guards, forward-only window closing,
   scope/branch validation, digest canonicalisation, fail-loud refusal predicates.
   `reject_applied_checkpoint`'s 13 call sites are a good start: shared gate, or seven copies?
3. **Vocabularies defined twice.** PR1a IS this class. Find every other place two subsystems name
   the same concept differently — node kinds, edge families, scope keys, error tags, MCP wire names
   vs internal enums.
4. **Fixtures modelling an assumed contract instead of the real producer's output.** Three verified
   instances: the tautological vector assertion, PDF tests early-returning PASS when Pdfium is
   absent, PR1a's fixtures. For every hand-built fixture: does a PRODUCTION path emit this shape?

**This sweep is higher value than any single pending unit** — it is the class that produced four
unwired subsystems and a red CI, and per-unit QA structurally cannot see it.

## 3. OPEN QUESTIONS — tagged VERIFIED / SUSPECTED / UNKNOWN. Do not treat SUSPECTED as fact.

- **VERIFIED, CAUSE UNKNOWN — a 6-day-old orphaned MCP stack held the corpus DB open.**
  `lagom serve` → `hylla serve` ran 2026-07-28 → 2026-08-03. A live instance of the lagom orphan
  class fixed in 0.1.1 (LGM-2), running the OLD binary, so it could never reap itself.
  **Consequences to check:** measurements taken while it ran may be suspect; several gates ran
  25–45 min. **Investigate:** does Hylla itself orphan MCP children, and does anything else hold
  the corpus open across sessions?
- **VERIFIED — the sealed researcher reports 0 nodes.** The lagom-gated `hylla_researcher`
  initializes and answers, but `hylla_graph_stats` returns a 0-node corpus. UNKNOWN whether it is a
  wrong DB path in `.codex/hylla-researcher.toml`, a genuinely empty corpus, or a scope/branch
  mismatch. **Blocks using Hylla to reason about Hylla; must resolve before G12 relies on it.**
- **VERIFIED, RULING PENDING — ICKPT needs TWO HYLLA amendments.** It adds
  `apply_ingest_candidate` and `finalize_ingest_candidate` as trait-level write entrypoints where
  §1 enumerates `apply` + `apply_cas` + `promote_working` exhaustively; and it REPLACES the ratified
  structural-ingest crash-recovery model ("atomic apply + run journal → wipe+redo") with
  durable-checkpoint + idempotent replay — zero `journal` references remain in `pipeline.rs`.
  Mitigations are real. **No developer ruling given; the code is COMMITTED and PUSHED ahead of it.**
- **VERIFIED, UNRESOLVED — `L2`'s replacement vector assertion has no production-path falsifier.**
  Rated MAJOR: the new score bound's discriminating power is argued from the test's own query
  vector, not proven by suppressing a production write.
- **VERIFIED, UNRESOLVED — `WFAUTH`'s `AuthorityShape::Pair` removes the fail-closed mint backstop
  for pair-shaped tools that are NOT WgS**, notably the PRIVILEGED `hylla_ingest`, which has no
  server-side `AuthorityBinding` gate. Mitigated ONLY because no shipped profile keeps it — a
  coincidence, not a control. **Investigate before any profile change.**
- **VERIFIED, PENDING — `ICKPT-M`** (`ALTER TABLE ADD COLUMN` can never install a table-level CHECK,
  so a pre-fix DB keeps a permissive one forever) and **`SVCHK`** (`snapshot_versions` NULL-pairing
  has no CHECK; a naive one collides with F8's deliberate fail-loud handling of legacy rows —
  POLICY ruling required, orchestrator rec is keep F8).
- **VERIFIED — `MCPID`:** Hylla's MCP server advertises itself as `rmcp` 2.1.0 because `hylla-mcp`
  never overrides `get_info`.
- **SUSPECTED — the recurring defect class is "tests model an assumed contract, not the real
  producer's output."** See §2 item 4. Invisible to per-unit QA; most likely place further
  "green but broken" surfaces hide.

## 4. ORDERED PATH TO DOGFOODING

Before any further MVP-lane work:

1. **Expose LSP registration** (`hylla lsp set/list/remove`, or make the L2 gate config opt-in).
   Nothing else matters until this lands — everything downstream is untestable on real Rust.
2. **Add `hylla_gdd_read{node_id}`** returning region bytes + current `region_hash` (plus a
   whole-file variant). Without it "agents never use built-in file tools" is unimplementable and
   every edit is a blind rewrite.
3. **Add a parse floor** — reject an edit whose post-edit tree has ERROR nodes before commit; stop
   `ScopeLost` from silently closing a node when the real cause is a syntax error.
4. **Mint new declarations in the fold** — emit `WorkingSetOp::Open` for post-edit blocks with no
   pre-edit row, or at minimum fail loud with the untracked count. Silent under-representation is
   the biggest threat to graph quality once editing starts.
5. **Non-destructive exit** for disk-landed/graph-rejected: a path-scoped `hylla_gdd_rederive`.
6. Wire `rename_changeset` into `move_file` (G10) · 7. `hylla_gdd_status` · 8. G12b regenerate
   `packaging/lagom/gdd-editor.toml` from the live registry · 9. strengthen the concurrency lock
   (disk-hash-vs-graph `file_raw_hash` equality, not XOR) · 10. reconcile GDD docs.

**SEQUENCING RULING: dogfooding does NOT require MVP feature-complete.** The concept lane
(`E7b-2B`/`E7c`/`E8`), `FE3d`, `Q4`, `GPAR-PRE`, `PR1b`/`PR1c` are NOT needed to use GDD. A working
dogfood loop is ~11 units (GDD 1-5, `WFAUTH-2/3`, `G12b`, `NCA-2/3/4`, `WF5C`) vs ~28 for full MVP.
**Build the remaining lanes THROUGH Hylla** so the rest of the roadmap becomes dogfood evidence.

## 5. PRE-PUSH GATE RECIPE

Run only when all builders/reviewers are idle and no other Cargo process is active. Bounded units
accumulate into one coherent code wave; run this once on the final combined tree, then push and pin
CI to that exact SHA. Documentation-only changes ride with the next code wave.

1. `cargo xtask env-guard` + `cargo fmt --all -- --check`. Clippy ONLY with an explicit fresh or
   verified-clean target, never the saturated default:
   `CARGO_TARGET_DIR=$(mktemp -d) cargo clippy --all-targets --all-features --workspace -- -D warnings`
2. Standalone discovery with a second fresh target:
   `CARGO_TARGET_DIR=$(mktemp -d) cargo nextest run --workspace --all-features --no-run`, require
   exit 0. Never silently fall back to the HK8-saturated default.
3. Foreground, serially N=1..6, reusing the clean compiled target:
   `cargo nextest run --workspace --all-features --partition count:N/6 --test-threads=8 --no-fail-fast`
4. `cargo xtask coverage` and `cargo xtask size`. **A reported SKIP is not a false pass.**
5. Affected non-Rust gates. Orchestrator commits, runs `graphify update .` after every commit,
   refreshes this handoff, then pushes and pins CI. `git add -N` untracked files before diff review;
   subagents never stage.

Sandbox note: loopback-bind tests fail under sandbox solely because local port binding is denied —
rerun the exact partition outside the sandbox for the authoritative result.

## 6. GOTCHAS THAT STAY TRUE

- **Homebrew rust shadows rustup** → `xtask ci` fails "llvm-tools-preview not found". Check
  `which -a rustc cargo`; prefix `PATH=/Users/evanschultz/.cargo/bin:$PATH`.
- **HK8/DL-100 nextest stall** is a saturated-target-dir problem, not a test problem. Use a fresh
  `CARGO_TARGET_DIR`; never delete/rotate the old cache without explicit approval.
- **Graphify incremental extraction can under-report deletions.** Inspect the rebuilt delta and use
  `--force` only when the shrink is expected and byte-verified. (A 2026-08-04 "524-node shrink" was
  an incremental artifact — the forced rebuild GREW the graph.)
- **`/clear` does NOT restart the process** — MCP stdio servers keep running the old binary. Fully
  restart `claude` to pick up Hylla MCP changes. Settings files DO appear to hot-reload.
- **`pkill -f` kills other sessions** — track exact PIDs. Single-line Bash only. No wall-clock
  estimates; work-volume metrics only.
