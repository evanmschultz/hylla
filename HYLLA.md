# HYLLA.md — the constitution

> Loaded as common project memory from the workspace root by any harness. **THIS FILE IS THE
> SINGLE AUTHORITY** for architecture, quality, safety, sequencing, AND dispatch/model policy.
> `AGENTS.md` was DELETED 2026-08-04 (developer decision); do not recreate it. `CLAUDE.md` in both
> the bare root and `main/` is a POINTER to this file and carries no independent rules. If any
> other document contradicts this one, this one wins.
> Read-first set: `docs/HANDOFF_NEXT_SESSION.md` §0-NOW (ACTIVE pending-chain sequencing) ·
> `docs/MVP_EXECUTION_PLAN.md` (unit specs/tracks; wave framing superseded by handoff groups) ·
> `docs/PLATFORM_VISION.md` (ratified rulings) · `docs/DEFERRED.md` (everything postponed +
> why) · `docs/RUST_REWRITE_LESSONS.md` · `docs/DEPENDENCIES.md` (verified pins).

## 1. What Hylla is

Local-first knowledge-graph workbench: ingest code/docs/papers into a versioned graph
(embedded libsql), enrich bottom-up with grounded summaries, map cross-domain concepts, serve
grounded context to AI agents over MCP — plus an agent-orchestration layer (workflows, fusion,
audit) and a Tauri desktop app (terax fork). Users bring their own harnesses (Claude Code,
Codex, omp, …) and API keys; Hylla builds no LLM infrastructure.

Decided, load-bearing every wave:

- **Provider-not-decider CORE (SPEC §1.1.20, amended 2026-07-12).** The core crates supply
  grounded graph context; skills return graph-group + findings + `suggested_next` + UNKNOWNS —
  never verdicts. The HARNESS LAYER (workflow engine, harness runner, fusion, audit) sits in
  separate crates ON TOP; provider purity is a core-crate-boundary invariant, not a repo-wide
  ban.
- **Skill = graph-pull/graph-nav primitive** (RENAME LANDED, ratified 2026-07-13 DL-45: standard
  language; the old "debrief" coinage is dropped, clean break — no aliases). Wire names
  `hylla_skill_run` / `hylla_skill_list`, crate `hylla-skill`, types `SkillDef`/`SkillResult`,
  CLI `hylla skill`. Atomic sweep (docs + code) = plan unit Sk1, landed. Skills traverse the
  static graph (tier-1 + tier-2 nodes, §6.2) to surface state
  and prevent-before-it-happens findings (e.g. resource opened, never released), never verdicts.
- **Concept mapping = cross-domain concept groups**: embeddings PREFILTER + LLM pairwise
  VERDICT (both, never slug-match) over ENFORCED bottom-up summaries grounded in ALL containment
  children. CS1 A-E2 implements graph-native exact sense identity: exact corpus `NodeId` is
  authoritative; immutable slug remains a human/path key; legacy slug-derived IDs are
  grandfathered; caller-stable UUIDv4 keys mint retry-safe opaque homonyms; zero/one/many
  lookup never guesses; aliases, `expresses`, and pure-refine plans target exact senses; MCP
  Auto/Exact/New returns canonical `sense_id`. E7b-1 now supplies the exact-ID
  `ConceptMutation` CAS substrate, including global membership/alias inventory and
  same-transaction retirement guards. E7b-2A now routes production submit membership through
  a fresh-anchor CAS and proves the real two-handle submit-vs-prune exclusion. E7b-2B still
  owns atomic storage-backed refine lowering through the developer-approved typed multi-scope
  concept transaction; partial per-scope lowering is forbidden. E7c still owns MCP. E8 still
  owns the
  currently slug-reconstructing analogy prefilter/verdict/link path before cross-artifact
  polysemous correctness may be claimed.
  Per-model thresholds, never universal constants.
- **Summary enforcement**: `hylla_enrichment_context` + `hylla_submit_summary` +
  `hylla_enrichment_ready` (ready-NOW per-node feed, never level batches), containment-scoped
  child-completeness gate. Enrichment agent-driven by default (§1.1.24); MCP sampling = optional
  fast path only.
- **Storage = ONE trait, ONE adapter: embedded libsql.** Single atomic `apply(ChangeSet)`;
  write entrypoints = `apply` + `apply_cas` (typed guarded intents, including E7b-1 exact
  concept mutation CAS) + `promote_working` (the GDD-commit
  atomic promotion primitive — re-stamp closes + open committed + delete working residue in ONE
  txn; built by Track V unit V3) — ChangeSet stays the only GENERAL write unit;
  reads cursor-drained by default; explicit `limit` = only truncation, always reported. Search
  tools = thin projections over storage search capability. Nebula seam guard: no caller assumes
  libsql-FTS5/free-transaction semantics; tolerate vector-less adapters.
- **Versioning = REAL time-travel**: window-closing in atomic `apply()`, typed temporal
  predicates (snapshot =/&lt;=/&gt;=/&lt;/&gt;, version ranges, git-hash-range→ordinal; `as_of` = sugar —
  was `as_of_version`), forward-only ingest, identity-triple upserts, persistent slug registry +
  rename alias edges. **Three-tier temporal model (ratified 2026-07-13)**: `Snapshot` =
  ingest-count i64 (old code `Version` renamed) ≠ `Version` = release identity i64 (semver
  bit-pack `major<<42|minor<<21|patch`, fail-loud overflow, prerelease = label only; git-hash →
  first-parent ordinal per (artifact,branch), raw hash kept as provenance, fail-loud shallow
  clone) + persisted snapshot↔version mapping table. Branches: `ArtifactRef{artifact_id,branch}`
  mandatory non-empty; ONE db, branch = filterable — NEVER artifact-copy-per-branch.
- **Weighted graph (ratified 2026-07-12)**: `veracity` (durable external fact, DOI-keyed
  retraction sources, via `apply()`) ≠ `confidence` (provenance trust) ≠ `activation`
  (usage reinforce/decay, NON-versioned side-table, never through `apply()`). Rerank blends all
  three + UCB exploration bonus. TrustRank propagation = eval-gated (DEFERRED.md EG1).
- **GDD edit leg ships in slice one**: file-first two-phase dual-write coordinator,
  region-anchored edits, xxHash64 anchor contract vs bage. **Product goal: agents edit through
  Hylla's bage-based GDD tools, never their built-in file tools.** GDD working states = scaled
  i64 snapshots (`N*SCALE+seq`, SCALE~10^6; committed = integer×SCALE); working rows UPDATEd in
  place (no per-edit history); CAS/ABA = advancing seq + region_hash; promotion =
  `hylla_gdd_commit` MCP tool (MVP — git commit runs THROUGH Hylla, hash→ordinal recorded,
  pre-session rows close at (N+1)×SCALE, working residue deleted, ONE atomic apply); abandon =
  delete working rows + git restore; external-commit detection = roadmap, ingest = reconcile
  path (stranded working rows → fail-loud report + auto-clean). Per-edit integer minting =
  superseded BUG (gdd.rs next_version); Phase A interim until G6/G9: live-graph edit leg,
  contained-arm ambiguity = typed fail-loud error.
- **Workflows (ratified)**: declarative typed DAG skeleton (serde JSON, settings.db,
  FE-renderable, auto-triggers typed agents) + rquickjs-sandboxed JS hooks (capability-scoped:
  injected hylla ops only; ops/memory/timeout caps). Fusion = both paths user-selectable
  (naive judge-compose + bage unit-level); per-agent contribution % logged; end-of-workflow
  audit agent (MAST taxonomy).
- **Harness runner + universal agent isolation (ratified; SPEC §1.1.30, §14.1)**: EVERY agent
  Hylla launches — workflow, fusion, judge, AND hylla-internal enrichment/summary +
  concept-mapping — runs in its OWN short-lived isolated tmp dir w/ own settings.json + own
  lagom-gated MCP config, no parent inheritance. **Lagom = DUAL purpose**: context minimality
  (everything the agent needs) AND authority gating (structurally nothing more, READS included);
  minting policies right IS the authority model — policies pin branch + snapshot/version bounds
  as fixed tool args → agents structurally cannot read OR write other branches. Internal agents reach code ONLY via the gated
  GDD MCP — never a real-project `cwd` (`cwd` = RunDir-relative only; cwd-escape designed out);
  agent profiles deny built-in Read/Edit/Write AND raw git — GDD MCP = only file surface,
  `hylla_gdd_commit` = only commit surface; dirty-git-tree ingest = typed reject default +
  explicit `allow_dirty`.
  ONLY the orchestrating consumer harness runs from project cwd. Isolation-by-construction =
  the authority model (orphan reap, config non-inherit, cwd-escape all structural). 10-field
  tuple in settings.db; secrets = NAMES persist, resolved values spawn-time-only never
  serialized. Embeddings = own openai-compat adapter (user-configured); everything customizable.
- **Agent tool-call audit (ratified; SPEC §1.1.31, §14.5)**: every hylla-spawned agent's full
  tool-call stream → durable `audit.db` (third db, distinct from corpus + settings), settable
  retention window, queryable per workflow/agent/run; ground truth for honesty checks. Rundir
  transcript promotes to audit.db on completion before GC.
- **Persistence split (ratified)**: corpus `hylla.db` + separate `settings.db` (settings,
  harness tuples, prompt templates, workflow defs) in platform `app_data_dir`, resolved through
  hylla-config (sole path authority); dev mode = `-dev` suffix via `cfg!(debug_assertions)` +
  `HYLLA_DATA_DIR` escape hatch.
- **Crash recovery universal (ratified 2026-07-13)**: GDD sessions = WAL + stale-seq detect →
  resume/abandon; structural ingest = atomic apply + run journal → wipe+redo; enrichment =
  per-node durable completion → ready feed re-emits ONLY incomplete nodes on restart (never
  re-spend tokens on done summaries) + crash-recovery test locks this.
- **Prompts fully customizable**: per node-TYPE × ACTION registered templates (NO generic
  fallback — missing type = fail-loud), editable FE + orch MCP, persisted in settings.db;
  untrusted content fenced ⟪HYLLA_DATA⟫ (helper in hylla-llm).
- **FIVE INVARIANTS (SPEC §1.1.22–26)**: NO SILENT CAPS · SEARCH-FIRST · AGENT-DRIVEN
  ENRICHMENT default · PER-MODEL THRESHOLDS · GENERATED TOOL DOCS.
- **Embeddings guard + tiering + usage skills (ratified 2026-07-14, DL-41)**: per-model
  `max_input_tokens` pre-flight guard, typed per-item InputTooLong, batch isolates offender,
  reported (never silent) resummarize|split|reject fallback (SPEC §6.3.2); node-split op user+
  orch-decidable, FE + orch MCP only (§6.10); per-algo model + reasoning-effort tiering keys
  editable FE + orch MCP, gated agent MCP config-mutation-free (§7.7/§5.4); Hylla ships harness
  usage skills — agent-protocol skill seeded into every spawned RunDir + user onboarding skill,
  tool docs from generated registry (§6.14). OUR dev/tests embeddings = OpenAI API; contributors
  BYO (no bundled default, fail-loud unset).
- **Trust boundary (ratified 2026-07-13, amended same day)**: TWO surfaces, distinct rules.
  (1) **Ingestion** — MAY target untrusted sources (deps, third-party repos, arbitrary PDFs):
  git clone + STATIC ANALYSIS ONLY, NEVER runs code and NEVER runs code-executing git ops
  (no `git status`-class ops on untrusted; ingest git reader = pure-Rust gix
  `Options::isolated()`, no subprocess — F2 REVERSED; untrusted content always fenced
  ⟪HYLLA_DATA⟫). (2) **GDD/editing** — TRUSTED (dev-owned/actively-worked) repos ONLY, NEVER
  untrusted; gated by an MVP **trust popup** (VS Code/Claude Code-style "do you trust this?";
  dirs+repos persisted in settings.db; GDD/edit tools refuse on untrusted). On trusted repos,
  git status/LSP/format (bage GDD-IDE tools) are legitimate wanted features. QA discipline:
  falsifiers do NOT hunt untrusted-repo exec vulns on GDD paths (trusted by definition); they
  DO hunt them on ingest/static-analysis/PDF surfaces. pdfium hostile-PDF class: pure-Rust
  pre-parse gate (MVP wave-2) + subprocess+OS-sandbox worker (roadmap RM22 — wasm-first
  AMENDED OUT, premise false; SPEC §12.24).
- **Comms/metrics rigor (ratified 2026-07-13)**: all outward docs/claims = paper posture — only
  what we've DONE, reproducible methodology (record method + data for every published metric),
  acknowledged gaps, no grand claims; GDD harness-drift caveat stated where relevant.
- **Vulnerability = cross-surface JOIN** of SARIF findings (OSV-Scanner/govulncheck/zizmor/
  hadolint/Trivy), not re-detection.
- Open quality questions tracked in `docs/DEFERRED.md` — deferred ≠ forgotten.

## 2. Stack + check commands

Rust stable latest edition · tokio · cargo workspace (crate-per-bounded-domain, root glob
members) · embedded libsql (FTS5 + native ANN) · `hylla-io/bage@main` tree-sitter parsing ·
pdfium-render + bundled pdfium · rmcp stdio MCP · clap CLI (`--json`) · **FE = Tauri v2 +
React 19 + TS (terax v0.8.5 hard-fork in `app/`, Apache-2.0 attribution kept; xterm.js,
CodeMirror 6, Tailwind v4, shadcn, Zustand)** · Playwright e2e · rquickjs workflow hooks ·
ONE `hylla-config` crate = sole reader of env/config (fail-loud, provenance-tracked cascade).

```bash
cargo xtask ci      # merge gate: fmt + clippy -D warnings + nextest + 70% coverage floor (hard)
                    #   + storage contract suite + measured size regression tripwire
cargo check --locked -q          # quick sanity
cargo nextest run -p <crate>     # focused tests
```

**Dependency policy:** latest STABLE of every dep **that is >72h old** is the default
(younger = supply-chain/fresh-regression window → take previous stable, note pending bump).
If latest is buggy, incompatible with required functionality, or less safe, root-cause
repair or a narrowly verified patch is preferred; an evidence-backed temporary downgrade is
allowed only by an explicit developer/orchestrator ruling. Never downgrade silently. Record
the exact pin, observed failure/security evidence, rejected alternatives, advisory/yank
status, and a dated or event-based re-evaluation trigger in `docs/DEPENDENCIES.md`.
`[patch]`/git-rev remains for verified vulnerability fixes/forks only. Audit before each wave. Orch may
`cargo add`/`update`; agents NEVER (surface to orch). **NEVER assume a "latest" version** —
verify the concrete artifact (release date, yanked flag, RUSTSEC advisory-db) and record the
verification + date; registry resolution alone ≠ verification.

## 3. Quality bar — production-grade or it does not ship

Every change is judged against ALL of these, not just "it works":

**Product-priority and optimization rule (DL-111; shared single source):** make the intended
functionality work end to end; make it correct, data-safe, and secure; make it usable,
visually sound, and professionally finished; preserve useful bounded parallelism; then
optimize exact latency, frame rate, and artifact size. Performance remains a first-class
engineering concern: this rule does not excuse avoidable slowness, waste, unbounded work, or
serial designs. Numeric binary/bundle-size, startup/load, camera/paint, and FPS values are
measured goals and regression telemetry, **not** immutable MVP needs, fixed-value
merge/capability vetoes, or automatic `FINDING+STOP` triggers. Existing tripwire commands may
hold a checkpoint red until the miss is reviewed and either corrected or explicitly
rebaselined; they do not make the old number permanent. An honest measured rebaseline is
valid when justified by required functionality, correctness, security, UX, or useful
parallelism. Marginal Cosmos load/render misses are acceptable at MVP under that process.
Never delete capability, weaken correctness/security, degrade UX, or serialize useful work
merely to hit an optimization number. Only a new, specific developer ruling may make a
numeric threshold an immutable blocker, and that ruling must name the correctness, safety,
or reliability reason. Other files may record targets and evidence but may not override this
paragraph.

- **Correctness**: invariant-locking tests for core subsystems (storage apply/versioning, GDD
  anchors, MCP contract, enrichment gates, concept registry). Acceptance and semantic claims
  require real libsql, real bage, real-data fixtures, and real configured models where model
  behavior is the subject. Supporting tests may use faithful port doubles locked by the
  shared contract suite, deterministic fault injection, protocol fixture servers, and
  observation-only recorders; none may be the sole evidence for real-adapter/model semantics.
  Env-gated tiers report SKIP, never false PASS.
- **G12 fresh-dogfood acceptance**: the mandatory G12 milestone allocates a new, dedicated
  `HYLLA_DATA_DIR` and starts with empty current-schema corpus/settings/audit databases, an
  empty blob store, and an empty explicitly configured GDD WAL directory — never migrated,
  copied, or reused prior dogfood/FE3b state. Manifest the resolved root, corpus, settings,
  blobs, audit, GDD WAL, and provenance; force MCP ingest `blob_root` to that exact blob
  directory and seed only manifest-declared settings. Deleting the separately named legacy
  dogfood DB is a distinct preflight: quiesce every process and connection touching Hylla
  state and require exact canonical/`lstat` identity, regular-file type, device/inode, link
  count, byte size, and SHA-256 to match a reviewed deletion manifest before removing that
  file and separately verified sidecars. Never infer a deletion target from a generic corpus
  override, and never delete the versioned FE3b fixture. The current exact authority is
  `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`.
  Rebuild from raw sources using (a) a reproducible disposable real Git fixture whose recipe
  predetermines file bytes/modes, parent topology, object format, identities,
  timestamps/timezones, refs, generator version/seed, ordered clean checkouts/ingests, and
  asserted hashes and (b) raw versioned papers/books/ebooks with source hashes,
  DOI/edition labels, document-kind/format routing, and expected ingest facts. PR1a/b/c must
  first prove that every required code/document/paper/book/ebook/concept prompt is current,
  sense-safe where applicable, and consumed by a production call path; registry presence
  alone is not acceptance. Persist settings seeds, effective prompt source/body hash/version,
  model/provider IDs, and output provenance in the G12 evidence manifest. NCA-2/3/4 must
  first make every native Hylla MCP call/result lifecycle durable at the server boundary;
  WF5C then locks the generated profile/inventory and composes denial + canary + durable-row
  evidence. This applies to direct GDD and every other Hylla workflow/agent path. Pinned
  inventory proves shell/exec/raw-Git surfaces absent, a deterministic canary proves
  read-only sandbox enforcement, and acceptance requires zero forbidden successful
  mutations plus the complete successful GDD-MCP call stream.
- **Performance + parallelism**: bounded concurrency (limiter/JoinSet), cursor-drained reads,
  no unbounded fire-and-forget; pursue responsive behavior and preserve useful parallelism,
  while applying the DL-111 product-priority rule to exact numeric targets.
- **Hardening**: reduced attack surface; capability-scoped sandbox for hooks; fenced untrusted
  content; typed input validation at every parse boundary (SARIF/PDF/MCP/config); no secrets in
  config (env overrides); see `SECURITY.md`. Known host-crash bands are safety constraints,
  not optimization targets: QJS1 must fail-loud reject quickjs-ng's proven `memory_bytes`
  crash band until an audited upstream fix removes it.
- **Size**: small-ish fast binary as a CONSEQUENCE of good YAGNI code — never a gate that
  blocks needed capability (dev-ruled 2026-07-13 and clarified by DL-110/DL-111). Q3 and the
  client checks are measurement tripwires that may hold a checkpoint red pending explicit
  review/rebaseline, not immutable MVP or fixed-value merge vetoes. Current measured goals:
  full CLI ≤38 MiB (dev-ruled 2026-07-22, DL-90 — was ≤36 DL-55; measured 36.59 after
  tiktoken + WF-3/wave-1, +headroom for E4/E6-E8/Em2-b), slim sidecar ≤22 MiB (re-baseline
  at Q4); JS bundle keeps measured size-limit goals — bumping/rebaselining them for justified
  graph capability is AUTHORIZED. Honest floor ~20 MiB (libsql-ffi + rustls + tree-sitter —
  deliberate) — no vanity chasing.
- **Architecture**: smallest concrete design; YAGNI restrains speculation, NOT the spec —
  fully-planned spec'd features get their designed structure completely; traits-as-ports ONLY at
  real seams (≥2 impls existing or SPEC-planned: storage, LLM, parser); fail-loud ALWAYS (no
  silent precedence/shadowing/default-coercion); always lean clean + consistent end-states.

## 4. Comms protocol (HARD RULE — all agents, both directions)

Extremely concise; sacrifice grammar for concision. Hyper-technical, maximum information
density: `file:line`, symbols, exact commands, verdict tokens. Applies to every spawn prompt AND
every report/verdict/closing comment. No filler, no restating, no hedging.

## 5. Coordination model — common invariants

- **MODEL POLICY (DL-140, dev-ruled 2026-08-04). This is the ONLY model policy; it lives here,
  not in a runtime file.**

```toon
roles[6]{role,model,notes}:
  planning,"fable AND sol HIGH — BOTH, always","every plan gets a Fable decomposition AND an independent Sol HIGH review before any builder is dispatched; they are two lenses on the plan, not alternatives. Plan-proof QA byte-verifies every cited path/symbol/line — a dispatch shipped two fabricated paths on 2026-07-29"
  qa-falsification,"sol (HIGH on RISKY, LOW|MEDIUM routine)","SOL OWNS FALSIFICATION. Never run falsification on the same family as the builder"
  qa-proof,opus,"proof/verification QA stays Opus"
  builder,opus,"all implementation"
  research,opus,"version checks, docs lookup, multi-source comparisons"
  everything-else,opus,"closeout, synthesis, milestone review, doc QA, audits"
BANNED[1]: "NEVER sonnet, haiku, or luna"
```

  **WHY BOTH LENSES ON PLANNING, AND WHY SOL OWNS FALSIFICATION:** same-family review has a proven
  blind spot. Measured 2026-08-04 — two consecutive Opus QA passes over the same handoff, and
  round 2 refuted round 1's conclusions AND found a FALSE root cause that round 1 had passed over
  (the CI failure was blamed on `InMemoryStorage` when the real cause was
  `hylla-mcp/src/tools/ingest.rs:106 StorageAdapter`). Acting on round 1 would have sent a session
  on a 2,800-line refactor that fixed nothing. Opus-vs-Opus is not an independent lens.
  Sol reaches via headless `codex exec`; disable the researcher MCP for QA spawns
  (`-c mcp_servers.hylla_researcher.enabled=false`) — HYLLA §7 makes Graphify the agents' tool.
- Before any RISKY dispatch, confirm BOTH lenses are live: Fable has credits, and Sol
  authenticates from a fresh `~/.codex/auth.json`. Never resume a RISKY chain without Sol.
- **Orchestrator NEVER writes production Rust/TS.** Plans, routes, dispatches, audits agent
  output against real files/diffs/test output, transitions state, commits. Writes ONLY
  governance/docs, config, task records.
- **Work tracking = the active runtime's native task/plan tools.**
- For the §0-NOW pending chain, batch bounded units into coherent, materially useful
  product waves. Each RISKY unit keeps its own ≤4-production-file cap, focused tests,
  executed probe, complete delegate-call audit, independent lenses, and bounded commit;
  Graphify refreshes after each code commit. Run one full quiet-tree gate, one documentation
  refresh, one push, and one exact-SHA hosted CI watch at the end of the coherent code wave.
  Documentation-only reconciliation rides with the next code wave and never triggers a full
  Rust/hosted-CI cycle by itself. Stop earlier only for: design fork docs cannot resolve ·
  hard blocker · destructive/outward action outside the approved flow · QA verdict needing
  human ruling. WF-4 G12 remains the mandatory stop + major handoff; never auto-advance past
  it.
- Adversarial review = parallel pair (proof ∥ falsification) after EVERY dispatch. Self-reported
  "pass" is not authoritative: parent verifies real bytes, diffs, and named test/probe output;
  missing required edits/tests = did not happen → re-dispatch. Zero graphify-first calls =
  process violation. Builders return plain text; do not give them output schemas (K5).
- **ORCHESTRATOR DOC OUTPUT GETS THE SAME ADVERSARIAL QA AS A BUILDER DIFF (HARD, 2026-08-03).**
  The orchestrator's own writing to `docs/HANDOFF_NEXT_SESSION.md` §0-NOW, `HYLLA.md`,
  `CLAUDE.md`, and `docs/MVP_DECISIONS_LOG.md` is NOT self-certifying. Before a
  handoff or governance edit is treated as done, dispatch a read-only QA pass that byte-verifies
  every factual claim, every cited path/symbol/line/SHA, every count, and every status word
  against real bytes and real `git` state — and separately hunts CONTRADICTIONS with older blocks
  still present in the same file. Verdicts are severity-gated per DL-139. Evidence this is
  load-bearing: on 2026-08-03 a QA pass over a freshly-written handoff returned BLOCKING with
  seven byte-verified errors in the orchestrator's own text, including a flatly false
  "zero callers" claim about a surface with landed devserver + Tauri + FE CRUD, a stale tree
  inventory off by seven commits, a paragraph describing a file that had already been deleted, a
  defect described as un-started that was already fixed in the tree, and — most seriously — an
  handoff claim that a governance file's deletion was unexplained when it was in fact a
  deliberate developer action. A resume document is acted on WITHOUT re-derivation, so a false claim in
  it is more dangerous than a missing one. The handoff is a deliverable, not a memo.
- **ORCHESTRATOR FULL TOOL-CALL AUDIT (HARD RULE):** before accepting ANY delegated result,
  the orchestrator audits EVERY chronological tool call and result made by the delegate,
  including built-in runtime subagents, CLI/headless agents, Hylla-MCP-spawned agents,
  direct GDD, and every other Hylla workflow. Reconcile the actual stream against the
  dispatch's exact available/allowed/denied tools, file scope, requested work, claimed
  edits/tests/probes, real bytes/diffs, and error/retry outcomes. Prove the required work
  happened, each claim has evidence, no extra work happened, and no forbidden or
  unallowlisted tool was even attempted. A denied attempt outside the allowlist still fails
  the dispatch; a forbidden successful call is an immediate stop and security finding.
  Agent summaries and self-reported `Tools Used` sections are only claims to check, never
  the audit source. A missing, truncated, unparseable, unobservable, or unmatched
  call/result stream fails closed: the verdict supplies no acceptance evidence and the
  workflow stops or is re-dispatched through an auditable profile.
- Audit evidence is runtime-specific but the invariant is not. Headless streams stay as
  durable JSONL outside model context and are mechanically reduced; built-in runtime
  hooks/transcripts require a proved coverage canary and exclusion of unobservable tool
  paths; Hylla MCP uses NCA's server-boundary `audit.db` rows plus WF5C inventory/denial
  evidence. The parent byte-verifies the compact audit against real files and state before
  relying on it.
- RISKY units require BOTH independent lenses (Fable plan + Sol HIGH falsification) plus an executed probe.
  Byte-verify every external-lens finding before acting. Split at PLAN time if the unit adds a
  NodeCore field or touches more than four files.
- Research spawns at every tier include tool-call-per-claim / quote-actual / verify-existence /
  block-not-invent / self-audit clauses.
- MCP/profile ergonomics are acceptance telemetry: record tool count, serialized definition
  bytes and an explicitly labeled token estimate, per-tool outliers, duplicated authority
  prose, hidden/pinned-argument clarity, unused-tool ratio, retries/errors, result bytes,
  and avoidable round trips for researcher, GDD, workflow, and orchestrator projections.
  Keep raw schemas/streams in durable artifacts and only bounded reports in orchestrator
  context. Token waste or confusing contracts become named findings, never silent overhead.

## 6. Git — orchestrator-only (HARD RULE)

Orchestrator = SOLE actor for history/state-mutating git (commit, push, add/stage, merge,
rebase, reset, checkout, branch, tag, stash, restore, mv). Subagents: read-only git
(diff/status/log/show) — unconditional, overrides any spawn instruction. Enforcement lives in
`.claude/hooks/subagent_gate.py`, persona allowlists, spawn clauses, and the orchestrator's
complete tool-call stream audit.
Never push without explicit request. Commit format: conventional `type(scope): message`,
subject-line ONLY, ≤~72 chars, lowercase except proper nouns/acronyms; doesn't fit = split.

## 7. Code understanding — GRAPHIFY-FIRST (HARD RULE)

`graphify-out/graph.json` = repo knowledge graph, MANDATORY first stop. With installed graphify
0.9.11, use `graphify query "<question>"`, `graphify path`, or `graphify explain` to LOCATE,
then read real bytes — graph augments, never replaces bytes. Next: live Rust via rust-analyzer
LSP + `rg`/Read; external semantics via primary pinned-version docs; bage node contract =
`HYLLA_NODE_CONTRACT.md` in bage repo @main. Prefer `rg` (add `--no-ignore` for ignored targets).

**Freshness:** orch runs `graphify update .` (a) after EVERY commit, (b) before dispatching any
wave when tracked files are newer than graph.json. The graph is file-backed and consumers
re-read it after update.
Hylla = the PRODUCT — never the agents' code-understanding tool.

## 8. Rust development rules

- Errors: `thiserror` typed/library, `anyhow` bin edges only; wrap with context; branch typed
  variants, never string-match; never swallow (`let _ =` needs why-comment).
- Concurrency: bounded (tokio + limiter/JoinSet); every task cancellable; cleanup on drop;
  `Send`+`Sync` explicit. Outbound HTTP clients ALWAYS set timeout + connect_timeout.
- Tests: co-located `#[cfg(test)]` + `tests/`; nextest. Product primitives and behavior MUST
  live in production modules, never only behind `cfg(test)` or a test-only alternate
  implementation. Authorized isolated probe harnesses/test orchestration may exercise the
  production surface and inject deterministic faults, but cannot substitute for it. Storage
  semantics run against real embedded libsql + real bage + real-data fixtures; faithful
  contract doubles/recorders may support narrower unit assertions under the correctness
  taxonomy above. LLM-quality/semantic acceptance uses a real configured openai-compat model;
  deterministic HTTP fixtures may test wire decoding, timeouts, and error mapping without
  claiming model behavior. OUR canonical embedding/dev-corpus evidence uses the OpenAI API
  (DL-41).
- Docstrings MANDATORY, dense (rustdoc; TSDoc in app/): telegraphic, why > what. Missing OR
  verbose-narrative = QA finding.
- No silent caps anywhere. Reference lookups (Context7/docs.rs) before unfamiliar APIs and
  after any failure. Idiomatic naming/module layout/import grouping.

## 9. FE rules (Tauri + React + Playwright)

- FE QA = Playwright vs REAL backend (never binding-less standalone Vite — silent false-PASS).
  Orch passes live-backend URL into FE spawns. Verdict ≠ pass without recorded Playwright run.
- Error surfaces: assert `[role="alert"]`/`[data-tone="error"]`, not just console.
- Graph view = a PROPER navigable knowledge-graph rendering (WebGL-grade, D2): fast layout +
  pan/zoom/select/expand nav at real corpus scale (thousands of nodes), never empty/fixture
  states; research real React/WebGL graph stacks FIRST and pick best — right deps > small
  bundle (size-limit bump authorized); never port the old Solid renderer. **Renderer RULED =
  `@cosmos.gl/graph@3.3.0` GPU (DL-95/96). The prior session reported sigma.js missing the
  §9 2s-at-65k camera bar but preserved no raw capture. FE3b therefore re-measured against
  the live devserver's exact 65,275-declaration view. It passed the then-required bar;
  DL-110/DL-111 now make exact speed/size values measured goals/regression telemetry rather
  than MVP acceptance, merge, or capability vetoes. FE3a and FE3b are pushed and CI-green;
  FE3c-A's selection-neighborhood styling is pushed/CI-green and real-backend
  functionality-verified; the unchanged 30s cold interaction deadline remains a measured
  miss while longer diagnostic selection/fold proofs pass, governed by DL-111 rather than a
  capability veto. FE3c-B lands the one-owner accessible fold UX across
  mobile/exact-768/desktop, including cycle-safe folded-root visibility and renderer
  identity/index/position locks; FE3c-C→FE3d remains serial on GraphCanvas. DL-103's
  legacy-fixture migration stop is resolved for reattempt by DL-104's developer-ratified
  versioned post-E4C-0 fixture. DL-105 also resolves Vite 8 selecting `gl-bench`'s UMD
  browser entry by explicitly selecting that dependency's shipped ESM entry. DL-106's
  config-backed repeat authority landed at `021c960`. DL-107's erased-output stop was
  resolved by DL-108's isolated durable path: clean `b8d73ce` retained 28/28 audited
  artifacts and measured six exact live camera samples at 28.2–37.4ms, all strictly under
  2s; the headed affected suite then passed 37 with 23 intentional skips. FE3b is green
  and its DL-109 quiet-tree gate passed 2,295 tests / 17 intentional skips,
  94.73% line coverage, and 36.77/38 MiB full-CLI size. Commit `2463d39` is pushed and
  CI-green in run 30134865586;
  FE3c-C→FE3d remains serial on GraphCanvas.**
- New per-algorithm model-setting rows use atomic create-only storage semantics end-to-end
  (settings DB → Tauri/HTTP → client/UI); edit retains explicit upsert. A stale UI list is
  only a UX preflight and can never authorize overwrite. Independent SQLite writers may
  receive BUSY/LOCKED before the atomic insert reaches conflict resolution; the storage
  boundary retries only those non-negative primary-code families within a bounded eight-
  execution budget, then fails loud. It never retries unrelated errors or converts a lock
  into overwrite authority. Correction `3d67756` has focused, 85/85 package, causal
  real-lock, and bounded-stress evidence; checkpoint `8641299` is pushed/CI-green in run
  30171933212 after its 2,374-test quiet gate.
  Em4f owns a self-built real
  devserver, per-worker on-disk DB, restart proof, native CORS, and exact child/port cleanup;
  its full mobile/tablet/desktop matrix is 18/18 green. The combined DL-118
  checkpoint quiet gate is also green at 2,358 tests / 17 intentional skips, 91.10% line
  coverage, and 36.93/38 MiB full-CLI telemetry. Checkpoint
  `961852306bf33e5247f9024d51f894eac7a30a8e` is pushed and exact-SHA CI-green in run
  30161306333 (lint 3m47s, nextest 10m01s).
- Keep terax's JS size-limit values measured locally as regression tripwires. The nested
  `app/.github/workflows/ci.yml` is reference/local workflow configuration and is not loaded
  by root GitHub Actions; root hosted CI currently does not run `pnpm size`. Any miss follows
  DL-111 review/rebaseline and does not veto justified capability.

## 10. Architecture map (per-crate; invariants inline)

```toon
crates[24]{crate,role,invariants_gotchas}:
  hylla-model,"NodeCore/Edge/ChangeSet/VersionWindow/search types (leaf, no hylla deps)","Edge.kind = relation identity today (§2.10 edge_family/relation_kind unit pending); confidence=provenance trust ≠ veracity; ChangeSet = ONLY write unit, validate-all-before-any-write, single scope; VersionWindow→SnapshotWindow rename pending (Phase A: Snapshot=ingest-count i64 ≠ Version=release identity i64 + mapping table) half-open, end=None=HEAD, forward-only per (artifact,branch); ArtifactRef{artifact_id,branch} mandatory non-empty"
  hylla-config,"SOLE env/config reader; layered cascade (defaults < TOML < env)","fail-loud, provenance-tracked; db paths resolve HERE (storage.db_path; platform app_data_dir + -dev suffix + HYLLA_DATA_DIR per persistence ruling)"
  hylla-storage,"Storage trait (port)","atomic apply(ChangeSet); Option<VectorIndex> capability probe; opaque Cursor; adapter-blended search(); typed temporal predicates on node/edge streams (snapshot/version/ordinal comparisons; as_of = sugar — was as_of_version; search/vector/path = HEAD-only today)"
  hylla-storage-libsql,"the ONE adapter (renamed from -turso, unit N1)","FTS5 vtable + triggers; native ANN (dim from config per R3 — was hardcoded 8); bound params + fts5_phrase quote-doubling = injection-safe; contract suite must stay green"
  hylla-ingest,"structural ingest: surfaces (gh_actions/dockerfile/lockfile), pipeline/runner, tier-2 emission, cross-file import edges (resolve/ + link_imports), retraction pipeline","whole_file_locator single-sourced (U1); E2 = bounded JoinSet parallelism, single-writer apply; forward-only reject typed; dirty-git-tree ingest = typed reject + allow_dirty; run journal → wipe+redo; XH2 fixed point (DL-54): decl-index candidacy DENY-by-default allowlist, spans conservative-by-default (SpanOnly), Transparent wrappers explicit, member-suffix guard on direct AND re-export-hop paths, whole-module imports = file-edge only — false-Extracted decl binds designed out; known-gaps AF10-AF12"
  hylla-doc,"lossless doc ingestion: BlobStore (content-addressed), pdfium page render + per-page text","pdfium = OnceCell global, separate 6.8MiB dylib; paper chunks (E5) = paragraph-aligned 500-1000 chars per R4 config keys"
  hylla-enrich,"ready-NOW per-node feed, child-completeness gate, eligibility policy","ready.rs per-unit dep-set predicate — level NEVER consulted; ineligible-counts-satisfied deadlock guard; R5: frontier widens to {contains,imports}; per-node durable completion — restart re-emits ONLY incomplete (crash-recovery test)"
  hylla-concept,"concept extract/refine/cross-artifact, analogy prefilter+verdict","CS1 exact corpus NodeId identity + zero/one/many resolve + exact submit/aliases/expresses/pure refine landed; E7b-1 exact ConceptMutation CAS substrate pushed/CI-green; E7b-2A production submit CAS pushed/CI-green; E7b-2B will implement the approved typed atomic multi-scope concept transaction before E7c MCP; implementation remains pending; E8 still owns slug-reconstructing analogy/link conversion; corpus sentinel single-sourced (U2); per-model thresholds"
  hylla-llm,"Embedder/ChatModel/AnalogyJudge traits + openai-compat adapter; fence + prompt registry (E1)","client MUST set timeouts (Q5); auth = {auth_mode,key_env_var,base_url}; fence_untrusted() clause-before-fence ⟪HYLLA_DATA⟫; per-type templates, NO generic fallback"
  hylla-search,"FTS/vector/community projections, batched-BFS shortest_path, rerank","SearchHit.score adapter-defined; weighted rerank (veracity·trust·activation+UCB) lands here; activation side-table owned here, NEVER via apply()"
  hylla-findings,"SARIF ingest","serde-typed; validate() before use; AF1 fuzz harness + named corpus + stable smoke landed; sustained campaign remains future evidence"
  hylla-checks,"graph checks (zizmor fixture = real 1.26.1 capture) + tier-2 pairing checks (S3a)","GraphCheck impls: resource acquire/release pairing, lock balance, spawn hygiene — containment-presence only (CFG = AF9), findings-never-verdicts, RAII FP honesty in reasons[]"
  hylla-deps,"dependency graph surfaces","cross-surface JOIN posture"
  hylla-gdd,"GDD edit leg (whole leg lives here — NO separate hylla-edit crate): two-phase dual-write coordinator, region anchors","xxHash64 anchor contract vs bage; rollback swallow has why-comment; G0 inventory scopes completion; gdd.rs next_version per-edit mint = superseded BUG — Phase A interim until G6/G9: live-graph leg, typed contained-arm error, PROBE4 fixed, PROBE5 un-ignored per F2"
  hylla-mcp,"rmcp stdio server, tool registry, skills, generated docs","registry↔router bidirectional parity (U5); wire names hylla_skill_*; hylla_gdd_commit = sole commit surface (MVP, Phase A); view.rs let _ writeln needs why-comments (Q6)"
  hylla-cli,"clap bin `hylla`, typed Report seam, --json","db default .hylla/db.sqlite3 relative cwd (until persistence lane); feature matrix llm/doc/serve/gdd = Q4; Unix-timestamp default snapshot (cmd/ingest.rs) KILLED per ruling → ingest-count semantics, Phase A code fix"
  hylla-fe-api,"FE contract crate","U7: sync ingest_start (fake-async deleted); storage adapter dep belongs in devserver bin ONLY (task #8); typed FeError (U8)"
  hylla-test-support,"real-data fixtures, shared harnesses, storage port contract suite + InMemoryStorage port double","acceptance semantics stay real-adapter; double stays a FAITHFUL port mirror through the shared contract suite (DL-43 M4); deterministic faults/recorders support but never replace acceptance"
  hylla-settings,"settings.db (settings, harness tuples, prompt templates, workflow defs, trusted_paths)","migrate.rs versioned schema; trust.rs trust_set/revoke/list/check (NFC + case-fold rules per DL-14)"
  hylla-harness,"harness runner: 10-field tuple, isolated RunDir spawns, lagom gate","own tmp dir + settings + MCP config per spawn, no parent inheritance (§14.1); orphan reap = libc::killpg (CI2); secrets = names persist, values spawn-time-only"
  hylla-workflow,"DAG engine + rquickjs hooks + fusion (naive/bage) + kanban events + MAST audit agent","HookLimits 8MiB default; QJS1 must fail-loud reject UB5's proven quickjs host-crash band until audited upstream closure; schemars schema = generated artifact only, serde+validate() = runtime gate (DL-42)"
  hylla-audit,"audit.db store: agent tool-call streams, per workflow/agent/run query","third db; retention default 30d settable, 'forever' allowed (OQ7); rundir transcript promotes on completion before GC"
  hylla-blob-fs,"content-addressed BlobStore filesystem impl","split out of hylla-doc; lossless doc bytes"
  hylla-skill,"graph-pull/graph-nav primitive (Sk1 rename landed)","wire names hylla_skill_run/hylla_skill_list; types SkillDef/SkillResult, BUILTIN_SKILLS; findings + suggested_next + UNKNOWNS, never verdicts"
  xtask,"gate runner: ci, size (Q3)","never silently skip measurement/review; explicit measured rebaseline follows DL-111"
  app/,"terax fork (Tauri v2 + React 19), excluded from workspace","hylla crates consumed as path deps from src-tauri; keep LICENSE+attribution; size-limit regression goals stay subject to DL-111"
```

Active sequencing = `docs/HANDOFF_NEXT_SESSION.md` §0-NOW; unit specs/tracks =
`docs/MVP_EXECUTION_PLAN.md`.

## 11. Known gotchas

- Homebrew `rust` shadows rustup → `xtask ci` fails "llvm-tools-preview not found"; check
  `which -a rustc cargo`. On 2026-07-24 Homebrew rustc 1.97.1 preceded rustup stable 1.97.0
  even though the repository's `llvm-tools-preview` component was installed and intact.
  Workaround: put `/Users/evanschultz/.cargo/bin` first so rustc, llvm-cov, and
  llvm-profdata come from one matched rustup toolchain.
- A local nextest discovery/loader stall was isolated to the old target-directory state
  (HK8/DL-100). At the gate diagnosed before docs checkpoint `32337f4`,
  `target/debug/deps` had `nlink=65535` and
  `size_bytes=28390560`; its `hylla-* --list` children stayed at macOS `_dyld_start` after
  compilation. The exact standalone command with a brand-new
  `CARGO_TARGET_DIR=/private/tmp/hylla-nextest-norun-dl100` compiled in 1m55s, completed
  discovery, and exited 0. Use a clean target when the old directory exhibits this shape;
  never delete/rotate the old cache without explicit approval.
- graphify incremental extraction can under-report deletions; after a deletion/refactor,
  inspect the rebuilt delta and use `graphify update . --force` only when the shrink is
  expected and byte-verified.
- React 19 strict-mode double-mounts (terax-inherited FE); SolidJS-era notes are obsolete.
- `pkill -f` kills other sessions — track exact PIDs. Single-line Bash only (multi-line params
  trigger prompts; payloads → file + execute). No wall-clock estimates — work-volume metrics
  only.

## 12. Safety + bare-root discipline

- Never delete files/dirs without explicit approval (bulk deletes: ask "deleting X, confirm?").
- Never run commands outside the project worktree root. Never push without explicit request.
- Secrets out of config — env overrides; key NAMES persist in settings.db, values stay in env.
- Bare repo one level up = orchestration root; primary worktree `main/`; sibling lanes =
  parallel branches. Confirm `pwd` before edits/tests/commits. Worktree completion
  (fetch/pull/merge/rebase/push/remove/branch -d) = consent-gated. rust-analyzer targets active
  worktree — resync after switching.
- Codex-orchestrated headless Claude during MVP DEVELOPMENT may run `-p` without `--bare`
  solely to load the repository's `CLAUDE.md`, settings, hooks, and skills under the exact
  tool/deny/stream-audit controls in this file. This never changes Hylla PRODUCT
  orchestration: every Hylla-initiated agent still runs in a harness RunDir, receives only
  lagom-pinned authority, never uses the real repo cwd, and performs GDD mutation only
  through the authorized Hylla MCP surface.

## 13. Recovery after session restart

1. `git status` + `git log --oneline -20`. 2. Read the current built-in plan state.
3. Re-read HYLLA.md + `docs/HANDOFF_NEXT_SESSION.md` §0-NOW +
`docs/MVP_EXECUTION_PLAN.md` + `docs/DEFERRED.md` + `docs/DEPENDENCIES.md`.
4. Refresh Graphify, then run the appropriate quiet-tree gate before pushing.
