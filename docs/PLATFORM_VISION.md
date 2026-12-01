# PLATFORM VISION — what Hylla is, where going
Summary, unprotected: the developer's latest answer on the board wins. Intent only: nothing here = shipped. Point here by `## heading`, never line number. `unrecorded-intent` = recorded nowhere else, needs ruling.

## what-hylla-is
- local-first knowledge-graph workbench: code/docs/papers → versioned graph → grounded context to agents over MCP; tenets: always a graph · traceable content · auditable actions (→ `docs/constitution/architecture.md`)
- core = provider, never decider: findings + `suggested_next` + UNKNOWNS, no verdicts; harness layer (workflow, runner, fusion, audit) = separate crates on top (SPEC INV-004)
- GDD = develop anything, on a copy, never live; MVP code + Markdown; merge = fast-forward git merge through Hylla, conflicts loud, then promote the copy's graph; never re-ingests
- GDD guards: ingest refuses on working rows (until copy lands); contained-arm ambiguity = typed fail-loud; GDD MCP = default edit + commit surface, user-declared others enforced + audited

## harness-not-infrastructure
- zero Hylla LLM infra: user brings harness, subscription, keys; OAuth default, Hylla never dictates auth
- agent call = one declared `argv`, user placeholders; new harness = definition, no recompile: intent, not MVP claim
- MVP = Claude Code only, proven; Codex + omp hidden, nothing claims either; after MVP: user-built harness translation, hardcoded Claude Code conversions out
- spawned agent: own RunDir (≠ confinement; OS sandbox is), settings, lagom-gated MCP; everything off, role adds back; authority, reads too = lagom seal + pinned args; deny-by-name = context only
- openai-compat: embeddings always user-declared, no bundled default; summary, concept + doc-link work recommend the direct OpenAI-compatible API route with Hylla's graph tools in-process; Claude Code stays available and is the GDD route; MCP sampling neither default nor fast path

## declarations-not-hardcodes
- first rule: enforce declarations, fail loud, pass real error up; user declares prompts, workflows, harness/agent definitions, taxonomies; graph construction, APIs, enforcement = Hylla's, fixed
- every setting in settings.db: defaults = shipped editable definitions, user change = row; no TOML, no config file; app, phone (live link), MCP, per-call = same power
- prompts: node-type × action × profile, built from components; no generic fallback; untrusted content fenced ⟪HYLLA_DATA⟫

## ingest
- foundation: LSP-first, level-built, root-relative, branch-true, summary-embedded; credit fenec/python_parser + Code-Craft/HCGS (→ `docs/constitution/architecture.md` `CODE INGEST IS LSP-FIRST`)
- edges from language server + tree-sitter; server missing → refused, install named; no guessed edges; MVP languages Rust, TS/TSX, JS, Python, Go
- text with no parser: split as plain text by default, labelled, every file named in the report, a switch refuses it instead (board card "Common files 1", `869761ed-1257-4d50-8d89-094682600f8a`); not text, keys and certificates not read and named; undeclared code, a missing server, or an EPUB or PDF with no reader refuses the whole ingest before any write; `*.env` never; every ingest names artifact type + prompt set
- no structure before server loaded project; load failure or syntax error stops ingest, type error doesn't; hung server stopped by user-declared per-server limit, last message shown

## summaries-and-context
- bottom-up: node summarises once children + deps carry summaries; today a change re-summarises everything above, interim until the summary checker design is ruled and built: verdict + confidence + evidence, reuse only on a confident "still valid", policy fully configurable in MVP, shipped default regenerates; re-export + `implements` = deps; summary agent sees only its prompt, writes only its node
- dependency docs as context: external dep → its docstring, internal dep → its summary, own docstring mostly ignored; external docs prompt-only, never stored, only for block using dep
- one docstring score: accuracy 0–1, stored, queryable = doc-drift finder; oversize outside docs trimmed to declared size, reported
- concepts: cross-domain groups; embeddings prefilter + LLM verdict with confidence over per-model threshold; extract on containers only; per artifact first, cross-db only when declared

## retrieval-and-weights
- one composable query: keyword + vector + graph in one call, subgraph with edges, every bound reported; vector exact by default, approximate = DiskANN3 with declared knobs
- axes: veracity (external DOI-keyed fact) ≠ confidence ≠ activation (use reinforces, disuse decays); rank = fuse → × veracity, trust → exploration as own reported stage
- old ≠ refuted: closed window hidden; refuted stays open, ranked down; refutation flags + bubbles along deps, never recomputes
- connection weight: edges found generously, weighted down + up repeatedly by LLMs + people, "like neurons", never zero (RM42)

## storage
- stock SQLite only, every database; libsql purged by one one-time migration, proven on a copy first, migrator removed after; one trait, one adapter; no caller assumes engine FTS/txn semantics; prod adapter exposes vectors
- four databases: corpus `hylla.db`, `settings.db`, `audit.db`, `work.db`; work node never in a corpus query; every row a UUID; data root = platform app-data dir, `-dev` on debug build
- time travel: window-closing `apply()`; Snapshot (ingest count, never wall-clock) ≠ Version (release); forward-only; typed temporal predicates, e.g. dep-at-version-in-use; no pin → open windows only (→ `docs/constitution/architecture.md` `Versioning = REAL time-travel`)
- one db, branch filterable, never copy-per-branch; identity `(artifact_id, branch)`; node + edge = path id + UUID per version range, path change → new id; merge keeps history, non-code follows git's model (→ `docs/constitution/architecture.md` `NEVER artifact-copy-per-branch`)
- crash recovery universal: GDD WAL resume/abandon · ingest keeps finished work, reruns only what failed · enrichment completion persisted, restart re-offers only unsummarised (→ `docs/constitution/architecture.md` `Crash recovery universal`)

## workflows-fusion-audit
- workflow = user-declared DAG, JSON in settings.db, + capability-scoped rquickjs hooks; primitives `agent | parallel | pipeline | conditional | loop`; `judge`, `fusion` = shipped definitions (SPEC INV-209, INV-210; → `docs/constitution/architecture.md` `Workflows`)
- engine owes primitives, definition owes behaviour: declared events with durable cause ids, suspend/resume, per-step retry; FE = viewer/editor only
- fusion = BOTH paths, user-selectable: naive judge-compose | bage unit-level; lock-in nothing; users compose own; per-agent contribution % logged
- audit: full tool-call stream → `audit.db`, queryable per workflow/agent/run; RunDir transcript promoted before GC; retention settable; ground truth vs self-report; end-of-run audit agent classifies vs declared taxonomy

## board-and-agents
- board = how person + orchestrator talk: questions, decisions, findings = work-graph nodes over MCP; state = git + code graph + board, no prose state file
- person: chosen username + UUID, full card control on desktop + phone; project = repo, dir, artifact or user-defined, boards per project
- levels: orchestrator reads/writes own level + below only, lagom-enforced; suggested one per level: root, then per branch
- agent ids and names: agent = one terminal session; UUID + user-set reusable name; every change stores UUID + name-then
- recipients over the channel: recipients = a structured field (picker / `to`), never parsed from text; `@` text never routes a message; an item reaches its recipient at send via MCP channel, no polling; Hylla never types into an interactive terminal; receipts (handed-over, acknowledged) saved on card, missing → notify
- blockers gate a card; column meaning declared; nothing open disappears; archive + delete ask first
- sub-cards show inside their parent with a status bubble; where parent and child rules differ, the narrower rule wins

## trust
- anything that could carry malware asks "do you trust this source?" first: ingest, opening a file; expandable why; invitation to help make it safe
- answer covers a FOLDER (ingest: repo root), stored, undoable; agent meeting untrusted source → Hylla asks person via board + phone alert; agent never grants trust
- MVP ingest runs code, assumes trusted input, says so on every surface; GDD/editing trusted repos only; sandbox + per-artifact trust = roadmap (RM19, RM20, RM23)
- system-wide access: never workers, never orchestrators; one separate system agent holds it: own process, tiny toolset, acts only on user's yes, own board + db, every action recorded

## app
- desktop fork base: Tauri v2 + React 19, hard fork of terax v0.8.5 in `app/`, Apache-2.0 kept; "Terax" only in its theme + credits; no upstream chasing, selective harvest (RM41)
- app stands alone: own binary serves MCP + runs lagom gate; CLI stays for org server + scripting; no TUI; MVP platforms macOS + iPhone; terminal, board, graph = panes in one window; one CSS variable set everywhere
- phone is the full app: compact layout, drives desktop, never a mini UI; phone chrome never on desktop; settings: visual per device, rest desktop-owned
- phone link: running desktop only; Noise e2e, no plaintext; QR pair, Face ID lock; Tailscale under, never instead; loss shown everywhere, self-heals, typed text kept
- terminals live in the session daemon wherever they were started and survive quit or update; no device owns one; the opener holds control first and control moves only on input; a terminal closed anywhere is closed everywhere; an unclosed tab is never dropped silently; phone, desktop, MCP all list/open/create/kill; one PTY, one size; phone keyboard never resizes it
- notices on desktop + phone; push = Apple push (APNs); ntfy is deprecated and being removed; silent agent command → person told, never stopped

## applets
- applet = user-built client app; its running runtime is separate from its source project, explicitly linked; running it or attaching its card grants no source access; source editing needs declared authority naming project and branch; the app hosts, Hylla = substrate; MVP in full; templates + components offered, never required; offline = declared local replica
- bridge: webview + declared capability bridge over Rust core; native capability only by manifest; data only via scoped pinned query surface, never raw storage; only its declared settings
- phone rules enforced by Hylla: non-conforming applet refused loud before it reaches phone; every rule has a watched-fail test; desktop applet may do more, syncs only in allowed ways
- open, for applet design session: no server on phone (logic in applet frame, data via Hylla storage calls), first call list, sharing

## testing-and-gates
- real things: nothing Hylla builds proven only via stand-in; outside thing faked at true boundary + real tier a gate runs (cadence open); can't run → SKIP; no surface ships unrun or unseen (→ `docs/constitution/preamble.md` `Rule Zero`)
- e2e on public fixture repos, never Hylla repo; structural ingest deterministic; real models never in CI: real-model tiers local (summary-quality test pre-push), recorded real run proves a feature
- gate tests what changed: declared path→tier map, unknown path runs all, skipped tiers named; container pre-push hook retired, hosted CI = second check
- load flake: re-run alone by id, twice, named in the result, card per flake; size reported, never a gate; unused + duplicate deps fail
- MVP bar: fixture determinism every push + one G12 fresh dogfood + every release-blocking card done, each tested by the developer

## dependencies
- exact pins in every manifest, by us; bare version = range; owned published libs declare minimums, lock decides; move = newest stable past 72 hours, named security patch skips wait
- owned packages `lagom`, `bage`: fix at the package, never work around; no 72-hour wait; release reaches main same push
- new dep = developer approval on written justification; no GPL/AGPL shipped, MPL-2.0 ok; state = manifests + lockfiles, no prose ledger

## roadmap
- ingest reach: drill-down N layers; back-in-time ingest; version detection + per-scheme ordering; external-commit detection (RM9, RM15, RM17, RM14, RM16)
- scale: sharding local + org; concept index dbs across shards; NebulaGraph adapter (RM10, RM45, RM11)
- weights: concept + weight refinement loop; trust-weighted connection algorithm; veracity grading; refutation legitimacy; vuln flag bubbling (RM12, RM42, RM28, RM29, RM31)
- containment: code-exec sandbox + red-team; untrusted-repo LSP; safe reader; PDF worker; full trust policy; LLM-adversarial static analysis (RM19, RM23, RM21, RM22, RM20, RM18)
- formats: conversion beyond Markdown; external readers; unknown formats; adaptable without recompile (RM30, RM49, RM46, RM50)
- reach: remote terminals over ssh / tunnel; project templates; scoped credentials (RM13, RM47, RM34)
- release: publish `lagom` + `bage` to crates.io; articles; "is lagom still needed?" check (RM37, RM43, RM44)
- eval-gated: TrustRank propagation; bage fusion as default; MCP sampling fast path (EG1, EG2, EG3)
- after MVP by ruling: Windows + Linux desktop; single-URL web ingest; OpenAI-company API route; Terax agent as FE-only customisation agent
- rest: RM24 RM25 RM26 RM27 RM32 RM33 RM35 RM36 RM38 RM39 RM40 RM48 RD1 RD2 RD4 → `docs/DEFERRED.md`, grep the id

## unrecorded-intent
- agent side panel: direct harness-agent chat over user's own data, project-free ok
- orchestrator composes workflow at run time; persisting for reuse = opt-in; engine triggers typed agents, orch only monitors/guides/audits
- fusion judge: structured {consensus, conflicts, gaps, unique, blind-spots} pre-compose; gap → fill | re-query; guards: correlated-error majority, deceptive proposer, merge-hallucination
- audit agent splits weakness: prompt fault vs model fault → continual optimisation
